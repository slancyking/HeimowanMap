//! Portable settings and atomic persistence.

use cg_clues::MapClue;
use cg_core::ClientKind;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use thiserror::Error;

pub use cg_core::chinese::ChineseScript as GameTextScript;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LanguagePreference {
    #[default]
    Auto,
    Simplified,
    Traditional,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum UpdateSource {
    #[default]
    Auto,
    Gitee,
    GitHub,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowBounds {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Retained as the BlueCG directory for settings files written by older
    /// releases. New adapters store their directories in `client_dirs`.
    pub cg_dir: Option<PathBuf>,
    pub client_dirs: BTreeMap<ClientKind, PathBuf>,
    pub window: Option<WindowBounds>,
    pub window_layout_version: u8,
    pub dark_mode: bool,
    pub npc_visible: bool,
    pub ground_items_visible: bool,
    pub npc_finder_sound: bool,
    pub follow_player: bool,
    pub stair_guidance: bool,
    pub sight_visible: bool,
    pub sync_enabled: bool,
    pub gathering_visible: bool,
    pub gathering_mining_visible: bool,
    pub gathering_hunting_visible: bool,
    pub gathering_logging_visible: bool,
    pub gathering_cutting_visible: bool,
    pub annotation_npc_visible: bool,
    pub annotation_gathering_visible: bool,
    pub annotation_monster_visible: bool,
    pub annotation_event_visible: bool,
    pub annotation_location_visible: bool,
    pub top_most: bool,
    pub update_source: UpdateSource,
    pub game_text_script: GameTextScript,
    pub language_preference: LanguagePreference,
    pub map_zooms: BTreeMap<String, f32>,
    pub clues: Vec<MapClue>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            cg_dir: None,
            client_dirs: BTreeMap::new(),
            window: None,
            window_layout_version: 0,
            dark_mode: false,
            npc_visible: true,
            ground_items_visible: true,
            npc_finder_sound: true,
            follow_player: true,
            stair_guidance: true,
            sight_visible: false,
            sync_enabled: true,
            gathering_visible: false,
            gathering_mining_visible: true,
            gathering_hunting_visible: true,
            gathering_logging_visible: true,
            gathering_cutting_visible: true,
            annotation_npc_visible: true,
            annotation_gathering_visible: true,
            annotation_monster_visible: true,
            annotation_event_visible: true,
            annotation_location_visible: true,
            top_most: false,
            update_source: UpdateSource::Auto,
            game_text_script: GameTextScript::default(),
            language_preference: LanguagePreference::Auto,
            map_zooms: BTreeMap::new(),
            clues: Vec::new(),
        }
    }
}

