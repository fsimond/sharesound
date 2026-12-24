//! The choices kept between two launches.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};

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
            .and_then(|path| fs::read(path).ok())
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) {
        let Some(path) = path() else { return };
        if let (Some(folder), Ok(text)) = (path.parent(), serde_json::to_vec_pretty(self)) {
            let _ = fs::create_dir_all(folder);
            let _ = replace(&path, &text);
        }
    }
}

/// Writes a new file first, so that a save that is cut short leaves the old settings as they were.
fn replace(path: &Path, text: &[u8]) -> std::io::Result<()> {
    let new = path.with_extension("new");
    let mut file = File::create(&new)?;
    file.write_all(text)?;
    file.sync_all()?;
    drop(file);
    fs::rename(new, path)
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
