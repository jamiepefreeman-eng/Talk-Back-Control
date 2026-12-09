//! Per-channel resampler and voice gate.
//!
//! Talkback mics are silent most of the time, so each channel runs a cheap
//! level-based gate. Only audio captured while the gate is open is sent to
//! Whisper, which keeps CPU/GPU use low even with many channels.

use std::collections::VecDeque;

/// Whisper's sample rate.
pub const SR: usize = 16_000;
/// 20 ms analysis frame at 16 kHz.
const FRAME: usize = 320;
/// Frames above threshold needed to open (60 ms).
const OPEN_FRAMES: u32 = 3;
/// Frames below threshold before closing (700 ms of quiet ends a phrase).
const CLOSE_FRAMES: u32 = 35;
/// Audio kept from just before the gate opened, so first words aren't clipped.
const PREROLL: usize = SR * 3 / 10;
/// Ignore blips shorter than this many voiced frames (240 ms).
const MIN_VOICED: u32 = 12;
/// While someone talks, send a live partial transcription this often.
const PARTIAL_EVERY: usize = SR;
const PARTIAL_MIN: usize = SR * 7 / 10;
/// Split very long talking into 15 s pieces.
const MAX_SEG: usize = SR * 15;

/// Simple streaming resampler: box-filter average then decimate/interpolate.
/// Plenty for speech going into Whisper.
pub struct Resampler {
    ratio: f64,
    buf: Vec<f32>,
    pos: f64,
}

impl Resampler {
    pub fn new(in_rate: u32) -> Self {
        Self { ratio: in_rate as f64 / SR as f64, buf: Vec::new(), pos: 0.0 }
    }

    pub fn process(&mut self, input: &[f32], out: &mut Vec<f32>) {
        if (self.ratio - 1.0).abs() < 1e-9 {
            out.extend_from_slice(input);
            return;
        }
        self.buf.extend_from_slice(input);
        let r = self.ratio;
        let len = self.buf.len();
        while self.pos + r <= len as f64 {
            let a = (self.pos.floor() as usize).min(len - 1);
            let b = ((self.pos + r).floor() as usize).max(a + 1).min(len);
            let s: f32 = self.buf[a..b].iter().sum();
            out.push(s / (b - a) as f32);
            self.pos += r;
        }
        let k = (self.pos.floor() as usize).min(self.buf.len());
        self.buf.drain(..k);
        self.pos -= k as f64;
    }
}

#[derive(Debug, PartialEq)]
pub enum GateEvent {
    /// Someone started talking (new utterance).
    Opened,
    /// Audio so far, for a live preview.
    Partial(Vec<f32>),
    /// The finished phrase.
    Final(Vec<f32>),
    /// Gate closed on a blip too short to be speech.
    Cancelled,
}

pub struct Gate {
    pub threshold_db: f32,
    open: bool,
    above: u32,
    below: u32,
    voiced: u32,
    pre: VecDeque<f32>,
    seg: Vec<f32>,
    frame: Vec<f32>,
    last_partial: usize,
    /// Level of the most recent frame, dBFS.
    pub last_db: f32,
}

pub fn db(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return -120.0;
    }
    let ms = samples.iter().map(|v| v * v).sum::<f32>() / samples.len() as f32;
    (10.0 * ms.max(1e-12).log10()).max(-120.0)
}

