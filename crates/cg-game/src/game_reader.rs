//! Reads one coherent best-effort snapshot of the supported game state.

use crate::identity::{decode_character_name, decode_line_name, MemoryIdentity};
use crate::map_locator::{build_map_path, decode_map_name, parse_player_cell};
use crate::memory_layout::{fallback_layout, resolve_layout_from_image, ResolvedLayout};
use crate::npc::{parse_npcs, parse_portals, Npc, Portal};
use crate::profile::{BlueCgProfile, BLUECG};
use crate::readonly_process::{ProcessError, ReadOnlyProcess};
use cg_core::{Cell, CollisionMode};

pub trait MemorySource {
    fn read(&self, address: usize, size: usize) -> Result<Vec<u8>, ProcessError>;
}

impl MemorySource for ReadOnlyProcess {
    fn read(&self, address: usize, size: usize) -> Result<Vec<u8>, ProcessError> {
        ReadOnlyProcess::read(self, address, size)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GameSnapshot {
    pub memory_identity: MemoryIdentity,
    pub map_name: String,
    pub map_path: Option<String>,
    pub player: Option<Cell>,
    pub collision_mode: Option<CollisionMode>,
    pub portals: Vec<Portal>,
    pub npcs: Vec<Npc>,
}

pub struct GameReader {
    process: ReadOnlyProcess,
    profile: BlueCgProfile,
    layout: ResolvedLayout,
}

impl GameReader {
    pub fn open(process_id: u32) -> Result<Self, ProcessError> {
        let process = ReadOnlyProcess::open(process_id)?;
        let layout = process
            .read_pe_executable_image(BLUECG.image_base, 0x1000_0000)
            .map(|image| resolve_layout_from_image(&image, BLUECG.image_base, &BLUECG))
            .unwrap_or_else(|_| fallback_layout(&BLUECG));
        let mut profile = BLUECG;
        profile.map_name_address = layout.map_name.address;
        profile.player_east_address = layout.player_east.address;
        profile.player_south_address = layout.player_south.address;
        profile.map_floor_address = layout.map_floor.address;
        profile.map_sub_address = layout.map_sub.address;
        profile.map_id_address = layout.map_id.address;
        Ok(Self {
            process,
            profile,
            layout,
        })
    }

    pub fn read(&self, include_npcs: bool) -> GameSnapshot {
        read_snapshot(&self.process, &self.profile, include_npcs)
    }

    pub fn read_player_if_active(&self) -> Option<Cell> {
        read_active_player(&self.process, &self.profile)
    }

    pub fn resolved_layout(&self) -> ResolvedLayout {
        self.layout
    }
}

pub fn read_active_player(source: &impl MemorySource, profile: &BlueCgProfile) -> Option<Cell> {
    let map_id = read_i32(source, profile.map_id_address)?;
    if map_id <= 0 {
        return None;
    }
    let east = source.read(profile.player_east_address, 4).ok()?;
    let south = source.read(profile.player_south_address, 4).ok()?;
    let mut raw = [0_u8; 8];
    raw[..4].copy_from_slice(&east);
    raw[4..].copy_from_slice(&south);
    parse_player_cell(&raw)
}

pub fn read_snapshot(
    source: &impl MemorySource,
    profile: &BlueCgProfile,
    include_npcs: bool,
) -> GameSnapshot {
    let line_name = source
        .read(profile.line_name_address, profile.line_name_length)
        .map(|raw| decode_line_name(&raw))
        .unwrap_or_default();
    let character_name = source
        .read(
            profile.character_name_address,
            profile.character_name_length,
        )
        .map(|raw| decode_character_name(&raw))
        .unwrap_or_default();
    let map_name = source
        .read(profile.map_name_address, 32)
        .map(|raw| decode_map_name(&raw))
        .unwrap_or_default();
    let map_path = read_map_path(source, profile);
    let player = read_player_cell(source, profile);
    let collision_mode =
        read_i32(source, profile.collision_mode_address).map(CollisionMode::from_runtime_value);

    let map_units = profile
        .map_unit_record_size
        .checked_mul(profile.map_unit_max_records)
        .and_then(|size| source.read(profile.map_unit_table_address, size).ok());
    let portals = map_units.as_deref().map(parse_portals).unwrap_or_default();
    let npcs = if include_npcs {
        map_units
            .as_deref()
            .map(|raw| parse_npcs(raw, player))
            .unwrap_or_default()
    } else {
        Vec::new()
    };

    GameSnapshot {
        memory_identity: MemoryIdentity {
            line_name,
            character_name,
        },
        map_name,
        map_path,
        player,
        collision_mode,
        portals,
        npcs,
    }
}

fn read_map_path(source: &impl MemorySource, profile: &BlueCgProfile) -> Option<String> {
    let floor = read_i32(source, profile.map_floor_address)?;
    let sub = read_i32(source, profile.map_sub_address)?;
    let id = read_i32(source, profile.map_id_address)?;
    build_map_path(floor, sub, id)
}

fn read_player_cell(source: &impl MemorySource, profile: &BlueCgProfile) -> Option<Cell> {
    let east = source.read(profile.player_east_address, 4).ok()?;
    let south = source.read(profile.player_south_address, 4).ok()?;
    let mut raw = [0_u8; 8];
    raw[..4].copy_from_slice(&east);
    raw[4..].copy_from_slice(&south);
    parse_player_cell(&raw)
}

fn read_i32(source: &impl MemorySource, address: usize) -> Option<i32> {
    let raw = source.read(address, 4).ok()?;
    Some(i32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]]))
}
