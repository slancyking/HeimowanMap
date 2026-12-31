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

struct SceneMemory {
    table: Vec<u8>,
    actor: Vec<u8>,
}

impl cg_adapter_api::MemorySource for SceneMemory {
    fn read(&self, address: usize, size: usize) -> Result<Vec<u8>, cg_adapter_api::ProcessError> {
        let data = match address {
            a if a == BLUECG.map_unit_table_address => &self.table,
            0x123400 => &self.actor,
            _ => return Err(cg_adapter_api::ProcessError::Read),
        };
        data.get(..size)
            .map(Vec::from)
            .ok_or(cg_adapter_api::ProcessError::Read)
    }
}

impl SceneMemory {
    fn new() -> Self {
        let mut table = empty_table();
        set_unit(&mut table, 0, 2, 1, 241, 246, 0x1000, "冰企鵝");
        put_i32(&mut table, 284, 0x123400);
        let mut actor = vec![0; 0x368];
        put_i32(&mut actor, 0x24, 0x1034);
        actor[196..213].copy_from_slice(&table[84..101]);
        put_i32(&mut actor, 680, 100);
        put_i32(&mut actor, 684, 100);
        let mut scene = Self { table, actor };
        scene.move_to(240, 245);
        scene
    }

    fn move_to(&mut self, east: i32, south: i32) {
        put_i32(&mut self.actor, 516, east ^ EAST_KEY);
        put_i32(&mut self.actor, 520, EAST_KEY);
        put_i32(&mut self.actor, 532, south ^ SOUTH_KEY);
        put_i32(&mut self.actor, 536, SOUTH_KEY);
    }

    fn cells(&self) -> Vec<Cell> {
        cg_adapter_bluecg::reader::read_snapshot(self, &BLUECG, true)
            .npcs
            .into_iter()
            .map(|n| Cell::new(n.east, n.south))
            .collect()
    }
}

#[test]
fn live_npc_moves_even_when_the_map_unit_and_player_never_change() {
    let mut scene = SceneMemory::new();
    assert_eq!(scene.cells(), [Cell::new(240, 245)]);
    scene.move_to(239, 245);
    assert_eq!(scene.cells(), [Cell::new(239, 245)]);
    scene.move_to(239, 246);
    assert_eq!(scene.cells(), [Cell::new(239, 246)]);
    put_i16(&mut scene.table, 0, 0);
    assert!(scene.cells().is_empty());
}

#[test]
fn live_npc_resolves_before_deduplication_and_rejects_unrelated_or_invalid_actors() {
    let mut scene = SceneMemory::new();
    set_unit(&mut scene.table, 1, 2, 1, 241, 246, 0x1000, "士兵");
    assert_eq!(scene.cells(), [Cell::new(240, 245), Cell::new(241, 246)]);
    for offset in [0x24, 196, 680, 684] {
        let mut scene = SceneMemory::new();
        put_i32(&mut scene.actor, offset, 0);
        assert_eq!(scene.cells(), [Cell::new(241, 246)]);
    }
    scene.move_to(-1, 10);
    assert_eq!(scene.cells(), [Cell::new(241, 246)]);
    scene.actor.clear();
    assert_eq!(scene.cells(), [Cell::new(241, 246)]);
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
fn ground_items_include_chests_and_drops_independently_of_npcs_and_portals() {
    use cg_adapter_bluecg::reader::read_snapshot_with_items;
    let mut table = empty_table();
    set_unit(&mut table, 0, 2, 1, 1, 1, 0x1000, "士兵");
    set_unit(&mut table, 1, 2, 1, 2, 2, 0x1000, "");
    for (i, (valid, kind, flags, label, x)) in [
        (2, 2, 0x400, "木桶", 3),
        (2, 2, 0x400, "木桶", 3),
        (2, 2, 0x400, "魔石", 3),
        (2, 2, 0x400, "寶箱", 5),
        (2, 8, 0x400, "木桶", 6),
        (0, 2, 0x400, "木桶", 7),
        (2, 2, 0x200, "木桶", 8),
        (2, 2, 0x400, "木桶", -1),
        (2, 2, 0x400, "黑色寶箱", 9),
        (2, 2, 0x400, "白色寶箱", 10),
        (2, 2, 0x400, "   ", 11),
        (2, 2, 0x400, "", 12),
    ]
    .into_iter()
    .enumerate()
    {
        set_unit(&mut table, i + 2, valid, kind, x, 3, flags, "");
        let start = (i + 2) * BLUECG.map_unit_record_size + 201;
        let bytes = encoding_rs::BIG5.encode(label).0;
        table[start..start + bytes.len()].copy_from_slice(&bytes);
    }
    let mut scene = SceneMemory {
        table,
        actor: vec![],
    };
    let before = read_snapshot_with_items(&scene, &BLUECG, true, false);
    assert!(before.ground_items.is_empty());
    let items_only = read_snapshot_with_items(&scene, &BLUECG, false, true);
    assert!(items_only.npcs.is_empty() && !items_only.npc_list_valid);
    let after = read_snapshot_with_items(&scene, &BLUECG, true, true);
    assert_eq!(items_only.ground_items, after.ground_items);
    assert_eq!(before.npcs, after.npcs);
    assert_eq!(before.portals, after.portals);
    assert_eq!(
        after
            .ground_items
            .iter()
            .map(|n| (n.name.as_str(), n.cell.east, n.cell.south))
            .collect::<Vec<_>>(),
        [
            ("木桶", 3, 3),
            ("魔石", 3, 3),
            ("寶箱", 5, 3),
            ("黑色寶箱", 9, 3),
            ("白色寶箱", 10, 3)
        ]
    );
    scene.table.fill(0);
    assert!(read_snapshot_with_items(&scene, &BLUECG, true, true)
        .ground_items
        .is_empty());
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
