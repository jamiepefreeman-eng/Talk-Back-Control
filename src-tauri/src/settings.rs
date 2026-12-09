//! Show settings, saved as JSON in the app's config folder.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default, rename_all = "camelCase")]
pub struct Channel {
    pub id: u32,
    pub name: String,
    pub color: String,
    /// 1-based input number on the audio interface.
    pub input: u16,
    /// Transcribe this channel.
    pub on: bool,
    /// This channel is allowed to fire the "calling FOH" alert.
    pub foh: bool,
    /// Voice gate threshold in dBFS. Speech louder than this opens the gate.
    pub threshold_db: f32,
}

impl Default for Channel {
    fn default() -> Self {
        Self {
            id: 1,
            name: "Talkback".into(),
            color: "#5aa9e6".into(),
            input: 1,
            on: true,
            foh: false,
            threshold_db: -42.0,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    /// Audio interface name; empty means the system default input.
    pub device: String,
    pub channels: Vec<Channel>,
    /// Phrases that mean "the MD is talking to FOH".
    pub foh: Vec<String>,
    /// Words to highlight in the transcript.
    pub hi: Vec<String>,
    /// Extra words Whisper should expect: names, song titles, gear.
    pub vocab: String,
    pub language: String,
    pub chime: bool,
    pub flash: bool,
    pub any: bool,
    pub font_size: u32,
    /// Optional path to a different Whisper model (.bin). Empty = bundled model.
    pub model_path: String,
    /// How many channels can be transcribed at the same instant.
    pub workers: u32,
    pub osc_enabled: bool,
    pub osc_host: String,
    pub osc_port: u16,
    pub osc_address: String,
}

impl Default for Settings {
    fn default() -> Self {
        let ch = |id: u32, name: &str, color: &str, foh: bool| Channel {
            id,
            name: name.into(),
            color: color.into(),
            input: id as u16,
            foh,
            ..Default::default()
        };
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect();
        Self {
            device: String::new(),
            channels: vec![
                ch(1, "MD", "#CF8035", true),
                ch(2, "Keys", "#5aa9e6", false),
                ch(3, "Drums", "#8bd17c", false),
                ch(4, "Bass", "#c792ea", false),
            ],
            foh: s(&["FOH", "front of house", "out front", "sound guy", "sound desk", "hey sound"]),
            hi: s(&[
                "monitor", "in-ear", "in ears", "wedge", "more", "less", "click", "feedback", "vocal",
                "guitar", "kick", "reverb", "too loud", "can't hear", "stop", "restart", "key change",
                "next song",
            ]),
            vocab: String::new(),
            language: "en".into(),
            chime: true,
            flash: true,
            any: false,
            font_size: 22,
            model_path: String::new(),
            workers: 2,
            osc_enabled: false,
            osc_host: "192.168.1.10".into(),
            osc_port: 10023,
            osc_address: "/talkback/foh".into(),
        }
    }
}

fn file(dir: &PathBuf) -> PathBuf {
    dir.join("settings.json")
}

pub fn load(dir: &PathBuf) -> Settings {
    std::fs::read_to_string(file(dir))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

pub fn save(dir: &PathBuf, s: &Settings) -> anyhow::Result<()> {
    std::fs::create_dir_all(dir)?;
    std::fs::write(file(dir), serde_json::to_string_pretty(s)?)?;
    Ok(())
}
