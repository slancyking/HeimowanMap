use cg_adapter_mainland_classic::units::{
    collect_npcs, parse_npc_object, table_pointers, MAINLAND_CLASSIC_3000_UNITS,
};
use cg_core::Cell;

const PLAYER_FLAGS: u32 = 0x0134;
const FLAGGED_PLAYER_FLAGS: u32 = 0x0008_0134;
const PET_FLAGS: u32 = 0x0234;
const ITEM_FLAGS: u32 = 0x0434;
const TRANSIENT_FLAGS: u32 = 0x0034;
const NPC_FLAGS: u32 = 0x1034;

fn object(name: &str, east: i32, south: i32, model_id: i32, flags: u32) -> Vec<u8> {
    let layout = &MAINLAND_CLASSIC_3000_UNITS;
    let mut raw = vec![0_u8; layout.object_size];
    raw[layout.flags_offset..layout.flags_offset + 4].copy_from_slice(&flags.to_le_bytes());
    // Idle players and pets in a live client also carry 1 here. Keep the
    // value in fixtures so the old counter-based heuristic cannot pass them.
    raw[0x1D4..0x1D8].copy_from_slice(&1_u32.to_le_bytes());
    let east_key = 12_000_i32;
    let south_key = 23_000_i32;
    raw[layout.east_key_a_offset..layout.east_key_a_offset + 4]
        .copy_from_slice(&east_key.to_le_bytes());
    raw[layout.east_key_b_offset..layout.east_key_b_offset + 4]
        .copy_from_slice(&(east_key ^ east).to_le_bytes());
    raw[layout.south_key_a_offset..layout.south_key_a_offset + 4]
        .copy_from_slice(&south_key.to_le_bytes());
    raw[layout.south_key_b_offset..layout.south_key_b_offset + 4]
        .copy_from_slice(&(south_key ^ south).to_le_bytes());
    raw[layout.model_id_offset..layout.model_id_offset + 4]
        .copy_from_slice(&model_id.to_le_bytes());
    let encoded = encoding_rs::GBK.encode(name).0;
    raw[layout.name_offset..layout.name_offset + encoded.len()].copy_from_slice(&encoded);
    raw
}

#[test]
fn parses_the_verified_classic_npc_object_layout() {
    let layout = &MAINLAND_CLASSIC_3000_UNITS;
    let raw = object("德兰地", 216, 106, 14005, NPC_FLAGS);

    let npc = parse_npc_object(&raw, layout).expect("NPC object");

    assert_eq!(npc.name, "德兰地");
    assert_eq!((npc.east, npc.south), (216, 106));
    assert_eq!(npc.model_id, 14005);
}

#[test]
fn rejects_non_npc_entities_that_previously_matched_the_idle_counter() {
    let layout = &MAINLAND_CLASSIC_3000_UNITS;
    let non_npcs = [
        ("吃王八配芥末", 63, 79, 106_264, PLAYER_FLAGS),
        ("甘道夫Ω罗宾逊", 63, 79, 120_084, FLAGGED_PLAYER_FLAGS),
        ("虚弱的雏鸟", 65, 84, 107_213, PET_FLAGS),
        ("单眼巨人", 69, 83, 101_811, PET_FLAGS),
        ("熔炼银怪", 73, 86, 101_622, PET_FLAGS),
        ("雪儿波波", 60, 93, 110_398, PET_FLAGS),
        ("圣诞波波", 70, 93, 110_397, PET_FLAGS),
        ("宝石鼠铜奖", 62, 79, 26_533, ITEM_FLAGS),
        ("", 72, 86, 114_201, TRANSIENT_FLAGS),
    ];

    for (name, east, south, model_id, flags) in non_npcs {
        let raw = object(name, east, south, model_id, flags);
        assert!(
            parse_npc_object(&raw, layout).is_none(),
            "{name} ({flags:#x}) must not be parsed as an NPC"
        );
    }
}

#[test]
fn table_reads_unique_pointers_and_collects_only_classified_npcs() {
    let layout = &MAINLAND_CLASSIC_3000_UNITS;
    let mut table = vec![0_u8; layout.table_slots * layout.table_entry_size];
    let entries = [
        (41, 0x0100_0000_usize),
        (42, 0x0200_0000),
        (43, 0x0200_0000),
        (44, 0x0300_0000),
    ];
    for (slot, pointer) in entries {
        let offset = slot * layout.table_entry_size + layout.table_pointer_offset;
        table[offset..offset + 4].copy_from_slice(&(pointer as u32).to_le_bytes());
    }
    assert_eq!(
        table_pointers(&table, layout),
        vec![0x0100_0000, 0x0200_0000, 0x0300_0000]
    );

    let objects = [
        object("梅兰克", 217, 107, 14000, NPC_FLAGS),
        object("恭子", 215, 118, 14010, NPC_FLAGS),
        object("美佳", 216, 118, 14007, NPC_FLAGS),
        object("德兰地", 216, 106, 14005, NPC_FLAGS),
        object("专管称号的阿姆", 73, 83, 14100, NPC_FLAGS),
        object("登入用传送石", 63, 77, 103010, NPC_FLAGS),
        object("吃王八配芥末", 63, 79, 106264, PLAYER_FLAGS),
        object("甘道夫Ω罗宾逊", 63, 79, 120084, FLAGGED_PLAYER_FLAGS),
        object("虚弱的雏鸟", 65, 84, 107213, PET_FLAGS),
        object("单眼巨人", 69, 83, 101811, PET_FLAGS),
        object("熔炼银怪", 73, 86, 101622, PET_FLAGS),
        object("宝石鼠铜奖", 62, 79, 26533, ITEM_FLAGS),
    ];
    let npcs = collect_npcs(
        objects.iter().map(Vec::as_slice),
        layout,
        Some(Cell::new(63, 84)),
    );

    assert_eq!(npcs.len(), 6);
    let found: Vec<_> = npcs
        .iter()
        .map(|npc| (npc.name.as_str(), npc.east, npc.south))
        .collect();
    for expected in [
        ("德兰地", 216, 106),
        ("梅兰克", 217, 107),
        ("美佳", 216, 118),
        ("恭子", 215, 118),
        ("专管称号的阿姆", 73, 83),
        ("登入用传送石", 63, 77),
    ] {
        assert!(found.contains(&expected));
    }
}
