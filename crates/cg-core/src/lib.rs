//! Shared domain types for the independent Rust map helper.

pub mod chinese;
use serde::{Deserialize, Serialize};
use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Cell {
    pub east: i32,
    pub south: i32,
}

impl Cell {
    pub const fn new(east: i32, south: i32) -> Self {
        Self { east, south }
    }
}

impl fmt::Display for Cell {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "({},{})", self.east, self.south)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum CellKind {
    Walkable,
    Wall,
    WallInterior,
    Unexplored,
    Teleport,
}

impl CellKind {
    pub const fn is_known_walkable(self) -> bool {
        matches!(self, Self::Walkable | Self::Teleport)
    }

    pub const fn is_blocked(self) -> bool {
        matches!(self, Self::Wall | Self::WallInterior)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum CollisionMode {
    /// Build collision from both map layers and GraphicInfo walk values.
    GraphicInfo,
    /// Use bit 0 of the high flag byte as the server-provided wall bit.
    Flags,
}

impl CollisionMode {
    pub const fn from_runtime_value(value: i32) -> Self {
        if value == 1 {
            Self::Flags
        } else {
            // 0x00466720 only special-cases value 1; every other value falls
            // through to the GraphicInfo builder at 0x00462170.
            Self::GraphicInfo
        }
    }
}

/// A client family for which the application has an explicit adapter.
///
/// This identifier is shared by process discovery, settings, resource loading,
/// and UI presentation. Runtime details such as addresses and file manifests
/// stay in the client adapter instead of being inferred from this enum.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "kebab-case")]
pub enum ClientKind {
    #[default]
    #[serde(rename = "bluecg")]
    BlueCg,
    #[serde(rename = "mainland-classic-3000")]
    MainlandClassic3000,
}

impl ClientKind {
    pub const ALL: [Self; 2] = [Self::BlueCg, Self::MainlandClassic3000];

    pub const fn id(self) -> &'static str {
        match self {
            Self::BlueCg => "bluecg",
            Self::MainlandClassic3000 => "mainland-classic-3000",
        }
    }

    pub const fn display_name(self) -> &'static str {
        match self {
            Self::BlueCg => "水蓝魔力（BlueCG）",
            Self::MainlandClassic3000 => "大陆怀旧服 3.0.0",
        }
    }

    pub const fn short_name(self) -> &'static str {
        match self {
            Self::BlueCg => "BlueCG",
            Self::MainlandClassic3000 => "怀旧服 3.0",
        }
    }

    /// User-facing product name. The two single-client builds intentionally
    /// carry distinct names so they remain distinguishable on the desktop and
    /// in update prompts.
    pub const fn product_name(self) -> &'static str {
        match self {
            Self::BlueCg => "黑魔丸地图助手",
            Self::MainlandClassic3000 => "黑魔丸怀旧服地图助手",
        }
    }

    /// Installed executable name. BlueCG keeps the historical `heimowan-map.exe`
    /// name so old builds can upgrade in place; the classic product uses its own
    /// filename to make the two desktop installs distinct.
    pub const fn executable_name(self) -> &'static str {
        match self {
            Self::BlueCg => "heimowan-map.exe",
            Self::MainlandClassic3000 => "heimowan-map-classic.exe",
        }
    }

    /// Main executable used to validate a manually selected installation.
    pub const fn directory_executable(self) -> &'static str {
        match self {
            Self::BlueCg => "bluecg.exe",
            Self::MainlandClassic3000 => "cg_se_3000.exe",
        }
    }

    pub fn matches_directory(self, directory: &std::path::Path) -> bool {
        directory.is_dir()
            && directory.join("map").is_dir()
            && directory.join(self.directory_executable()).is_file()
    }
}
