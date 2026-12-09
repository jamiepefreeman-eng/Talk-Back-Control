//! Audio capture → per-channel voice gates → Whisper worker pool → UI events.
//!
//! Everything runs on this computer. No audio or text leaves the machine
//! (except the optional OSC message the user turns on).

use crate::gate::{self, Gate, GateEvent, Resampler, SR};
use crate::settings::Settings;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use serde::Serialize;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter};
use whisper_rs::{FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters};

// ---------- events sent to the UI ----------

#[derive(Serialize, Clone)]
pub struct Level {
    pub id: u32,
    pub db: f32,
    pub open: bool,
}

#[derive(Serialize, Clone)]
pub struct SpeechEvent {
    pub ch: u32,
    pub utt: u64,
    /// "open" when someone starts talking, "cancel" if it was just a blip.
    pub state: &'static str,
}

#[derive(Serialize, Clone)]
pub struct TextEvent {
    pub ch: u32,
    pub utt: u64,
    pub text: String,
    #[serde(rename = "final")]
    pub is_final: bool,
    /// How long Whisper took, in ms.
    pub ms: u64,
}

#[derive(Serialize, Clone)]
pub struct EngineEvent {
    pub state: String,
    pub message: String,
}

#[derive(Serialize, Clone)]
pub struct DeviceInfo {
    pub name: String,
    pub channels: u16,
    pub default: bool,
}

#[derive(Serialize, Clone)]
pub struct StartInfo {
    pub device: String,
    pub channels: u16,
    pub sample_rate: u32,
    pub model: String,
    pub workers: u32,
    pub missing: Vec<String>,
}

fn engine_msg(app: &AppHandle, state: &str, message: impl Into<String>) {
    let _ = app.emit("tbc://engine", EngineEvent { state: state.into(), message: message.into() });
}

// ---------- devices ----------

pub fn list_devices() -> Result<Vec<DeviceInfo>, String> {
    let host = cpal::default_host();
    let default_name = host.default_input_device().and_then(|d| d.name().ok()).unwrap_or_default();
    let mut out = Vec::new();
    for d in host.input_devices().map_err(|e| e.to_string())? {
        let name = match d.name() {
            Ok(n) => n,
            Err(_) => continue,
        };
        let channels = d
            .supported_input_configs()
            .map(|it| it.map(|c| c.channels()).max().unwrap_or(0))
            .unwrap_or(0);
        out.push(DeviceInfo { default: name == default_name, name, channels });
    }
    Ok(out)
}

fn pick_device(name: &str) -> Result<cpal::Device, String> {
    let host = cpal::default_host();
    if name.is_empty() {
        return host.default_input_device().ok_or_else(|| "No audio input found".to_string());
    }
    host.input_devices()
        .map_err(|e| e.to_string())?
        .find(|d| d.name().map(|n| n == name).unwrap_or(false))
        .ok_or_else(|| format!("Audio interface \"{name}\" isn't connected"))
}

/// Pick the config with the most channels, preferring float samples and 48 kHz.
fn pick_config(dev: &cpal::Device) -> Result<cpal::SupportedStreamConfig, String> {
    let mut best: Option<cpal::SupportedStreamConfigRange> = None;
    for c in dev.supported_input_configs().map_err(|e| e.to_string())? {
        let score = |c: &cpal::SupportedStreamConfigRange| {
            (c.channels() as u32) * 10 + if c.sample_format() == cpal::SampleFormat::F32 { 1 } else { 0 }
        };
        if best.as_ref().map(|b| score(&c) > score(b)).unwrap_or(true) {
            best = Some(c);
        }
    }
    let range = best.ok_or("This input has no usable formats")?;
    let (lo, hi) = (range.min_sample_rate().0, range.max_sample_rate().0);
    let rate = if lo <= 48_000 && hi >= 48_000 { 48_000 } else if hi < 48_000 { hi } else { lo };
    Ok(range.with_sample_rate(cpal::SampleRate(rate)))
}

// ---------- job queue ----------

struct Job {
    ch: u32,
    utt: u64,
    audio: Vec<f32>,
    is_final: bool,
}

/// Finals always jump ahead of previews; only the newest preview per channel is kept.
struct Queue {
    q: Mutex<VecDeque<Job>>,
    cv: Condvar,
}

