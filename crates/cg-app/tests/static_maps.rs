#![cfg(feature = "client-bluecg")]

use cg_core::{Cell, CellKind, CollisionMode};
use cg_map::{
    bundled_bluecg_static_maps, GraphicCatalog, MapColors, MapData, MapPixels, StaticMap,
    StaticMapKind, TerrainMap,
};
use cg_route::RoutePlanner;

#[test]
fn bundled_2100_is_a_complete_100_by_100_static_terrain() {
    let archive = bundled_bluecg_static_maps();
    assert_eq!(archive.len(), 4_215);
    let canonical_ids = archive
        .keys()
        .filter(|key| key.line == archive.canonical_line(key.id).unwrap())
        .count();
    assert_eq!(canonical_ids, 4_211);
    assert!(archive.contains(cg_map::StaticMapKey::new(30_001, 6)));
    assert_eq!(archive.load(30_001).unwrap().line(), 6);
    assert_eq!(archive.load_variant(30_001, 0).unwrap().line(), 0);
    assert_eq!(
        archive.load(1_000).unwrap().kind(),
        StaticMapKind::PackDirect
    );
    assert_eq!(archive.load(1_000).unwrap().width(), 300);

    let map = archive.load(2_100).expect("static Vinoya village");
    assert_eq!((map.width(), map.height()), (100, 100));
    assert_eq!(map.cell_count(), 10_000);
    assert_eq!(map.walkable_count(), 4_423);
    assert_eq!(map.gates().len(), 7);

    let composite = map.static_only();
    assert_eq!(composite.explored_cells(), 0);
    assert_eq!(composite.terrain().width(), 100);
    assert_eq!(composite.terrain().height(), 100);
    assert_eq!(
        composite
            .terrain()
            .kinds()
            .iter()
            .filter(|kind| **kind == CellKind::Walkable)
            .count(),
        4_423
    );
    assert!(!composite.terrain().kinds().contains(&CellKind::Unexplored));
    let pixels = MapPixels::from_kinds(100, 100, composite.terrain().kinds(), MapColors::default());
    assert_eq!(
        (pixels.width, pixels.height, pixels.rgba.len()),
        (100, 100, 40_000)
    );
}

#[test]
fn partial_2100_native_map_only_overrides_nonzero_high_flag_cells() {
    let map = bundled_bluecg_static_maps().load(2_100).unwrap();
    let mut native = MapData {
        width: map.width(),
        height: map.height(),
        ground: vec![0; map.cell_count()],
        objects: vec![0; map.cell_count()],
        flags: vec![0; map.cell_count()],
    };
    let dynamic_object = 65_000_u16;
    assert!(!map.objects().contains(&dynamic_object));
    let explored_index = 123;
    native.ground[explored_index] = 54_321;
    native.objects[explored_index] = dynamic_object;
    native.flags[explored_index] = 0xC000;
    let native_terrain =
        TerrainMap::classify_with_mode(&native, &GraphicCatalog::new(), CollisionMode::Flags);
    let composite = map.overlay_native(&native, &native_terrain).unwrap();

    assert_eq!(composite.explored_cells(), 1);
    assert_eq!(composite.ground()[explored_index], 54_321);
    assert_eq!(composite.objects()[explored_index], dynamic_object);
    assert!(composite.is_native_cell(explored_index));
    assert_eq!(
        composite
            .terrain()
            .kind_at(explored_index as i32 % 100, explored_index as i32 / 100),
        CellKind::Walkable
    );
    for index in 0..map.cell_count() {
        if index == explored_index {
            continue;
        }
        assert!(!composite.is_native_cell(index));
        assert_eq!(composite.ground()[index], map.ground()[index]);
        assert_eq!(composite.objects()[index], map.objects()[index]);
        let expected = if map.is_walkable_index(index) {
            CellKind::Walkable
        } else if map.ground()[index] == 100 {
            CellKind::WallInterior
        } else {
            CellKind::Wall
        };
        assert_eq!(
            composite.terrain().kinds()[index],
            expected,
            "unexplored index {index}"
        );
    }
}

