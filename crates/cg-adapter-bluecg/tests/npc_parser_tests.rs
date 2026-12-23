use cg_adapter_api::{Npc, Portal};
use cg_adapter_bluecg::npc::{parse_npcs, parse_portals};
use cg_adapter_bluecg::profile_bluecg::BLUECG;
use cg_core::Cell;

const EAST_KEY: i32 = 0x1234_5678;
const SOUTH_KEY: i32 = 0x2345_6789;

fn put_i16(bytes: &mut [u8], offset: usize, value: i16) {
    bytes[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
}

fn put_i32(bytes: &mut [u8], offset: usize, value: i32) {
    bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

#[allow(clippy::too_many_arguments)]
fn set_unit(
    bytes: &mut [u8],
    index: usize,
    valid: i16,
    unit_type: i16,
    east: i32,
    south: i32,
    flags: i16,
    name: &str,
) {
    let base = index * BLUECG.map_unit_record_size;
    put_i16(bytes, base, valid);
    put_i16(bytes, base + 2, unit_type);
    put_i32(bytes, base + 4, index as i32 + 1);
    put_i32(bytes, base + 8, index as i32 + 100);
    put_i32(bytes, base + 16, east ^ EAST_KEY);
    put_i32(bytes, base + 20, EAST_KEY);
    put_i32(bytes, base + 32, south ^ SOUTH_KEY);
    put_i32(bytes, base + 36, SOUTH_KEY);
    let encoded = encoding_rs::BIG5.encode(name).0;
    let length = encoded.len().min(16);
    bytes[base + 84..base + 84 + length].copy_from_slice(&encoded[..length]);
    put_i16(bytes, base + 276, flags);
}

fn empty_table() -> Vec<u8> {
    vec![0; BLUECG.map_unit_record_size * BLUECG.map_unit_max_records]
}

#[test]
fn parses_npc_names_and_xor_encoded_coordinates() {
    let mut raw = empty_table();
    set_unit(&mut raw, 0, 2, 1, 242, 104, 0x1000, "遺失物使者");

    let npcs = parse_npcs(&raw, Some(Cell::new(240, 100)));

    assert_eq!(
        npcs,
        vec![Npc {
            east: 242,
            south: 104,
            name: "遺失物使者".into(),
            unit_id: 1,
            model_id: 100,
        }]
    );
}

#[test]
fn excludes_invalid_players_and_non_npc_records() {
    let mut raw = empty_table();
    set_unit(&mut raw, 0, 0, 1, 1, 1, 0x1000, "無效");
    set_unit(&mut raw, 1, 2, 8, 1, 1, 0x0100, "玩家");
    set_unit(&mut raw, 2, 2, 2, 1, 1, 0x0400, "物品");
    set_unit(&mut raw, 3, 2, 17, 1, 1, 0x1000, "留言板");

    let npcs = parse_npcs(&raw, None);

    assert_eq!(
        npcs.iter().map(|npc| npc.name.as_str()).collect::<Vec<_>>(),
        ["留言板"]
    );
}

#[test]
fn deduplicates_the_same_cell_and_orders_npcs_by_distance_to_the_player() {
    let mut raw = empty_table();
    set_unit(&mut raw, 0, 2, 1, 10, 10, 0x1000, "遠");
    set_unit(&mut raw, 1, 2, 1, 2, 1, 0x1000, "近");
    set_unit(&mut raw, 2, 2, 1, 2, 1, 0x1000, "重複");

    let npcs = parse_npcs(&raw, Some(Cell::new(1, 1)));

    assert_eq!(
        npcs.iter().map(|npc| npc.name.as_str()).collect::<Vec<_>>(),
        ["近", "遠"]
    );
}

#[test]
fn portals_require_an_entirely_empty_name_not_a_space_placeholder() {
    let mut raw = empty_table();
    set_unit(&mut raw, 0, 2, 1, 116, 64, 0x1000, "");
    set_unit(&mut raw, 1, 2, 1, 23, 35, 0x1000, " ");
    set_unit(&mut raw, 2, 2, 2, 24, 35, 0x1000, "");

    let portals = parse_portals(&raw);

    assert_eq!(
        portals,
        vec![Portal {
            east: 116,
            south: 64,
            unit_id: 1,
            model_id: 100,
        }]
    );
}
