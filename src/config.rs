//! The choices kept between two launches.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;

use crate::engine::MARGIN_MS;

#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Tuning {
    pub delay_ms: f32,
    pub volume: f32,
}

impl Default for Tuning {
    fn default() -> Self {
        Self {
            delay_ms: 0.0,
            volume: 1.0,
        }
    }
}

/// A line in the window. Its id is empty until the user picks a device.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Headphone {
    pub id: String,
    pub name: String,
    #[serde(flatten)]
    pub tuning: Tuning,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub headphones: Vec<Headphone>,
    /// The settings of every device used so far, by id, for when it is picked again.
    pub remembered: BTreeMap<String, Tuning>,
    pub source: String,
    /// How far the sound stays behind the recording. A smaller margin is closer to the video.
    pub margin_ms: f32,
    /// The Windows output to return to. Only set while playing, so finding it at launch means that
    /// the app was cut short.
    pub restore: Option<String>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            headphones: vec![Headphone::default(); 2],
            remembered: BTreeMap::new(),
            source: String::new(),
            margin_ms: MARGIN_MS,
            restore: None,
        }
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_settings_from_the_two_headphone_version() {
        let old = r#"{"headphones": [
            {"id": "a", "name": "A", "delay_ms": 0.0, "volume": 1.0},
            {"id": "b", "name": "B", "delay_ms": 225.0, "volume": 0.5}
        ], "source": "s", "restore": null}"#;
        let config: Config = serde_json::from_str(old).unwrap();
        assert_eq!(config.headphones.len(), 2);
        assert_eq!(config.headphones[1].tuning.delay_ms, 225.0);
        assert_eq!(config.headphones[1].tuning.volume, 0.5);
        assert_eq!(config.margin_ms, MARGIN_MS);
        let again: Config = serde_json::from_slice(&serde_json::to_vec(&config).unwrap()).unwrap();
        assert!(again == config);
    }
}
