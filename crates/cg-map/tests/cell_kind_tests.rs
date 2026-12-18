use cg_core::{CellKind, CollisionMode};
use cg_map::{infer_collision_mode, GraphicCatalog, MapData, TerrainMap};

fn map(width: i32, height: i32, ground: u16) -> MapData {
    let count = (width * height) as usize;
    MapData {
        width,
        height,
        ground: vec![ground; count],
        objects: vec![0; count],
        flags: vec![0xC000; count],
    }
}

#[test]
fn flags_choose_unexplored_teleport_and_low_bit_collision() {
    let mut data = map(5, 1, 1);
    data.flags[0] = 0;
    data.flags[1] = 0xC00A;
    data.flags[2] = 0xC001;
    data.objects[3] = 250;
    let terrain = TerrainMap::classify(&data, &GraphicCatalog::new());
    assert_eq!(CellKind::Unexplored, terrain.kind_at(0, 0));
    assert_eq!(CellKind::Teleport, terrain.kind_at(1, 0));
    assert_eq!(CellKind::Wall, terrain.kind_at(2, 0));
    assert_eq!(CellKind::Walkable, terrain.kind_at(3, 0));
    assert_eq!(CellKind::Walkable, terrain.kind_at(4, 0));
}

#[test]
fn empty_ground_and_object_are_blocked() {
    let data = map(2, 1, 0);
    let terrain = TerrainMap::classify(&data, &GraphicCatalog::new());
    assert_eq!(CellKind::Wall, terrain.kind_at(0, 0));
    assert_eq!(CellKind::Wall, terrain.kind_at(1, 0));
}

#[test]
fn full_16_bit_walk_word_is_reduced_modulo_100_without_texture_ranges() {
    let mut catalog = GraphicCatalog::new();
    catalog.insert_legacy(5000, 0, 1, 1);
    catalog.insert_legacy(5001, 1, 1, 1);
    catalog.insert_legacy(12928, 0, 1, 1);
    catalog.insert_legacy(12927, 1, 1, 1);
    let mut data = map(4, 1, 1);
    data.ground[0] = 5000;
    data.ground[1] = 5001;
    data.ground[2] = 12928;
    data.ground[3] = 12927;

    let terrain = TerrainMap::classify(&data, &catalog);

    assert_eq!(CellKind::Wall, terrain.kind_at(0, 0));
    assert_eq!(CellKind::Walkable, terrain.kind_at(1, 0));
    assert_eq!(CellKind::Wall, terrain.kind_at(2, 0));
    assert_eq!(CellKind::Walkable, terrain.kind_at(3, 0));
}

#[test]
fn blocked_ground_100_is_drawn_as_wall_interior() {
    let mut catalog = GraphicCatalog::new();
    catalog.insert_legacy(100, 0, 1, 1);
    let mut data = map(3, 1, 1);
    data.ground[0] = 100;
    data.ground[2] = 100;
    data.flags[2] = 0;

    let terrain = TerrainMap::classify(&data, &catalog);

    assert_eq!(CellKind::WallInterior, terrain.kind_at(0, 0));
    assert_eq!(CellKind::Walkable, terrain.kind_at(1, 0));
    assert_eq!(CellKind::Unexplored, terrain.kind_at(2, 0));
}

#[test]
fn graphic_ids_from_20000_use_the_modern_table_slot() {
    let mut catalog = GraphicCatalog::new();
    catalog.insert_legacy(23041, 0, 1, 1);
    catalog.insert_modern(23041, 1, 1, 1);
    let data = map(1, 1, 23041);

    let terrain = TerrainMap::classify(&data, &catalog);

    assert_eq!(CellKind::Walkable, terrain.kind_at(0, 0));
}

#[test]
fn walk_mod_two_is_a_walkable_override() {
    let mut catalog = GraphicCatalog::new();
    catalog.insert_legacy(3000, 0, 1, 1);
    catalog.insert_legacy(4000, 2, 2, 1);
    let mut data = map(4, 1, 3000);
    data.ground[1] = 1;
    data.ground[2] = 1;
    data.objects[1] = 4000;

    let terrain = TerrainMap::classify(&data, &catalog);

    assert_eq!(CellKind::Wall, terrain.kind_at(0, 0));
    assert_eq!(CellKind::Walkable, terrain.kind_at(1, 0));
    assert_eq!(CellKind::Walkable, terrain.kind_at(2, 0));
    assert_eq!(CellKind::Wall, terrain.kind_at(3, 0));
}