impl Queue {
    fn push(&self, job: Job) {
        let mut q = self.q.lock().unwrap();
        q.retain(|j| !(j.ch == job.ch && !j.is_final));
        if job.is_final {
            let pos = q.iter().position(|j| !j.is_final).unwrap_or(q.len());
            q.insert(pos, job);
        } else if q.len() < 6 {
            q.push_back(job);
        }
        self.cv.notify_one();
    }

    fn pop(&self, stop: &AtomicBool) -> Option<Job> {
        let mut q = self.q.lock().unwrap();
        loop {
            if stop.load(Ordering::Relaxed) {
                return None;
            }
            if let Some(j) = q.pop_front() {
                return Some(j);
            }
            q = self.cv.wait_timeout(q, Duration::from_millis(100)).unwrap().0;
        }
    }
}

// ---------- transcription ----------

/// Strip Whisper's sound tags like "[MUSIC]" / "(applause)" and well-known hallucinations.
pub fn clean(raw: &str) -> String {
    let mut out = String::new();
    let mut depth = 0i32;
    for c in raw.chars() {
        match c {
            '[' | '(' | '*' if c != '*' || depth == 0 => depth += 1,
            '*' => depth = (depth - 1).max(0),
            ']' | ')' => depth = (depth - 1).max(0),
            _ if depth == 0 => out.push(c),
            _ => {}
        }
    }
    let t = out.split_whitespace().collect::<Vec<_>>().join(" ");
    let key: String = t.to_lowercase().chars().filter(|c| c.is_alphanumeric() || *c == ' ').collect();
    const JUNK: [&str; 6] = [
        "you",
        "thanks for watching",
        "thank you for watching",
        "please subscribe",
        "subtitles by the amaraorg community",
        "",
    ];
    if JUNK.contains(&key.trim()) {
        return String::new();
    }
    t
}

fn worker(
    ctx: Arc<WhisperContext>,
    q: Arc<Queue>,
    app: AppHandle,
    prompt: String,
    lang: String,
    threads: i32,
    stop: Arc<AtomicBool>,
) {
    let mut state = match ctx.create_state() {
        Ok(s) => s,
        Err(e) => {
            engine_msg(&app, "error", format!("Whisper failed to start: {e}"));
            return;
        }
    };
    while let Some(job) = q.pop(&stop) {
        let t0 = Instant::now();
        let mut p = FullParams::new(SamplingStrategy::Greedy { best_of: 1 });
        p.set_n_threads(threads);
        p.set_translate(false);
        p.set_language(Some(lang.as_str()));
        p.set_no_context(true);
        p.set_single_segment(true);
        p.set_print_special(false);
        p.set_print_progress(false);
        p.set_print_realtime(false);
        p.set_print_timestamps(false);
        p.set_suppress_blank(true);
        p.set_temperature(0.0);
        if !prompt.is_empty() {
            p.set_initial_prompt(&prompt);
        }
        // Whisper wants at least ~1 s of audio; pad short phrases with silence.
        let mut audio = job.audio;
        if audio.len() < SR + SR / 4 {
            audio.resize(SR + SR / 4, 0.0);
        }
        let text = match state.full(p, &audio) {
            Ok(()) => {
                let mut s = String::new();
                for i in 0..state.full_n_segments() {
                    if let Some(seg) = state.get_segment(i) {
                        if seg.no_speech_probability() > 0.6 {
                            continue;
                        }
                        if let Ok(t) = seg.to_str_lossy() {
                            s.push_str(&t);
                            s.push(' ');
                        }
                    }
                }
                clean(&s)
            }
            Err(e) => {
                eprintln!("whisper error: {e}");
                String::new()
            }
        };
        let _ = app.emit(
            "tbc://text",
            TextEvent {
                ch: job.ch,
                utt: job.utt,
                text,
                is_final: job.is_final,
                ms: t0.elapsed().as_millis() as u64,
            },
        );
    }
}

/// Words Whisper should expect, so "FOH", names and song titles come out right.
fn build_prompt(s: &Settings) -> String {
    let mut words: Vec<String> = Vec::new();
    for w in s.foh.iter().chain(s.hi.iter()) {
        if !words.iter().any(|x| x.eq_ignore_ascii_case(w)) {
            words.push(w.clone());
        }
    }
    for c in &s.channels {
        words.push(c.name.clone());
    }
    let mut p = String::from("Band talkback to front of house (FOH) during a live show. ");
    if !s.vocab.trim().is_empty() {
        p.push_str(s.vocab.trim());
        p.push_str(". ");
    }
    p.push_str(&words.join(", "));
    p.push('.');
    p
}

