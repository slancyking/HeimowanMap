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