fn bitmap(width: usize, height: usize, walkable: impl Fn(usize, usize) -> bool) -> Vec<u8> {
    let mut bytes = vec![0_u8; (width * height).div_ceil(8)];
    for south in 0..height {
        for east in 0..width {
            if walkable(east, south) {
                let index = east + south * width;
                bytes[index >> 3] |= 1 << (index & 7);
            }
        }
    }
    bytes
}

#[test]
fn static_map_data_layer_stays_offline_and_avoids_the_deprecated_experiment_tree() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let deprecated = ["protocol", "maps", "full", "heimowan"].join("/");
    for relative in [
        "crates/cg-map/Cargo.toml",
        "crates/cg-map/src/overlay.rs",
        "crates/cg-map/src/static_archive.rs",
        "crates/cg-map/src/static_map.rs",
        "crates/cg-route/src/pocket_directory.rs",
        "crates/cg-route/src/world_graph.rs",
        "tools/static-map-pack-builder/Cargo.toml",
        "tools/static-map-pack-builder/src/main.rs",
    ] {
        let source = std::fs::read_to_string(root.join(relative)).expect("source is readable");
        assert!(
            !source.replace('\\', "/").contains(&deprecated),
            "{relative} references the deprecated converted-map experiment tree"
        );
        for network_token in ["http://", "https://", "reqwest", "ureq", "TcpStream"] {
            assert!(
                !source.contains(network_token),
                "{relative} contains runtime network token {network_token}"
            );
        }
    }
}

#[test]
fn routing_uses_native_collision_explored_and_static_walk_unexplored() {
    // A straight static path through (1,1) and a static detour along row 2.
    let static_walk = bitmap(5, 3, |east, south| {
        (south == 1 && east <= 3) || (south == 2) || (south == 1 && east == 4)
    });
    let map = StaticMap::from_layers(
        9_001,
        0,
        StaticMapKind::Travel,
        "routing fixture".to_owned(),
        false,
        5,
        3,
        vec![1; 15],
        vec![0; 15],
        static_walk,
        None,
        Vec::new(),
    )
    .unwrap();
    assert!(map.is_walkable(1, 1));
    assert!(map.is_walkable(1, 2));

    let mut native = MapData {
        width: 5,
        height: 3,
        ground: vec![0; 15],
        objects: vec![0; 15],
        flags: vec![0; 15],
    };
    let blocked = 1 + 5;
    native.ground[blocked] = 1;
    native.flags[blocked] = 0xC100;
    let native_terrain =
        TerrainMap::classify_with_mode(&native, &GraphicCatalog::new(), CollisionMode::Flags);
    let composite = map.overlay_native(&native, &native_terrain).unwrap();
    assert_eq!(composite.terrain().kind_at(1, 1), CellKind::Wall);
    assert_eq!(composite.terrain().kind_at(1, 2), CellKind::Walkable);

    let plan = RoutePlanner::find_path(composite.terrain(), Cell::new(0, 1), Cell::new(4, 1))
        .expect("detour through statically walkable row 2");
    assert!(!plan.approximate);
    assert!(
        !plan.uses_unknown,
        "unexplored cells must use known static walk"
    );
    assert!(!plan.path.contains(&Cell::new(1, 1)));
    assert!(plan.path.iter().any(|cell| cell.south == 2));

    // Native collision can also open a static wall in an explored cell.
    let mut opened = composite;
    let original_wall = (2, 0);
    assert_eq!(opened.terrain().kind_at(2, 0), CellKind::Wall);
    let native_open = [2_usize];
    for index in native_open {
        native.ground[index] = 1;
        native.flags[index] = 0xC000;
    }
    let native_terrain =
        TerrainMap::classify_with_mode(&native, &GraphicCatalog::new(), CollisionMode::Flags);
    opened = map.overlay_native(&native, &native_terrain).unwrap();
    assert_eq!(
        opened.terrain().kind_at(original_wall.0, original_wall.1),
        CellKind::Walkable
    );
}
