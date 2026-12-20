use cg_core::Cell;
use cg_map::{find_stairs, find_teleports, GraphicCatalog, MapData, MarkerKind, TerrainMap};

fn map(width: i32, height: i32, objects: &[(i32, i32, u16, u16)]) -> MapData {
    let count = (width * height) as usize;
    let mut data = MapData {
        width,
        height,
        ground: vec![0; count],
        objects: vec![0; count],
        flags: vec![0; count],
    };
    for (east, south, object, flag) in objects {
        let index = (east + south * width) as usize;
        data.objects[index] = *object;
        data.flags[index] = *flag;
    }
    data
}

#[test]
fn finds_up_down_and_movement_markers_from_stair_flags_and_object_ids() {
    let data = map(
        4,
        2,
        &[
            (0, 0, 17952, 0xC003),
            (1, 0, 17953, 0xC003),
            (2, 0, 14676, 0xC003),
            (3, 0, 16628, 0xC003),
            (0, 1, 16615, 0xC003),
            (1, 1, 12345, 0xC003),
        ],
    );

    let markers = find_stairs(&data);

    assert_eq!(
        markers,
        vec![
            (Cell::new(0, 0), MarkerKind::StairUp),
            (Cell::new(1, 0), MarkerKind::StairDown),
            (Cell::new(2, 0), MarkerKind::StairJump),
            (Cell::new(3, 0), MarkerKind::StairUp),
            (Cell::new(0, 1), MarkerKind::StairDown),
            (Cell::new(1, 1), MarkerKind::StairUnknown),
        ]
    );
}

#[test]
fn cave_like_ground_texture_alone_is_not_a_portal_marker() {
    let mut data = map(2, 2, &[]);
    let index = 3;
    data.ground[index] = 0x15F0;
    data.flags[index] = 0xC000;

    assert!(find_stairs(&data).is_empty());
}

#[test]
fn multi_tile_teleport_stone_produces_only_one_center_marker() {
    const PATTERN: [[u16; 7]; 7] = [
        [0x04D1, 0x04D2, 0x04D3, 0x04D4, 0x04D5, 0x04D6, 0x04D7],
        [0x04D8, 0x04D9, 0x04DA, 0x04DB, 0x04DC, 0x04DD, 0x04DE],
        [0x04DF, 0x04E0, 0x04E1, 0x04E2, 0x04E3, 0x04E4, 0x04E5],
        [0x04E6, 0x04E7, 0x04E8, 0x04E9, 0x04EA, 0x04EB, 0x04EC],
        [0x04ED, 0x04EE, 0x04EF, 0x04F0, 0x04F1, 0x04F2, 0x04F3],
        [0x04F4, 0x04F5, 0x04F6, 0x04F7, 0x04F8, 0x04F9, 0x04FA],
        [0x04FB, 0x04FC, 0x04FD, 0x04FE, 0x04FF, 0x0500, 0x0501],
    ];
    let mut data = map(7, 7, &[]);
    data.flags.fill(0xC000);
    for (row, values) in PATTERN.into_iter().enumerate() {
        for (column, value) in values.into_iter().enumerate() {
            data.ground[column + row * 7] = value;
        }
    }
    data.objects[3 + 3 * 7] = 0x2E1B;

    assert_eq!(
        vec![(Cell::new(3, 3), MarkerKind::TeleportStone)],
        find_stairs(&data)
    );
}

#[test]
fn adjacent_teleport_tiles_become_one_centered_group() {
    let width = 8;
    let height = 6;
    let mut data = map(width, height, &[]);
    data.flags.fill(0xC000);
    for (east, south) in [(1, 1), (2, 1), (1, 2), (2, 2), (4, 0), (5, 1), (7, 5)] {
        data.flags[(east + south * width) as usize] = 0xC00A;
    }
    let terrain = TerrainMap::classify(&data, &GraphicCatalog::new());

    let groups = find_teleports(&terrain);

    assert_eq!(groups.len(), 3);
    assert_eq!(groups[0].cells, [Cell::new(4, 0), Cell::new(5, 1)]);
    assert_eq!(groups[0].anchor, Cell::new(4, 0));
    assert_eq!(groups[0].center, [5.0, 1.0]);
    assert_eq!(
        groups[1].cells,
        [
            Cell::new(1, 1),
            Cell::new(2, 1),
            Cell::new(1, 2),
            Cell::new(2, 2),
        ]
    );
    assert_eq!(groups[1].anchor, Cell::new(1, 1));
    assert_eq!(groups[1].center, [2.0, 2.0]);
    assert_eq!(groups[2].cells, [Cell::new(7, 5)]);
    assert_eq!(groups[2].center, [7.5, 5.5]);
}