#[derive(Debug, Error)]
pub enum SettingsError {
    #[error("unable to read or write settings: {0}")]
    Io(#[from] io::Error),
    #[error("unable to encode settings: {0}")]
    Serialize(#[from] serde_json::Error),
}

#[derive(Clone, Debug)]
pub struct SettingsStore {
    portable_path: PathBuf,
    fallback_path: PathBuf,
}

impl SettingsStore {
    pub fn new(portable_path: impl Into<PathBuf>, fallback_path: impl Into<PathBuf>) -> Self {
        Self {
            portable_path: portable_path.into(),
            fallback_path: fallback_path.into(),
        }
    }

    pub fn load(&self) -> Settings {
        if !self.exists() {
            return Settings::default();
        }
        let path = if self.portable_path.exists() {
            &self.portable_path
        } else if self.fallback_path.exists() {
            &self.fallback_path
        } else {
            return Settings::default();
        };
        let Ok(text) = fs::read_to_string(path) else {
            return Settings::default();
        };
        match decode_settings(&text) {
            Ok(settings) => settings,
            Err(_) => {
                let backup = path.with_extension("json.bak");
                let _ = fs::copy(path, backup);
                Settings::default()
            }
        }
    }

    pub fn exists(&self) -> bool {
        self.portable_path.exists() || self.fallback_path.exists()
    }

    pub fn save(&self, settings: &Settings) -> Result<PathBuf, SettingsError> {
        match save_to(&self.portable_path, settings) {
            Ok(()) => Ok(self.portable_path.clone()),
            Err(portable_error) => {
                save_to(&self.fallback_path, settings)?;
                let _ = portable_error;
                Ok(self.fallback_path.clone())
            }
        }
    }

    pub fn save_fallback(&self, settings: &Settings) -> Result<PathBuf, SettingsError> {
        save_to(&self.fallback_path, settings)?;
        Ok(self.fallback_path.clone())
    }
}

impl Settings {
    /// Applies system-language detection only while the user has left the
    /// preference on automatic. Returns whether the effective script changed.
    pub fn apply_automatic_language(&mut self, detected: GameTextScript) -> bool {
        if self.language_preference != LanguagePreference::Auto || self.game_text_script == detected
        {
            return false;
        }
        self.game_text_script = detected;
        true
    }

    pub fn set_game_text_script(&mut self, script: GameTextScript) {
        self.language_preference = match script {
            GameTextScript::Simplified => LanguagePreference::Simplified,
            GameTextScript::Traditional => LanguagePreference::Traditional,
        };
        self.game_text_script = script;
    }

    /// Migrates the original single-directory setting into the per-client map.
    /// Returns whether anything changed so callers can persist the upgrade.
    pub fn migrate_client_directories(&mut self) -> bool {
        let before = self.client_dirs.get(&ClientKind::BlueCg).cloned();
        if before.is_none() {
            if let Some(directory) = self.cg_dir.clone() {
                self.client_dirs.insert(ClientKind::BlueCg, directory);
            }
        }
        let canonical = self.client_dirs.get(&ClientKind::BlueCg).cloned();
        let changed = before != canonical || self.cg_dir != canonical;
        self.cg_dir = canonical;
        changed
    }

    pub fn client_dir(&self, client: ClientKind) -> Option<&Path> {
        if let Some(directory) = self.client_dirs.get(&client) {
            Some(directory.as_path())
        } else if client == ClientKind::BlueCg {
            self.cg_dir.as_deref()
        } else {
            None
        }
    }

    pub fn set_client_dir(&mut self, client: ClientKind, directory: PathBuf) {
        self.client_dirs.insert(client, directory);
        if client == ClientKind::BlueCg {
            self.cg_dir = self.client_dirs.get(&ClientKind::BlueCg).cloned();
        }
    }

    pub fn remove_client_dir(&mut self, client: ClientKind) {
        self.client_dirs.remove(&client);
        if client == ClientKind::BlueCg {
            self.cg_dir = None;
        }
    }
}
/// Read a settings file from an old location without creating backups or any other file
/// beside it. Used only while copying legacy data into the portable program directory.
pub fn read_settings_without_writing(path: &Path) -> Option<Settings> {
    fs::read_to_string(path)
        .ok()
        .and_then(|text| decode_settings(&text).ok())
}

fn decode_settings(text: &str) -> Result<Settings, serde_json::Error> {
    let value: serde_json::Value = serde_json::from_str(text)?;
    let legacy_without_preference = value.get("language_preference").is_none();
    // Unknown fields from older builds (including sync_endpoint) are ignored.
    let mut settings: Settings = serde_json::from_value(value)?;
    // Older versions had no automatic mode. A stored simplified script must
    // therefore have been an explicit user choice; traditional remains the
    // legacy default and is allowed to follow system detection.
    if legacy_without_preference
        && settings.game_text_script == GameTextScript::Simplified
        && settings.language_preference == LanguagePreference::Auto
    {
        settings.language_preference = LanguagePreference::Simplified;
    }
    Ok(settings)
}

fn save_to(path: &Path, settings: &Settings) -> Result<(), SettingsError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let text = serde_json::to_string_pretty(settings)?;
    let extension = path
        .extension()
        .and_then(|value| value.to_str())
        .map(|value| format!("{value}.tmp"))
        .unwrap_or_else(|| "tmp".into());
    let temp = path.with_extension(extension);
    let mut file = fs::File::create(&temp)?;
    file.write_all(text.as_bytes())?;
    file.sync_all()?;
    drop(file);
    if let Err(error) = fs::rename(&temp, path) {
        let _ = fs::remove_file(&temp);
        return Err(error.into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maze_sharing_defaults_on_and_keeps_explicit_opt_out() {
        for initial in [
            Settings::default(),
            decode_settings(r#"{"sync_endpoint":"wss://example.org"}"#).unwrap(),
        ] {
            assert_eq!(serde_json::to_value(initial).unwrap()["sync_enabled"], true);
        }
        let off = decode_settings(r#"{"sync_enabled":false,"sync_endpoint":"wss://example.org"}"#)
            .unwrap();
        let restored = decode_settings(&serde_json::to_string(&off).unwrap()).unwrap();
        assert!(!restored.sync_enabled);
    }

    #[test]
    fn obsolete_connection_settings_are_ignored_and_never_written_back() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("settings.json");
        let store = SettingsStore::new(&path, root.path().join("fallback.json"));
        for endpoint in [
            serde_json::json!("ws://127.0.0.1:60001/v1/maze/sync"),
            serde_json::json!("wss://example.org:60001/v1/maze/sync"),
            serde_json::json!({"invalid":"address"}),
        ] {
            let input = serde_json::json!({
                "sync_endpoint": endpoint, "sync_endpoint_version": 1,
                "sync_server": "旧区服", "sync_enabled": false, "dark_mode": true,
            });
            fs::write(&path, input.to_string()).unwrap();
            let settings = store.load();
            assert!(!settings.sync_enabled);
            assert!(settings.dark_mode);
            store.save(&settings).unwrap();
            let saved: serde_json::Value =
                serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
            for key in ["sync_endpoint", "sync_endpoint_version", "sync_server"] {
                assert!(saved.get(key).is_none(), "{key}");
            }
            assert_eq!(store.load(), settings);
        }
    }

    #[test]
    fn ground_items_default_on_for_legacy_settings_but_respect_explicit_false() {
        let legacy = decode_settings(r#"{"npc_visible":false}"#).unwrap();
        assert!(legacy.ground_items_visible);
        assert!(!legacy.npc_visible);
        let disabled = decode_settings(r#"{"ground_items_visible":false}"#).unwrap();
        assert!(!disabled.ground_items_visible);
    }

    #[test]
    fn npc_finder_sound_defaults_on_for_existing_settings() {
        let legacy = decode_settings(r#"{"dark_mode":false}"#).unwrap();
        assert!(legacy.npc_finder_sound);
    }

    #[test]
    fn npc_finder_sound_round_trips_when_disabled() {
        let changed = Settings {
            npc_finder_sound: false,
            ..Settings::default()
        };
        let encoded = serde_json::to_string(&changed).unwrap();
        assert!(!decode_settings(&encoded).unwrap().npc_finder_sound);
    }
}
