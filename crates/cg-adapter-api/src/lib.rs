//! Stable in-process contract between the common application and client
//! adapters.
//!
//! This is a Rust static-library boundary. ABI-sensitive C wrappers, if ever
//! needed for independently distributed DLLs, belong in a separate layer.

pub mod entities;
pub mod identity;
pub mod locator;
pub mod process;

pub use entities::{GroundItem, Npc, Portal};
pub use identity::MemoryIdentity;
pub use process::{ProcessError, ReadOnlyProcess};

use cg_core::{Cell, ClientKind, CollisionMode};

pub trait MemorySource {
    fn read(&self, address: usize, size: usize) -> Result<Vec<u8>, ProcessError>;
}

impl MemorySource for ReadOnlyProcess {
    fn read(&self, address: usize, size: usize) -> Result<Vec<u8>, ProcessError> {
        ReadOnlyProcess::read(self, address, size)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClientCapabilities {
    pub character_name: bool,
    pub dynamic_npcs: bool,
    pub ground_items: bool,
    pub dynamic_portals: bool,
    /// Whether this client's product profile exposes the voluntary author
    /// support entry. This is presentation capability, kept with the adapter
    /// so UI code does not branch on client names.
    pub author_support: bool,
}

pub const fn capabilities_for(client: ClientKind) -> ClientCapabilities {
    match client {
        ClientKind::BlueCg => ClientCapabilities {
            character_name: true,
            dynamic_npcs: true,
            ground_items: true,
            dynamic_portals: true,
            author_support: true,
        },
        ClientKind::MainlandClassic3000 => ClientCapabilities {
            character_name: true,
            dynamic_npcs: true,
            ground_items: false,
            dynamic_portals: false,
            author_support: false,
        },
    }
}

/// Client-owned resource layout consumed by the neutral map parser.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResourceProfile {
    pub id: &'static str,
    /// GraphicInfo files in the client's actual load order.
    pub graphic_info_paths: &'static [&'static str],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AdapterInfo {
    pub client: ClientKind,
    pub profile_id: &'static str,
    pub capabilities: ClientCapabilities,
    pub resources: ResourceProfile,
}

/// One compiled adapter. The host selects among linked adapters without
/// knowing any executable names, addresses, encodings, or resource filenames.
pub trait ClientAdapter: Sync {
    fn info(&self) -> AdapterInfo;
    fn matches_process_name(&self, process_name: &str) -> bool;
    fn open(&self, process_id: u32) -> Result<Box<dyn GameSession>, ProcessError>;
}

/// A live, read-only client session.
pub trait GameSession {
    fn info(&self) -> AdapterInfo;
    fn read(&self, include_npcs: bool) -> GameSnapshot;
    /// Ground items and NPCs can be requested independently in the same read.
    fn read_with_items(&self, include_npcs: bool, _include_items: bool) -> GameSnapshot {
        self.read(include_npcs)
    }
    fn read_player_if_active(&self) -> Option<Cell>;
    /// Discard a movement sample if the game has already switched floors.
    fn read_player_on_map(&self, expected: &str) -> Option<Cell> {
        let snapshot = self.read(false);
        snapshot
            .map_path
            .as_deref()?
            .eq_ignore_ascii_case(expected)
            .then_some(snapshot.player)
            .flatten()
    }
    /// Human-readable verification details for diagnostics only.
    fn layout_debug(&self) -> String;
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GameSnapshot {
    pub memory_identity: MemoryIdentity,
    pub map_name: String,
    pub map_path: Option<String>,
    pub player: Option<Cell>,
    pub collision_mode: Option<CollisionMode>,
    pub portals: Vec<Portal>,
    /// False when NPCs were skipped or the list could not be read. An empty
    /// but valid list is evidence that a tracked NPC left the visible area.
    pub npc_list_valid: bool,
    pub npcs: Vec<Npc>,
    /// Stationary markers, kept apart from moving NPCs and portal detection.
    pub ground_items: Vec<GroundItem>,
}