impl Gate {
    pub fn new(threshold_db: f32) -> Self {
        Self {
            threshold_db,
            open: false,
            above: 0,
            below: 0,
            voiced: 0,
            pre: VecDeque::with_capacity(PREROLL + FRAME),
            seg: Vec::new(),
            frame: Vec::with_capacity(FRAME),
            last_partial: 0,
            last_db: -120.0,
        }
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Feed 16 kHz mono audio; gate events are appended to `ev`.
    pub fn push(&mut self, samples: &[f32], ev: &mut Vec<GateEvent>) {
        for &s in samples {
            self.frame.push(s);
            if self.frame.len() == FRAME {
                let f = std::mem::take(&mut self.frame);
                self.on_frame(&f, ev);
                self.frame = f;
                self.frame.clear();
            }
        }
    }

    fn on_frame(&mut self, f: &[f32], ev: &mut Vec<GateEvent>) {
        let level = db(f);
        self.last_db = level;
        let loud = level > self.threshold_db;
        if !self.open {
            self.pre.extend(f.iter().copied());
            while self.pre.len() > PREROLL {
                self.pre.pop_front();
            }
            self.above = if loud { self.above + 1 } else { 0 };
            if self.above >= OPEN_FRAMES {
                self.open = true;
                self.seg = self.pre.drain(..).collect();
                self.voiced = self.above;
                self.below = 0;
                self.last_partial = 0;
                ev.push(GateEvent::Opened);
            }
            return;
        }
        self.seg.extend_from_slice(f);
        if loud {
            self.below = 0;
            self.voiced += 1;
        } else {
            self.below += 1;
        }
        if self.below >= CLOSE_FRAMES {
            self.open = false;
            self.above = 0;
            let seg = std::mem::take(&mut self.seg);
            if self.voiced >= MIN_VOICED {
                ev.push(GateEvent::Final(seg));
            } else {
                ev.push(GateEvent::Cancelled);
            }
            return;
        }
        if self.seg.len() >= MAX_SEG {
            // Long talker: finish this piece and carry straight on with a new one.
            ev.push(GateEvent::Final(std::mem::take(&mut self.seg)));
            self.voiced = 0;
            self.last_partial = 0;
            ev.push(GateEvent::Opened);
            return;
        }
        if self.seg.len() >= PARTIAL_MIN && self.seg.len() - self.last_partial >= PARTIAL_EVERY {
            self.last_partial = self.seg.len();
            ev.push(GateEvent::Partial(self.seg.clone()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(secs: f32, amp: f32) -> Vec<f32> {
        (0..(secs * SR as f32) as usize)
            .map(|i| amp * (i as f32 * 0.07).sin())
            .collect()
    }

    #[test]
    fn resampler_48k_to_16k() {
        let mut r = Resampler::new(48_000);
        let mut out = Vec::new();
        for _ in 0..10 {
            r.process(&vec![0.5; 4800], &mut out);
        }
        assert!((out.len() as i64 - 16_000).abs() <= 2, "{}", out.len());
        assert!(out.iter().all(|v| (v - 0.5).abs() < 1e-6));
    }

    #[test]
    fn resampler_44k1() {
        let mut r = Resampler::new(44_100);
        let mut out = Vec::new();
        for _ in 0..10 {
            r.process(&vec![0.1; 4410], &mut out);
        }
        assert!((out.len() as i64 - 16_000).abs() <= 2, "{}", out.len());
    }

    #[test]
    fn gate_speech_then_silence() {
        let mut g = Gate::new(-40.0);
        let mut ev = Vec::new();
        g.push(&tone(0.5, 0.0), &mut ev);
        assert!(ev.is_empty());
        g.push(&tone(2.5, 0.3), &mut ev);
        assert_eq!(ev[0], GateEvent::Opened);
        assert!(ev.iter().any(|e| matches!(e, GateEvent::Partial(_))));
        g.push(&tone(1.0, 0.0), &mut ev);
        match ev.last().unwrap() {
            GateEvent::Final(a) => assert!(a.len() > SR * 2),
            e => panic!("expected final, got {e:?}"),
        }
        assert!(!g.is_open());
    }

    #[test]
    fn gate_ignores_blip() {
        let mut g = Gate::new(-40.0);
        let mut ev = Vec::new();
        g.push(&tone(0.1, 0.3), &mut ev);
        g.push(&tone(1.0, 0.0), &mut ev);
        assert_eq!(ev, vec![GateEvent::Opened, GateEvent::Cancelled]);
    }
}
