//! The choices kept between two launches.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Headphone {
    pub id: String,
    pub name: String,
    pub delay_ms: f32,
    pub volume: f32,
}

impl Default for Headphone {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            delay_ms: 0.0,
            volume: 1.0,
        }
    }
}

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub headphones: [Headphone; 2],
    pub source: String,
    /// The Windows output to return to. Only set while playing, so finding it at launch means that
    /// the app was cut short.
    pub restore: Option<String>,
}

fn path() -> Option<PathBuf> {
    let folder = match std::env::var_os("SHARESOUND_DATA") {
        Some(folder) => PathBuf::from(folder),
        None => PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("ShareSound"),
    };
    Some(folder.join("config.json"))
}

impl Config {
    pub fn load() -> Self {
        path()
            .and_then(|path| std::fs::read(path).ok())
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) {
        let Some(path) = path() else { return };
        if let (Some(folder), Ok(text)) = (path.parent(), serde_json::to_vec_pretty(self)) {
            let _ = std::fs::create_dir_all(folder);
            let _ = std::fs::write(path, text);
        }
    }
}
