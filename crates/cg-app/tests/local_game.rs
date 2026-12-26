use cg_core::ClientKind;
use cg_core::{Cell, CollisionMode};
use cg_game::client::resource_profile;
use cg_game::game_reader::GameReader;
use cg_game::windows::list_game_windows;
use cg_map::{
    find_stairs, find_teleports, infer_collision_mode, load_graphic_catalog, MapData, MarkerKind,
    TerrainMap,
};
use cg_route::{RoutePlanner, WorldMapGraph};
use std::path::PathBuf;

fn configured_game_dir() -> Option<PathBuf> {
    std::env::var_os("HEIMOWAN_MAP_CGDIR").map(PathBuf::from)
}

#[test]
fn loads_verified_maps_when_a_local_game_directory_is_configured() {
    let Some(game_dir) = configured_game_dir() else {
        return;
    };
    for relative in [r"map\0\43100.dat", r"map\0\34015.dat", r"map\1\1\2855.dat"] {
        let map = MapData::load(game_dir.join(relative)).expect("verified map should load");
        assert!(map.width > 0 && map.height > 0);
    }
}

#[test]
fn reads_a_live_online_window_when_available() {
    let Some(_game_dir) = configured_game_dir() else {
        return;
    };
    let Some(window) = list_game_windows().into_iter().find(|window| {
        let lower = window.title.to_ascii_lowercase();
        lower.contains("map:") && lower.contains("name:")
    }) else {
        return;
    };

    let Ok(reader) = GameReader::open(window.process_id, window.client) else {
        return;
    };
    let snapshot = reader.read(true);

    assert!(!snapshot.memory_identity.line_name.is_empty());
    assert!(!snapshot.memory_identity.character_name.is_empty());
    assert!(snapshot.map_path.is_some());
    assert!(snapshot.player.is_some());
    assert!(snapshot.collision_mode.is_some());
    assert!(!snapshot.map_name.is_empty());
}

#[test]
fn excludes_launcher_windows_from_the_game_window_list() {
    let Some(_game_dir) = configured_game_dir() else {
        return;
    };

    let windows = list_game_windows();
    assert!(!windows.is_empty(), "expected a running BlueCG game window");
    for window in windows {
        assert!(
            !window.title.to_ascii_lowercase().contains("launcher"),
            "launcher leaked into game windows: {}",
            window.title
        );
    }
}

#[test]
fn bluecg_map_65200_route_avoids_the_former_northward_zigzag() {
    let Some(game_dir) = configured_game_dir() else {
        return;
    };
    let map = MapData::load(game_dir.join(r"map\0\65200.dat")).expect("verified map should load");
    let resources = resource_profile(ClientKind::BlueCg).expect("bluecg adapter");
    let catalog = load_graphic_catalog(&game_dir, &map, &resources);
    let terrain = TerrainMap::classify(&map, &catalog);
    let from = Cell::new(493, 605);
    let to = Cell::new(582, 617);

    let plan = RoutePlanner::find_path(&terrain, from, to).expect("route should exist");
    let distance: u64 = plan
        .path
        .windows(2)
        .map(|pair| {
            let dx = (pair[1].east - pair[0].east).abs();
            let dy = (pair[1].south - pair[0].south).abs();
            if dx == 1 && dy == 1 {
                14
            } else {
                10
            }
        })
        .sum();

    assert_eq!(distance, 944);
    assert!(plan.path.iter().all(|cell| cell.south >= 605));
}