// ---------- engine ----------

pub struct EngineHandle {
    stop: Arc<AtomicBool>,
    threads: Vec<JoinHandle<()>>,
}

impl EngineHandle {
    pub fn stop(self) {
        self.stop.store(true, Ordering::Relaxed);
        for t in self.threads {
            let _ = t.join();
        }
    }
}

pub fn start(app: AppHandle, s: Settings, model: PathBuf) -> Result<(EngineHandle, StartInfo), String> {
    let stop = Arc::new(AtomicBool::new(false));
    let mut threads = Vec::new();

    // 1. Load the speech model once; every worker shares it.
    engine_msg(&app, "loading", "Loading speech model…");
    let mut cp = WhisperContextParameters::default();
    cp.use_gpu(true);
    let ctx = WhisperContext::new_with_params(&*model.to_string_lossy(), cp)
        .map_err(|e| format!("Couldn't load the speech model ({}): {e}", model.display()))?;
    let ctx = Arc::new(ctx);

    // 2. Worker pool: this many channels can be transcribed at the same instant.
    let queue = Arc::new(Queue { q: Mutex::new(VecDeque::new()), cv: Condvar::new() });
    let workers = s.workers.clamp(1, 8);
    let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4) as u32;
    let per = (cores / workers).clamp(1, 8) as i32;
    let prompt = build_prompt(&s);
    let lang = if s.language.trim().is_empty() { "en".to_string() } else { s.language.trim().to_string() };
    for _ in 0..workers {
        let (c, q, a, p, l, st) =
            (ctx.clone(), queue.clone(), app.clone(), prompt.clone(), lang.clone(), stop.clone());
        threads.push(std::thread::spawn(move || worker(c, q, a, p, l, per, st)));
    }

    // 3. Audio thread: owns the input stream (streams can't move between threads on macOS).
    let (tx, rx) = mpsc::sync_channel::<Vec<f32>>(256);
    let (ready_tx, ready_rx) = mpsc::channel::<Result<(String, u16, u32), String>>();
    {
        let stop = stop.clone();
        let app = app.clone();
        let want = s.device.clone();
        threads.push(std::thread::spawn(move || {
            let built = (|| -> Result<(cpal::Stream, String, u16, u32), String> {
                let dev = pick_device(&want)?;
                let name = dev.name().unwrap_or_else(|_| "Audio input".into());
                let sc = pick_config(&dev)?;
                let fmt = sc.sample_format();
                let cfg: cpal::StreamConfig = sc.into();
                let mk_err = || {
                    let a = app.clone();
                    move |e: cpal::StreamError| engine_msg(&a, "error", format!("Audio input error: {e}"))
                };
                let stream = match fmt {
                    cpal::SampleFormat::F32 => dev.build_input_stream(
                        &cfg,
                        move |d: &[f32], _: &_| {
                            let _ = tx.try_send(d.to_vec());
                        },
                        mk_err(),
                        None,
                    ),
                    cpal::SampleFormat::I16 => dev.build_input_stream(
                        &cfg,
                        move |d: &[i16], _: &_| {
                            let _ = tx.try_send(d.iter().map(|&v| v as f32 / 32_768.0).collect());
                        },
                        mk_err(),
                        None,
                    ),
                    cpal::SampleFormat::I32 => dev.build_input_stream(
                        &cfg,
                        move |d: &[i32], _: &_| {
                            let _ = tx.try_send(d.iter().map(|&v| v as f32 / 2_147_483_648.0).collect());
                        },
                        mk_err(),
                        None,
                    ),
                    cpal::SampleFormat::U16 => dev.build_input_stream(
                        &cfg,
                        move |d: &[u16], _: &_| {
                            let _ = tx.try_send(d.iter().map(|&v| (v as f32 - 32_768.0) / 32_768.0).collect());
                        },
                        mk_err(),
                        None,
                    ),
                    other => return Err(format!("Unsupported sample format {other:?}")),
                }
                .map_err(|e| format!("Couldn't open {name}: {e}"))?;
                stream.play().map_err(|e| format!("Couldn't start {name}: {e}"))?;
                Ok((stream, name, cfg.channels, cfg.sample_rate.0))
            })();
            match built {
                Ok((stream, name, ch, sr)) => {
                    let _ = ready_tx.send(Ok((name, ch, sr)));
                    while !stop.load(Ordering::Relaxed) {
                        std::thread::sleep(Duration::from_millis(50));
                    }
                    drop(stream);
                }
                Err(e) => {
                    let _ = ready_tx.send(Err(e));
                }
            }
        }));
    }

    let (dev_name, n_ch, rate) = match ready_rx.recv_timeout(Duration::from_secs(10)) {
        Ok(Ok(v)) => v,
        Ok(Err(e)) => {
            stop.store(true, Ordering::Relaxed);
            return Err(e);
        }
        Err(_) => {
            stop.store(true, Ordering::Relaxed);
            return Err("The audio interface didn't respond".into());
        }
    };

    // 4. Processing thread: split channels, meter, gate, queue speech for Whisper.
    let mut missing = Vec::new();
    struct Ch {
        id: u32,
        idx: usize,
        on: bool,
        rs: Resampler,
        gate: Gate,
        utt: u64,
        peak: f32,
    }
    let mut chans: Vec<Ch> = Vec::new();
    for c in &s.channels {
        let idx = c.input.max(1) as usize - 1;
        if idx >= n_ch as usize {
            missing.push(format!("{} (input {})", c.name, c.input));
            continue;
        }
        chans.push(Ch {
            id: c.id,
            idx,
            on: c.on,
            rs: Resampler::new(rate),
            gate: Gate::new(c.threshold_db),
            utt: (c.id as u64) << 32,
            peak: -120.0,
        });
    }
    {
        let stop = stop.clone();
        let app = app.clone();
        let queue = queue.clone();
        let n = n_ch as usize;
        threads.push(std::thread::spawn(move || {
            let mut mono = Vec::new();
            let mut down = Vec::new();
            let mut ev = Vec::new();
            let mut last_meter = Instant::now();
            while !stop.load(Ordering::Relaxed) {
                let block = match rx.recv_timeout(Duration::from_millis(100)) {
                    Ok(b) => b,
                    Err(mpsc::RecvTimeoutError::Timeout) => continue,
                    Err(_) => break,
                };
                for c in chans.iter_mut() {
                    mono.clear();
                    mono.extend(block.iter().skip(c.idx).step_by(n).copied());
                    c.peak = c.peak.max(gate::db(&mono));
                    if !c.on {
                        continue;
                    }
                    down.clear();
                    c.rs.process(&mono, &mut down);
                    ev.clear();
                    c.gate.push(&down, &mut ev);
                    for e in ev.drain(..) {
                        match e {
                            GateEvent::Opened => {
                                c.utt += 1;
                                let _ = app.emit("tbc://speech", SpeechEvent { ch: c.id, utt: c.utt, state: "open" });
                            }
                            GateEvent::Cancelled => {
                                let _ = app.emit("tbc://speech", SpeechEvent { ch: c.id, utt: c.utt, state: "cancel" });
                            }
                            GateEvent::Partial(a) => {
                                queue.push(Job { ch: c.id, utt: c.utt, audio: a, is_final: false })
                            }
                            GateEvent::Final(a) => {
                                queue.push(Job { ch: c.id, utt: c.utt, audio: a, is_final: true })
                            }
                        }
                    }
                }
                if last_meter.elapsed() >= Duration::from_millis(50) {
                    last_meter = Instant::now();
                    let levels: Vec<Level> = chans
                        .iter_mut()
                        .map(|c| {
                            let l = Level { id: c.id, db: c.peak, open: c.gate.is_open() };
                            c.peak = -120.0;
                            l
                        })
                        .collect();
                    let _ = app.emit("tbc://level", levels);
                }
            }
        }));
    }

    let info = StartInfo {
        device: dev_name,
        channels: n_ch,
        sample_rate: rate,
        model: model.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default(),
        workers,
        missing,
    };
    engine_msg(&app, "listening", format!("Listening on {} ({} inputs)", info.device, info.channels));
    Ok((EngineHandle { stop, threads }, info))
}

#[cfg(test)]
mod tests {
    use super::clean;

    #[test]
    fn cleans_tags_and_junk() {
        assert_eq!(clean(" [MUSIC] hey FOH (laughs) more vocal "), "hey FOH more vocal");
        assert_eq!(clean(" Thanks for watching! "), "");
        assert_eq!(clean("*inaudible*"), "");
        assert_eq!(clean("Thank you, that's better"), "Thank you, that's better");
    }
}
