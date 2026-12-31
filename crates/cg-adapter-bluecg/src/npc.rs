//! Parsing for BlueCG's runtime `map_unit` entity table.

use crate::profile_bluecg::{actor, MapUnitLayout, BLUECG};
use cg_adapter_api::{GroundItem, MemorySource};
pub use cg_adapter_api::{Npc, Portal};
use cg_core::Cell;
use std::collections::HashMap;

pub fn parse_npcs(raw: &[u8], player: Option<Cell>) -> Vec<Npc> {
    parse_npcs_with_layout(raw, player, &BLUECG.map_unit)
}

pub fn parse_npcs_with_layout(
    raw: &[u8],
    player: Option<Cell>,
    layout: &MapUnitLayout,
) -> Vec<Npc> {
    parse_units(raw, player, layout, None)
}

pub(crate) fn parse_units(
    raw: &[u8],
    player: Option<Cell>,
    layout: &MapUnitLayout,
    source: Option<&dyn MemorySource>,
) -> Vec<Npc> {
    let mut by_cell = HashMap::<Cell, Npc>::new();
    let count = layout.max_records.min(raw.len() / layout.record_size);
    for index in 0..count {
        let base = index * layout.record_size;
        if read_i16(raw, base + layout.valid_offset) <= 0 {
            continue;
        }
        let unit_type = read_i16(raw, base + layout.type_offset);
        let flags = read_i16(raw, base + layout.flags_offset);
        if unit_type == layout.player_type || flags & layout.npc_flag == 0 {
            continue;
        }
        let east = read_i32(raw, base + layout.east_key_a_offset)
            ^ read_i32(raw, base + layout.east_key_b_offset);
        let south = read_i32(raw, base + layout.south_key_a_offset)
            ^ read_i32(raw, base + layout.south_key_b_offset);
        if east < 0 || south < 0 {
            continue;
        }

        let name_start = base + layout.name_offset;
        let name_end = name_start + layout.name_length;
        if name_end > raw.len() {
            continue;
        }
        let raw_name = &raw[name_start..name_end];
        let terminator = raw_name
            .iter()
            .position(|value| *value == 0)
            .unwrap_or(raw_name.len());
        let (decoded, _, _) = encoding_rs::BIG5.decode(&raw_name[..terminator]);
        let name = decoded.trim().to_owned();
        if name.is_empty() {
            continue;
        }

        // The table may retain the entry tile throughout a walk. Resolve each
        // visible actor before deduplication, distance sorting and navigation.
        let model_id = read_i32(raw, base + layout.model_id_offset);
        let cell = source
            .and_then(|source| {
                let pointer = read_i32(raw, base + actor::UNIT_POINTER) as u32 as usize;
                actor_cell(
                    source,
                    pointer,
                    &raw_name[..terminator],
                    model_id,
                    layout.npc_flag,
                )
            })
            .unwrap_or(Cell::new(east, south));
        by_cell.entry(cell).or_insert_with(|| Npc {
            east: cell.east,
            south: cell.south,
            name,
            unit_id: read_i32(raw, base + layout.unit_id_offset),
            model_id,
        });
    }

    let mut npcs: Vec<_> = by_cell.into_values().collect();
    if let Some(player) = player {
        npcs.sort_by(|left, right| {
            distance_squared(left, player)
                .cmp(&distance_squared(right, player))
                .then_with(|| left.south.cmp(&right.south))
                .then_with(|| left.east.cmp(&right.east))
                .then_with(|| left.name.cmp(&right.name))
        });
    } else {
        npcs.sort_by(|left, right| {
            left.south
                .cmp(&right.south)
                .then_with(|| left.east.cmp(&right.east))
                .then_with(|| left.name.cmp(&right.name))
        });
    }
    npcs
}

/// Ground items, including chests, have their own NUL-terminated Big5 label.
pub(crate) fn parse_items(raw: &[u8], layout: &MapUnitLayout) -> Vec<GroundItem> {
    let mut items = Vec::new();
    for unit in raw
        .chunks_exact(layout.record_size)
        .take(layout.max_records)
    {
        if read_i16(unit, layout.valid_offset) <= 0
            || read_i16(unit, layout.type_offset) != layout.item_type
            || read_i16(unit, layout.flags_offset) != layout.item_flag
        {
            continue;
        }
        let Some(field) = unit.get(layout.item_name_offset..layout.flags_offset) else {
            continue;
        };
        let Some(end) = field.iter().position(|&byte| byte == 0) else {
            continue;
        };
        let Some(decoded) =
            encoding_rs::BIG5.decode_without_bom_handling_and_without_replacement(&field[..end])
        else {
            continue;
        };
        let name = decoded.trim();
        if name.is_empty() || name.chars().any(char::is_control) {
            continue;
        }
        let east =
            read_i32(unit, layout.east_key_a_offset) ^ read_i32(unit, layout.east_key_b_offset);
        let south =
            read_i32(unit, layout.south_key_a_offset) ^ read_i32(unit, layout.south_key_b_offset);
        if !(0..=10_000).contains(&east) || !(0..=10_000).contains(&south) {
            continue;
        }
        items.push(GroundItem {
            name: name.to_owned(),
            cell: Cell::new(east, south),
        });
    }
    // Distinct drops can share one tile.
    items.sort_by(|a, b| {
        (a.cell.south, a.cell.east, &a.name).cmp(&(b.cell.south, b.cell.east, &b.name))
    });
    items.dedup();
    items
}

