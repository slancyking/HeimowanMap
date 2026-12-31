//! BlueCG read-only session and snapshot decoding.

use crate::memory_layout::{fallback_layout, resolve_layout_from_image, ResolvedLayout};
use crate::npc::{parse_items, parse_portals, parse_units};
use crate::profile_bluecg::{BlueCgProfile, BLUECG};
use cg_adapter_api::identity::{decode_character_name, decode_line_name, MemoryIdentity};
use cg_adapter_api::locator::{build_map_path, decode_map_name, parse_player_cell};
use cg_adapter_api::{
    capabilities_for, AdapterInfo, ClientAdapter, ClientCapabilities, GameSession, GameSnapshot,
    MemorySource, ProcessError, ReadOnlyProcess,
};
use cg_core::{Cell, ClientKind, CollisionMode};

pub const BLUECG_ADAPTER_INFO: AdapterInfo = AdapterInfo {
    client: ClientKind::BlueCg,
    profile_id: "bluecg-2026-12",
    capabilities: capabilities_for(ClientKind::BlueCg),
    resources: crate::resources::BLUECG_RESOURCES,
};

#[derive(Clone, Copy, Debug, Default)]
pub struct BlueCgAdapter;

pub const BLUECG_ADAPTER: BlueCgAdapter = BlueCgAdapter;

impl ClientAdapter for BlueCgAdapter {
    fn info(&self) -> AdapterInfo {
        BLUECG_ADAPTER_INFO
    }

    fn matches_process_name(&self, process_name: &str) -> bool {
        ["bluecg.exe", "bluehd.exe", "cg.exe"]
            .iter()
            .any(|expected| process_name.eq_ignore_ascii_case(expected))
    }

    fn open(&self, process_id: u32) -> Result<Box<dyn GameSession>, ProcessError> {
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
        Ok(Box::new(BlueCgSession {
            process,
            profile,
            layout,
        }))
    }
}

pub struct BlueCgSession {
    process: ReadOnlyProcess,
    profile: BlueCgProfile,
    layout: ResolvedLayout,
}

impl BlueCgSession {
    pub fn capabilities(&self) -> ClientCapabilities {
        BLUECG_ADAPTER_INFO.capabilities
    }
}

impl GameSession for BlueCgSession {
    fn info(&self) -> AdapterInfo {
        BLUECG_ADAPTER_INFO
    }

    fn read(&self, include_npcs: bool) -> GameSnapshot {
        read_snapshot(&self.process, &self.profile, include_npcs)
    }

    fn read_with_items(&self, include_npcs: bool, include_items: bool) -> GameSnapshot {
        read_snapshot_with_items(&self.process, &self.profile, include_npcs, include_items)
    }

    fn read_player_if_active(&self) -> Option<Cell> {
        read_active_player(&self.process, &self.profile)
    }

    fn read_player_on_map(&self, expected: &str) -> Option<Cell> {
        read_player_on_map(&self.process, &self.profile, expected)
    }

    fn layout_debug(&self) -> String {
        format!("BlueCg({:?})", self.layout)
    }
}

pub fn read_active_player(source: &impl MemorySource, profile: &BlueCgProfile) -> Option<Cell> {
    let map_id = read_i32(source, profile.map_id_address)?;
    if map_id <= 0 {
        return None;
    }
    read_player_cell(source, profile)
}

pub fn read_player_on_map(
    source: &impl MemorySource,
    profile: &BlueCgProfile,
    expected: &str,
) -> Option<Cell> {
    let player = read_player_cell(source, profile)?;
    read_map_path(source, profile)?
        .eq_ignore_ascii_case(expected)
        .then_some(player)
}

pub fn read_snapshot(
    source: &impl MemorySource,
    profile: &BlueCgProfile,
    include_npcs: bool,
) -> GameSnapshot {
    read_snapshot_with_items(source, profile, include_npcs, false)
}

pub fn read_snapshot_with_items(
    source: &impl MemorySource,
    profile: &BlueCgProfile,
    include_npcs: bool,
    include_items: bool,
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
            .map(|raw| parse_units(raw, player, &profile.map_unit, Some(source)))
            .unwrap_or_default()
    } else {
        Vec::new()
    };

    let ground_items = if include_items {
        map_units
            .as_deref()
            .map(|raw| parse_items(raw, &profile.map_unit))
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
        npc_list_valid: include_npcs && map_units.is_some(),
        npcs,
        ground_items,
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
