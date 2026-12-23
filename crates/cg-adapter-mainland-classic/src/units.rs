//! Runtime `map_unit` objects used by the 2024 mainland client.
//!
//! The client keeps a fixed 256-slot render/update table in its expanded
//! module image. Active slots contain pointers to separately allocated unit
//! objects. This differs from BlueCG's contiguous inline record array.

use cg_adapter_api::Npc;
use cg_core::Cell;
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UnitObjectLayout {
    pub table_address: usize,
    pub table_slots: usize,
    pub table_entry_size: usize,
    pub table_pointer_offset: usize,
    pub object_size: usize,
    /// Entity class bitfield. Live objects have been verified for players
    /// (`0x0134`, with status bits such as `0x0008_0134`), pets (`0x0234`),
    /// ground items (`0x0434`), and server NPCs (`0x1034`).
    pub flags_offset: usize,
    pub npc_flag: u32,
    pub name_offset: usize,
    pub name_capacity: usize,
    pub east_key_a_offset: usize,
    pub east_key_b_offset: usize,
    pub south_key_a_offset: usize,
    pub south_key_b_offset: usize,
    pub model_id_offset: usize,
}

pub const MAINLAND_CLASSIC_3000_UNITS: UnitObjectLayout = UnitObjectLayout {
    // Image base 0x00400000 + expanded-image RVA 0x00CCF2C0.
    table_address: 0x010C_F2C0,
    table_slots: 256,
    table_entry_size: 0x40,
    table_pointer_offset: 0x1C,
    object_size: 0x368,
    flags_offset: 0x24,
    npc_flag: 0x1000,
    name_offset: 0xC4,
    name_capacity: 0x100,
    east_key_a_offset: 0x208,
    east_key_b_offset: 0x20C,
    south_key_a_offset: 0x218,
    south_key_b_offset: 0x21C,
    model_id_offset: 0x2AC,
};

pub fn table_pointers(raw: &[u8], layout: &UnitObjectLayout) -> Vec<usize> {
    let Some(table_bytes) = layout.table_slots.checked_mul(layout.table_entry_size) else {
        return Vec::new();
    };
    if raw.len() < table_bytes {
        return Vec::new();
    }
    let mut seen = HashSet::new();
    let mut pointers = Vec::new();
    for slot in 0..layout.table_slots {
        let offset = slot * layout.table_entry_size + layout.table_pointer_offset;
        let pointer = read_u32(raw, offset).unwrap_or(0) as usize;
        if pointer >= 0x1_0000 && seen.insert(pointer) {
            pointers.push(pointer);
        }
    }
    pointers
}

pub fn parse_npc_object(raw: &[u8], layout: &UnitObjectLayout) -> Option<Npc> {
    if raw.len() < layout.object_size {
        return None;
    }
    // The table also holds the player, pets and dropped items. Their idle
    // animation counters frequently equal 1 as well, so only the NPC class
    // bit is authoritative here.
    if read_u32(raw, layout.flags_offset)? & layout.npc_flag == 0 {
        return None;
    }
    let east = read_i32(raw, layout.east_key_a_offset)? ^ read_i32(raw, layout.east_key_b_offset)?;
    let south =
        read_i32(raw, layout.south_key_a_offset)? ^ read_i32(raw, layout.south_key_b_offset)?;
    if !(0..=10_000).contains(&east) || !(0..=10_000).contains(&south) {
        return None;
    }
    let name_end = layout.name_offset.checked_add(layout.name_capacity)?;
    if name_end > raw.len() {
        return None;
    }
    let raw_name = &raw[layout.name_offset..name_end];
    let terminator = raw_name
        .iter()
        .position(|value| *value == 0)
        .unwrap_or(raw_name.len());
    let (decoded, _, _) = encoding_rs::GBK.decode(&raw_name[..terminator]);
    let name = decoded.trim();
    if name.is_empty()
        || name
            .chars()
            .any(|value| value == '\u{FFFD}' || value.is_control())
    {
        return None;
    }
    let model_id = read_i32(raw, layout.model_id_offset)?;
    if model_id <= 0 {
        return None;
    }
    Some(Npc {
        east,
        south,
        name: name.to_owned(),
        // This build stores the model/image ID in the unit object. The legacy
        // numeric unit ID is not present at the corresponding BlueCG offset;
        // map selection uses coordinates, so keep it explicitly unknown.
        unit_id: 0,
        model_id,
    })
}

pub fn collect_npcs<'a>(
    objects: impl IntoIterator<Item = &'a [u8]>,
    layout: &UnitObjectLayout,
    player: Option<Cell>,
) -> Vec<Npc> {
    let mut by_cell = HashMap::<Cell, Npc>::new();
    for raw in objects {
        let Some(npc) = parse_npc_object(raw, layout) else {
            continue;
        };
        by_cell.entry(Cell::new(npc.east, npc.south)).or_insert(npc);
    }
    let mut npcs: Vec<_> = by_cell.into_values().collect();
    npcs.sort_by(|left, right| {
        let left_distance = player.map(|player| distance_squared(left, player));
        let right_distance = player.map(|player| distance_squared(right, player));
        left_distance
            .cmp(&right_distance)
            .then_with(|| left.south.cmp(&right.south))
            .then_with(|| left.east.cmp(&right.east))
            .then_with(|| left.name.cmp(&right.name))
    });
    npcs
}

fn distance_squared(npc: &Npc, player: Cell) -> i64 {
    let east = i64::from(npc.east) - i64::from(player.east);
    let south = i64::from(npc.south) - i64::from(player.south);
    east * east + south * south
}

fn read_u32(raw: &[u8], offset: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        raw.get(offset..offset + 4)?.try_into().ok()?,
    ))
}

fn read_i32(raw: &[u8], offset: usize) -> Option<i32> {
    Some(i32::from_le_bytes(
        raw.get(offset..offset + 4)?.try_into().ok()?,
    ))
}
