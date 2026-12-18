//! Converts BlueCG memory values into map paths, names, and player coordinates.

use crate::identity::{decode_character_name, decode_line_name, MemoryIdentity};
use crate::profile::BlueCgProfile;
use crate::readonly_process::{ProcessError, ReadOnlyProcess};
use cg_core::Cell;

pub fn build_map_path(floor: i32, sub: i32, id: i32) -> Option<String> {
    if floor < 0 || sub < 0 || id <= 0 {
        return None;
    }
    Some(if floor == 0 {
        format!("map\\0\\{id}.dat")
    } else {
        format!("map\\{floor}\\{sub}\\{id}.dat")
    })
}

pub fn parse_player_cell(raw: &[u8]) -> Option<Cell> {
    if raw.len() < 8 {
        return None;
    }
    let east = f32::from_le_bytes(raw[0..4].try_into().ok()?);
    let south = f32::from_le_bytes(raw[4..8].try_into().ok()?);
    if !east.is_finite() || !south.is_finite() {
        return None;
    }
    let east = (east / 64.0) as i32;
    let south = (south / 64.0) as i32;
    (east >= 0 && south >= 0).then_some(Cell::new(east, south))
}

pub fn decode_map_name(raw: &[u8]) -> String {
    let end = raw
        .iter()
        .position(|value| *value == 0)
        .unwrap_or(raw.len());
    let (text, _, _) = encoding_rs::BIG5.decode(&raw[..end]);
    text.trim().to_owned()
}

pub fn read_map_path(
    process: &ReadOnlyProcess,
    profile: &BlueCgProfile,
) -> Result<Option<String>, ProcessError> {
    let floor = read_i32(process, profile.map_floor_address)?;
    let sub = read_i32(process, profile.map_sub_address)?;
    let id = read_i32(process, profile.map_id_address)?;
    Ok(build_map_path(floor, sub, id))
}

pub fn read_player_cell(
    process: &ReadOnlyProcess,
    profile: &BlueCgProfile,
) -> Result<Option<Cell>, ProcessError> {
    let mut raw = [0_u8; 8];
    raw[..4].copy_from_slice(&process.read(profile.player_east_address, 4)?);
    raw[4..].copy_from_slice(&process.read(profile.player_south_address, 4)?);
    Ok(parse_player_cell(&raw))
}

pub fn read_map_name(
    process: &ReadOnlyProcess,
    profile: &BlueCgProfile,
) -> Result<String, ProcessError> {
    let raw = process.read(profile.map_name_address, 32)?;
    Ok(decode_map_name(&raw))
}

pub fn read_memory_identity(process: &ReadOnlyProcess, profile: &BlueCgProfile) -> MemoryIdentity {
    let line_name = process
        .read(profile.line_name_address, profile.line_name_length)
        .map(|raw| decode_line_name(&raw))
        .unwrap_or_default();
    let character_name = process
        .read(
            profile.character_name_address,
            profile.character_name_length,
        )
        .map(|raw| decode_character_name(&raw))
        .unwrap_or_default();
    MemoryIdentity {
        line_name,
        character_name,
    }
}

fn read_i32(process: &ReadOnlyProcess, address: usize) -> Result<i32, ProcessError> {
    let raw = process.read(address, 4)?;
    Ok(i32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]]))
}
