//! Read-only session for the 2024 mainland nostalgic client.

use crate::profile::{MainlandClassicProfile, MAINLAND_CLASSIC_3000};
use crate::units::{collect_npcs, table_pointers, MAINLAND_CLASSIC_3000_UNITS};
use cg_adapter_api::identity::{decode_character_name_with, MemoryIdentity};
use cg_adapter_api::locator::{build_map_path, decode_map_name_with, parse_player_cell};
use cg_adapter_api::{
    capabilities_for, AdapterInfo, ClientAdapter, GameSession, GameSnapshot, MemorySource,
    ProcessError, ReadOnlyProcess,
};
use cg_core::{Cell, ClientKind};

pub const MAINLAND_CLASSIC_3000_ADAPTER_INFO: AdapterInfo = AdapterInfo {
    client: ClientKind::MainlandClassic3000,
    profile_id: "mainland-classic-3000",
    capabilities: capabilities_for(ClientKind::MainlandClassic3000),
    resources: crate::resources::MAINLAND_CLASSIC_3000_RESOURCES,
};

#[derive(Clone, Copy, Debug, Default)]
pub struct MainlandClassicAdapter;

pub const MAINLAND_CLASSIC_3000_ADAPTER: MainlandClassicAdapter = MainlandClassicAdapter;

impl ClientAdapter for MainlandClassicAdapter {
    fn info(&self) -> AdapterInfo {
        MAINLAND_CLASSIC_3000_ADAPTER_INFO
    }

    fn matches_process_name(&self, process_name: &str) -> bool {
        process_name.eq_ignore_ascii_case("cg_se_3000.exe")
    }

    fn open(&self, process_id: u32) -> Result<Box<dyn GameSession>, ProcessError> {
        let process = ReadOnlyProcess::open(process_id)?;
        Ok(Box::new(MainlandClassicSession {
            process,
            profile: MAINLAND_CLASSIC_3000,
        }))
    }
}

pub struct MainlandClassicSession {
    process: ReadOnlyProcess,
    profile: MainlandClassicProfile,
}

impl GameSession for MainlandClassicSession {
    fn info(&self) -> AdapterInfo {
        MAINLAND_CLASSIC_3000_ADAPTER_INFO
    }

    fn read(&self, include_npcs: bool) -> GameSnapshot {
        read_mainland_classic_snapshot(&self.process, &self.profile, include_npcs)
    }

    fn read_player_if_active(&self) -> Option<Cell> {
        read_mainland_classic_active_player(&self.process, &self.profile)
    }

    fn layout_debug(&self) -> String {
        format!("MainlandClassic3000({:?})", self.profile)
    }
}

pub fn read_mainland_classic_active_player(
    source: &impl MemorySource,
    profile: &MainlandClassicProfile,
) -> Option<Cell> {
    let map_id = read_i32(source, profile.map_id_address)?;
    if map_id <= 0 {
        return None;
    }
    read_f32_pair_player(source, profile)
}

pub fn read_mainland_classic_snapshot(
    source: &impl MemorySource,
    profile: &MainlandClassicProfile,
    include_npcs: bool,
) -> GameSnapshot {
    let character_name = source
        .read(
            profile.character_name_address,
            profile.character_name_length,
        )
        .map(|raw| decode_character_name_with(&raw, profile.text_encoding))
        .unwrap_or_default();
    let map_name = source
        .read(profile.map_name_address, profile.map_name_length)
        .map(|raw| decode_map_name_with(&raw, profile.text_encoding))
        .unwrap_or_default();
    let map_id = read_i32(source, profile.map_id_address);
    let map_path = read_map_path(source, profile);
    let player = map_id
        .filter(|id| *id > 0)
        .and_then(|_| read_f32_pair_player(source, profile));
    let npcs = if include_npcs {
        read_runtime_npcs(source, player)
    } else {
        Vec::new()
    };
    GameSnapshot {
        memory_identity: MemoryIdentity {
            line_name: String::new(),
            character_name,
        },
        map_name,
        map_path,
        player,
        collision_mode: Some(profile.collision_mode),
        portals: Vec::new(),
        npc_list_valid: include_npcs && !npcs.is_empty(),
        npcs,
        ground_items: Vec::new(),
    }
}

fn read_runtime_npcs(source: &impl MemorySource, player: Option<Cell>) -> Vec<cg_adapter_api::Npc> {
    let layout = &MAINLAND_CLASSIC_3000_UNITS;
    let table_size = layout.table_slots * layout.table_entry_size;
    let Ok(table) = source.read(layout.table_address, table_size) else {
        return Vec::new();
    };
    let objects: Vec<Vec<u8>> = table_pointers(&table, layout)
        .into_iter()
        .filter_map(|pointer| source.read(pointer, layout.object_size).ok())
        .collect();
    collect_npcs(objects.iter().map(Vec::as_slice), layout, player)
}

fn read_f32_pair_player(
    source: &impl MemorySource,
    profile: &MainlandClassicProfile,
) -> Option<Cell> {
    let mut raw = [0_u8; 8];
    raw[..4].copy_from_slice(&source.read(profile.player_east_fixed_address, 4).ok()?);
    raw[4..].copy_from_slice(&source.read(profile.player_south_fixed_address, 4).ok()?);
    parse_player_cell(&raw)
}

fn read_map_path(source: &impl MemorySource, profile: &MainlandClassicProfile) -> Option<String> {
    let floor = read_i32(source, profile.map_floor_address)?;
    let sub = read_i32(source, profile.map_sub_address)?;
    let id = read_i32(source, profile.map_id_address)?;
    build_map_path(floor, sub, id)
}

fn read_i32(source: &impl MemorySource, address: usize) -> Option<i32> {
    let raw = source.read(address, 4).ok()?;
    Some(i32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]]))
}