#[test]
fn bluecg_map_1000_names_static_exit_teleports_and_keeps_collision_honest() {
    let Some(game_dir) = configured_game_dir() else {
        return;
    };
    let map = MapData::load(game_dir.join(r"map\0\1000.dat")).expect("Tielan map should load");
    let resources = resource_profile(ClientKind::BlueCg).expect("bluecg adapter");
    let catalog = load_graphic_catalog(&game_dir, &map, &resources);
    let terrain = TerrainMap::classify(&map, &catalog);
    let targets: Vec<Cell> = WorldMapGraph::bundled()
        .exits_between(1_000, 100)
        .map(|edge| edge.cell)
        .collect();
    assert!(
        targets.len() > 3,
        "archive should retain every Freya gate tile"
    );

    let mut teleports = find_teleports(&terrain);
    let named = WorldMapGraph::bundled().name_teleports(1_000, &mut teleports);
    assert!(named >= 50, "most Tielan portals should have a destination");
    assert!(teleports
        .iter()
        .any(|teleport| teleport.name.as_deref() == Some("芙蕾雅")));
    assert!(teleports
        .iter()
        .any(|teleport| teleport.name.as_deref() == Some("大聖堂的入口")));

    // Regression: at this Freya position GraphicInfo correctly cannot reach
    // the south-east gate or an unreachable map target. They must stay honest
    // approximate directions rather than being forced into solid routes by
    // the much looser flag-layer model.
    let freya = MapData::load(game_dir.join(r"map\0\100.dat")).expect("Freya map should load");
    let freya_catalog = load_graphic_catalog(&game_dir, &freya, &resources);
    let freya_terrain = TerrainMap::classify(&freya, &freya_catalog);
    let live_position = Cell::new(480, 196);
    let south_gate = Cell::new(343, 497);
    assert!(
        RoutePlanner::find_path(&freya_terrain, live_position, south_gate)
            .unwrap()
            .approximate
    );
    let blocked_target = Cell::new(679, 129);
    assert!(
        RoutePlanner::find_path(&freya_terrain, Cell::new(486, 194), blocked_target)
            .unwrap()
            .approximate
    );
}

#[test]
fn bluecg_map_65200_route_to_north_is_not_marked_as_a_red_fallback() {
    let Some(game_dir) = configured_game_dir() else {
        return;
    };
    let map = MapData::load(game_dir.join(r"map\0\65200.dat")).expect("verified map should load");
    let resources = resource_profile(ClientKind::BlueCg).expect("bluecg adapter");
    let catalog = load_graphic_catalog(&game_dir, &map, &resources);
    let terrain = TerrainMap::classify(&map, &catalog);
    let from = Cell::new(493, 605);
    let to = Cell::new(535, 166);

    let plan = RoutePlanner::find_path(&terrain, from, to).expect("route should exist");
    let unknown_cells: Vec<_> = plan
        .path
        .iter()
        .copied()
        .filter(|cell| terrain.kind_at(cell.east, cell.south) == cg_core::CellKind::Unexplored)
        .collect();

    assert!(
        !plan.approximate,
        "reached only fallback path with {} cells",
        plan.path.len()
    );
    assert!(
        !plan.uses_unknown,
        "route crossed {} unknown cells; samples: {:?}",
        unknown_cells.len(),
        &unknown_cells[..unknown_cells.len().min(20)]
    );
}

#[test]
fn bluecg_map_59520_uses_the_clients_flag_collision_path() {
    let Some(game_dir) = configured_game_dir() else {
        return;
    };
    let map = MapData::load(game_dir.join(r"map\0\59520.dat")).expect("Elsha map should load");

    assert_eq!(CollisionMode::Flags, infer_collision_mode(&map));
    let terrain = TerrainMap::classify(&map, &cg_map::GraphicCatalog::new());
    let expected_walls = map
        .flags
        .iter()
        .filter(|flag| ((*flag >> 8) & 1) != 0)
        .count();
    let actual_walls = terrain
        .kinds()
        .iter()
        .filter(|kind| kind.is_blocked())
        .count();
    assert_eq!(expected_walls, actual_walls);
}

#[test]
fn bluecg_arena_map_detects_the_teleport_stone_pattern() {
    let Some(game_dir) = configured_game_dir() else {
        return;
    };
    let map = MapData::load(game_dir.join(r"map\0\1401.dat")).expect("arena map should load");

    assert_eq!(
        find_stairs(&map),
        vec![
            (Cell::new(34, 36), MarkerKind::TeleportStone),
            (Cell::new(118, 36), MarkerKind::TeleportStone),
        ]
    );
}
