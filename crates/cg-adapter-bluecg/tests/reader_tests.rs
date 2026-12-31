use cg_adapter_api::{MemorySource, ProcessError};
use cg_adapter_bluecg::profile_bluecg::BLUECG;
use cg_adapter_bluecg::reader::{read_active_player, read_player_on_map, read_snapshot};
use cg_core::{Cell, CollisionMode};
use std::collections::HashMap;

struct FakeMemory(HashMap<usize, Vec<u8>>);

impl MemorySource for FakeMemory {
    fn read(&self, address: usize, size: usize) -> Result<Vec<u8>, ProcessError> {
        self.0
            .get(&address)
            .filter(|bytes| bytes.len() == size)
            .cloned()
            .ok_or(ProcessError::Read)
    }
}

fn put(bytes: &mut HashMap<usize, Vec<u8>>, address: usize, value: Vec<u8>) {
    bytes.insert(address, value);
}

fn padded(mut value: Vec<u8>, length: usize) -> Vec<u8> {
    value.resize(length, 0);
    value
}

#[test]
fn reads_identity_map_path_coordinates_and_npcs_from_memory() {
    let mut memory = FakeMemory(HashMap::new());
    put(
        &mut memory.0,
        BLUECG.line_name_address,
        padded(
            encoding_rs::BIG5.encode("露比】，其他").0.into_owned(),
            BLUECG.line_name_length,
        ),
    );
    put(
        &mut memory.0,
        BLUECG.character_name_address,
        padded(
            encoding_rs::BIG5.encode("小黑-A\0残值").0.into_owned(),
            BLUECG.character_name_length,
        ),
    );
    put(
        &mut memory.0,
        BLUECG.map_name_address,
        padded(encoding_rs::BIG5.encode("法蘭城\0").0.into_owned(), 32),
    );
    put(
        &mut memory.0,
        BLUECG.map_floor_address,
        1_i32.to_le_bytes().to_vec(),
    );
    put(
        &mut memory.0,
        BLUECG.map_sub_address,
        3_i32.to_le_bytes().to_vec(),
    );
    put(
        &mut memory.0,
        BLUECG.map_id_address,
        2855_i32.to_le_bytes().to_vec(),
    );
    put(
        &mut memory.0,
        BLUECG.collision_mode_address,
        1_i32.to_le_bytes().to_vec(),
    );
    put(
        &mut memory.0,
        BLUECG.player_east_address,
        (10.5_f32 * 64.0).to_le_bytes().to_vec(),
    );
    put(
        &mut memory.0,
        BLUECG.player_south_address,
        (20.25_f32 * 64.0).to_le_bytes().to_vec(),
    );

    let mut table = vec![0_u8; BLUECG.map_unit_record_size * BLUECG.map_unit_max_records];
    table[0..2].copy_from_slice(&2_i16.to_le_bytes());
    table[2..4].copy_from_slice(&1_i16.to_le_bytes());
    table[16..20].copy_from_slice(&(7_i32 ^ 0x1111_2222).to_le_bytes());
    table[20..24].copy_from_slice(&0x1111_2222_i32.to_le_bytes());
    table[32..36].copy_from_slice(&(9_i32 ^ 0x3333_4444).to_le_bytes());
    table[36..40].copy_from_slice(&0x3333_4444_i32.to_le_bytes());
    let name = encoding_rs::BIG5.encode("士兵").0;
    table[84..84 + name.len()].copy_from_slice(&name);
    table[276..278].copy_from_slice(&0x1000_i16.to_le_bytes());
    let portal = BLUECG.map_unit_record_size;
    table[portal..portal + 2].copy_from_slice(&2_i16.to_le_bytes());
    table[portal + 2..portal + 4].copy_from_slice(&1_i16.to_le_bytes());
    table[portal + 4..portal + 8].copy_from_slice(&24286_i32.to_le_bytes());
    table[portal + 16..portal + 20].copy_from_slice(&(116_i32 ^ 0x5555_1111).to_le_bytes());
    table[portal + 20..portal + 24].copy_from_slice(&0x5555_1111_i32.to_le_bytes());
    table[portal + 32..portal + 36].copy_from_slice(&(64_i32 ^ 0x6666_2222).to_le_bytes());
    table[portal + 36..portal + 40].copy_from_slice(&0x6666_2222_i32.to_le_bytes());
    table[portal + 276..portal + 278].copy_from_slice(&0x1000_i16.to_le_bytes());
    let placeholder = portal * 2;
    table[placeholder..placeholder + 2].copy_from_slice(&2_i16.to_le_bytes());
    table[placeholder + 2..placeholder + 4].copy_from_slice(&1_i16.to_le_bytes());
    table[placeholder + 16..placeholder + 20]
        .copy_from_slice(&(23_i32 ^ 0x7777_3333).to_le_bytes());
    table[placeholder + 20..placeholder + 24].copy_from_slice(&0x7777_3333_i32.to_le_bytes());
    table[placeholder + 32..placeholder + 36]
        .copy_from_slice(&(35_i32 ^ 0x1234_5678).to_le_bytes());
    table[placeholder + 36..placeholder + 40].copy_from_slice(&0x1234_5678_i32.to_le_bytes());
    table[placeholder + 84] = b' ';
    table[placeholder + 276..placeholder + 278].copy_from_slice(&0x1000_i16.to_le_bytes());
    put(&mut memory.0, BLUECG.map_unit_table_address, table);

    let snapshot = read_snapshot(&memory, &BLUECG, true);
    assert_eq!(
        read_player_on_map(&memory, &BLUECG, r"map\1\3\2855.dat"),
        snapshot.player
    );
    assert_eq!(
        read_player_on_map(&memory, &BLUECG, r"map\1\4\2855.dat"),
        None
    );

    assert_eq!(snapshot.memory_identity.line_name, "露比");
    assert_eq!(snapshot.memory_identity.character_name, "小黑-A");
    assert_eq!(snapshot.map_name, "法蘭城");
    assert_eq!(snapshot.map_path.as_deref(), Some("map\\1\\3\\2855.dat"));
    assert_eq!(snapshot.player, Some(Cell::new(10, 20)));
    assert_eq!(snapshot.collision_mode, Some(CollisionMode::Flags));
    assert_eq!(snapshot.portals.len(), 1);
    assert_eq!(
        (snapshot.portals[0].east, snapshot.portals[0].south),
        (116, 64)
    );
    assert!(snapshot.npc_list_valid);
    assert_eq!(snapshot.npcs.len(), 1);
    assert_eq!(snapshot.npcs[0].name, "士兵");
    assert_eq!((snapshot.npcs[0].east, snapshot.npcs[0].south), (7, 9));
}