fn actor_cell(
    source: &dyn MemorySource,
    pointer: usize,
    name: &[u8],
    model_id: i32,
    npc_flag: i16,
) -> Option<Cell> {
    if pointer < 0x10000 || pointer & 3 != 0 || model_id <= 0 {
        return None;
    }
    let data = source.read(pointer, actor::READ_SIZE).ok()?;
    // A map change can free or reuse an actor between the two reads.
    if data.len() != actor::READ_SIZE
        || read_i16(&data, actor::FLAGS) & npc_flag == 0
        || read_i32(&data, actor::MODEL) != model_id
        || read_i32(&data, actor::BASE_MODEL) != model_id
        || data.get(actor::NAME..actor::NAME + name.len())? != name
        || *data.get(actor::NAME + name.len())? != 0
    {
        return None;
    }
    let tile = |offset| read_i32(&data, offset) ^ read_i32(&data, offset + 4);
    let east = tile(actor::EAST);
    let south = tile(actor::SOUTH);
    ((0..=10_000).contains(&east) && (0..=10_000).contains(&south))
        .then_some(Cell::new(east, south))
}

pub fn parse_portals(raw: &[u8]) -> Vec<Portal> {
    parse_portals_with_layout(raw, &BLUECG.map_unit)
}

pub fn parse_portals_with_layout(raw: &[u8], layout: &MapUnitLayout) -> Vec<Portal> {
    let mut by_cell = HashMap::<Cell, Portal>::new();
    let count = layout.max_records.min(raw.len() / layout.record_size);
    for index in 0..count {
        let base = index * layout.record_size;
        if read_i16(raw, base + layout.valid_offset) <= 0 {
            continue;
        }
        let unit_type = read_i16(raw, base + layout.type_offset);
        let flags = read_i16(raw, base + layout.flags_offset);
        // Interactive map portals are unnamed type-1 map units. Named type-1
        // units are ordinary NPCs and are handled by parse_npcs.
        if unit_type != 1 || flags & layout.npc_flag == 0 {
            continue;
        }
        let name_start = base + layout.name_offset;
        let name_end = name_start + layout.name_length;
        if name_end > raw.len() {
            continue;
        }
        let raw_name = &raw[name_start..name_end];
        let terminator = raw_name
            .iter()
            .position(|value| *value == 0)
            .unwrap_or(raw_name.len());
        let (decoded, _, _) = encoding_rs::BIG5.decode(&raw_name[..terminator]);
        // Real portals use an entirely empty name field. Arena/map placeholder
        // objects use a single ASCII space, so do not trim before checking.
        if !decoded.is_empty() {
            continue;
        }
        let east = read_i32(raw, base + layout.east_key_a_offset)
            ^ read_i32(raw, base + layout.east_key_b_offset);
        let south = read_i32(raw, base + layout.south_key_a_offset)
            ^ read_i32(raw, base + layout.south_key_b_offset);
        if east < 0 || south < 0 {
            continue;
        }
        let cell = Cell::new(east, south);
        by_cell.entry(cell).or_insert_with(|| Portal {
            east,
            south,
            unit_id: read_i32(raw, base + layout.unit_id_offset),
            model_id: read_i32(raw, base + layout.model_id_offset),
        });
    }
    let mut portals: Vec<_> = by_cell.into_values().collect();
    portals.sort_by_key(|portal| (portal.south, portal.east));
    portals
}

fn distance_squared(npc: &Npc, player: Cell) -> i64 {
    let east = i64::from(npc.east) - i64::from(player.east);
    let south = i64::from(npc.south) - i64::from(player.south);
    east * east + south * south
}

fn read_i16(raw: &[u8], offset: usize) -> i16 {
    i16::from_le_bytes([raw[offset], raw[offset + 1]])
}

fn read_i32(raw: &[u8], offset: usize) -> i32 {
    i32::from_le_bytes([
        raw[offset],
        raw[offset + 1],
        raw[offset + 2],
        raw[offset + 3],
    ])
}
