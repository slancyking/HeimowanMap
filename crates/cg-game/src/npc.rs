//! Parsing for BlueCG's runtime `map_unit` entity table.

use crate::profile::bluecg_2026_12::BLUECG;
use crate::profile::MapUnitLayout;
use cg_core::Cell;
use std::collections::HashMap;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Npc {
    pub east: i32,
    pub south: i32,
    pub name: String,
    pub unit_id: i32,
    pub model_id: i32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Portal {
    pub east: i32,
    pub south: i32,
    pub unit_id: i32,
    pub model_id: i32,
}

pub fn parse_npcs(raw: &[u8], player: Option<Cell>) -> Vec<Npc> {
    parse_npcs_with_layout(raw, player, &BLUECG.map_unit)
}

pub fn parse_npcs_with_layout(
    raw: &[u8],
    player: Option<Cell>,
    layout: &MapUnitLayout,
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

        let cell = Cell::new(east, south);
        by_cell.entry(cell).or_insert_with(|| Npc {
            east,
            south,
            name,
            unit_id: read_i32(raw, base + layout.unit_id_offset),
            model_id: read_i32(raw, base + layout.model_id_offset),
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
