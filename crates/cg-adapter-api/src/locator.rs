//! Neutral conversions from client values into the shared map model.

use crate::identity::ClientTextEncoding;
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
    decode_map_name_with(raw, ClientTextEncoding::Big5)
}

pub fn decode_map_name_with(raw: &[u8], encoding: ClientTextEncoding) -> String {
    let end = raw
        .iter()
        .position(|value| *value == 0)
        .unwrap_or(raw.len());
    let (text, _, _) = match encoding {
        ClientTextEncoding::Big5 => encoding_rs::BIG5.decode(&raw[..end]),
        ClientTextEncoding::Gbk => encoding_rs::GBK.decode(&raw[..end]),
    };
    text.trim().to_owned()
}