#[test]
fn blocked_state_cannot_overwrite_a_walkable_override() {
    let mut catalog = GraphicCatalog::new();
    catalog.insert_legacy(4000, 2, 1, 1);
    catalog.insert_legacy(3000, 0, 1, 1);
    let mut data = map(1, 1, 4000);
    data.objects[0] = 3000;

    let terrain = TerrainMap::classify(&data, &catalog);

    assert_eq!(CellKind::Walkable, terrain.kind_at(0, 0));
}

#[test]
fn object_footprint_extends_east_and_north_from_the_anchor() {
    let mut data = map(5, 4, 1);
    data.objects[1 + 2 * 5] = 12542;
    let mut catalog = GraphicCatalog::new();
    catalog.insert_legacy(12542, 0, 3, 3);

    let terrain = TerrainMap::classify(&data, &catalog);

    for east in 1..=3 {
        for south in 0..=2 {
            assert_eq!(
                CellKind::Wall,
                terrain.kind_at(east, south),
                "covered cell ({east}, {south})"
            );
        }
    }
    assert_eq!(CellKind::Walkable, terrain.kind_at(0, 0));
    assert_eq!(CellKind::Walkable, terrain.kind_at(4, 0));
    assert_eq!(CellKind::Walkable, terrain.kind_at(1, 3));
}

#[test]
fn modern_graphic_ids_use_the_same_client_footprint() {
    let mut data = map(6, 4, 1);
    data.objects[2 + 2 * 6] = 23270;
    let mut catalog = GraphicCatalog::new();
    catalog.insert_modern(23270, 0, 3, 3);

    let terrain = TerrainMap::classify(&data, &catalog);

    assert_eq!(CellKind::Wall, terrain.kind_at(4, 0));
    assert_eq!(CellKind::Wall, terrain.kind_at(2, 2));
    assert_eq!(CellKind::Walkable, terrain.kind_at(1, 0));
    assert_eq!(CellKind::Walkable, terrain.kind_at(2, 3));
}

#[test]
fn low_ground_ids_use_the_client_direction_bit() {
    let mut data = map(2, 1, 4);
    data.flags[0] = 0xC000;
    data.flags[1] = 0x8000;

    let terrain = TerrainMap::classify(&data, &GraphicCatalog::new());

    assert_eq!(CellKind::Wall, terrain.kind_at(0, 0));
    assert_eq!(CellKind::Walkable, terrain.kind_at(1, 0));
}

#[test]
fn flag_collision_mode_reads_only_bit_zero_of_the_high_flag_byte() {
    let mut catalog = GraphicCatalog::new();
    catalog.insert_legacy(5000, 0, 1, 1);
    let data = MapData {
        width: 5,
        height: 1,
        ground: vec![5000; 5],
        objects: vec![0; 5],
        flags: vec![0xC000, 0xC100, 0xC00A, 0, 0x8000],
    };

    let terrain = TerrainMap::classify_with_mode(&data, &catalog, CollisionMode::Flags);

    assert_eq!(CellKind::Walkable, terrain.kind_at(0, 0));
    assert_eq!(CellKind::Wall, terrain.kind_at(1, 0));
    assert_eq!(CellKind::Teleport, terrain.kind_at(2, 0));
    assert_eq!(CellKind::Unexplored, terrain.kind_at(3, 0));
    assert_eq!(CellKind::Walkable, terrain.kind_at(4, 0));
}

#[test]
fn automatic_mode_detects_maps_with_server_flag_collision() {
    let mut flag_map = map(1, 1, 1);
    flag_map.flags[0] = 0xC100;
    assert_eq!(
        CollisionMode::GraphicInfo,
        infer_collision_mode(&map(1, 1, 1))
    );
    assert_eq!(CollisionMode::Flags, infer_collision_mode(&flag_map));
}
