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
    pub follow_player: bool,
    pub stair_guidance: bool,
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
            follow_player: true,
            stair_guidance: true,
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
        match serde_json::from_str(&text) {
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

pub fn import_legacy_cg_stair_finder(path: &Path) -> Option<Settings> {
    let text = fs::read_to_string(path).ok()?;
    let legacy: LegacySettings = serde_json::from_str(&text).ok()?;
    let mut settings = Settings {
        cg_dir: legacy.cg_dir.map(PathBuf::from),
        window: legacy.window,
        dark_mode: legacy.dark_mode,
        npc_visible: legacy.npc_visible,
        follow_player: legacy.follow_player,
        top_most: legacy.top_most,
        ..Settings::default()
    };
    for zoom in legacy.map_zooms.unwrap_or_default() {
        if zoom.zoom > 0.0 && zoom.zoom.is_finite() {
            settings
                .map_zooms
                .insert(zoom.map_path.to_ascii_lowercase(), zoom.zoom);
        }
    }
    settings.clues = legacy
        .map_clues
        .unwrap_or_default()
        .into_iter()
        .filter_map(|clue| {
            let observed_at = clue
                .observed_at_utc_ticks
                .checked_sub(UNIX_EPOCH_DOTNET_TICKS)?
                / 10_000_000;
            (!clue.source_map_path.trim().is_empty()
                && !clue.name.trim().is_empty()
                && clue.east >= 0
                && clue.south >= 0)
                .then_some(MapClue {
                    name: clue.name,
                    east: clue.east,
                    south: clue.south,
                    source_map_path: clue.source_map_path,
                    source_map_name: clue.source_map_name,
                    observed_at,
                })
        })
        .collect();
    Some(settings)
}

/// Read a settings file from an old location without creating backups or any other file
/// beside it. Used only while copying legacy data into the portable program directory.
pub fn read_settings_without_writing(path: &Path) -> Option<Settings> {
    fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
}

const UNIX_EPOCH_DOTNET_TICKS: i64 = 621_355_968_000_000_000;

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct LegacySettings {
    cg_dir: Option<String>,
    window: Option<WindowBounds>,
    top_most: bool,
    dark_mode: bool,
    #[serde(default = "default_enabled")]
    npc_visible: bool,
    #[serde(default = "default_enabled")]
    follow_player: bool,
    map_clues: Option<Vec<LegacyClue>>,
    map_zooms: Option<Vec<LegacyZoom>>,
}

const fn default_enabled() -> bool {
    true
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct LegacyClue {
    source_map_path: String,
    source_map_name: String,
    name: String,
    east: i32,
    south: i32,
    observed_at_utc_ticks: i64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct LegacyZoom {
    map_path: String,
    zoom: f32,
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