#[test]
fn empty_npc_list_is_valid_only_when_the_unit_table_was_read() {
    let mut memory = FakeMemory(HashMap::new());
    assert!(!read_snapshot(&memory, &BLUECG, true).npc_list_valid);
    put(
        &mut memory.0,
        BLUECG.map_unit_table_address,
        vec![0; BLUECG.map_unit_record_size * BLUECG.map_unit_max_records],
    );
    assert!(!read_snapshot(&memory, &BLUECG, false).npc_list_valid);
    let empty = read_snapshot(&memory, &BLUECG, true);
    assert!(empty.npc_list_valid);
    assert!(empty.npcs.is_empty());
}

#[test]
fn skips_npc_table_read_when_npcs_are_disabled() {
    let snapshot = read_snapshot(&FakeMemory(HashMap::new()), &BLUECG, false);
    assert!(snapshot.npcs.is_empty());
}

#[test]
fn reads_portal_entities_even_when_npcs_are_disabled() {
    let mut memory = FakeMemory(HashMap::new());
    let mut table = vec![0_u8; BLUECG.map_unit_record_size * BLUECG.map_unit_max_records];
    table[0..2].copy_from_slice(&2_i16.to_le_bytes());
    table[2..4].copy_from_slice(&1_i16.to_le_bytes());
    table[16..20].copy_from_slice(&(116_i32 ^ 0x1111_2222).to_le_bytes());
    table[20..24].copy_from_slice(&0x1111_2222_i32.to_le_bytes());
    table[32..36].copy_from_slice(&(64_i32 ^ 0x3333_4444).to_le_bytes());
    table[36..40].copy_from_slice(&0x3333_4444_i32.to_le_bytes());
    table[276..278].copy_from_slice(&0x1000_i16.to_le_bytes());
    put(&mut memory.0, BLUECG.map_unit_table_address, table);

    let snapshot = read_snapshot(&memory, &BLUECG, false);

    assert!(snapshot.npcs.is_empty());
    assert_eq!(snapshot.portals.len(), 1);
    assert_eq!(
        (snapshot.portals[0].east, snapshot.portals[0].south),
        (116, 64)
    );
}

#[test]
fn fast_player_probe_ignores_the_battle_map_id_zero_state() {
    let mut memory = FakeMemory(HashMap::new());
    put(
        &mut memory.0,
        BLUECG.player_east_address,
        (10.5_f32 * 64.0).to_le_bytes().to_vec(),
    );
    put(
        &mut memory.0,
        BLUECG.player_south_address,
        (20.25_f32 * 64.0).to_le_bytes().to_vec(),
    );
    put(
        &mut memory.0,
        BLUECG.map_id_address,
        0_i32.to_le_bytes().to_vec(),
    );
    assert_eq!(None, read_active_player(&memory, &BLUECG));

    put(
        &mut memory.0,
        BLUECG.map_id_address,
        2855_i32.to_le_bytes().to_vec(),
    );
    assert_eq!(
        Some(Cell::new(10, 20)),
        read_active_player(&memory, &BLUECG)
    );
}
