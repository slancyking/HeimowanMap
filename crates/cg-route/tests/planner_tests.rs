use cg_core::{Cell, CellKind};
use cg_map::{GraphicCatalog, MapData, TerrainMap};
use cg_route::RoutePlanner;

fn terrain(width: i32, height: i32, kinds: &[CellKind]) -> TerrainMap {
    assert_eq!((width * height) as usize, kinds.len());

    let mut ground = vec![1; kinds.len()];
    let flags = kinds
        .iter()
        .map(|kind| match kind {
            CellKind::Walkable | CellKind::Wall | CellKind::WallInterior => 0xC000,
            CellKind::Unexplored => 0,
            CellKind::Teleport => 0xC00A,
        })
        .collect();
    for (index, kind) in kinds.iter().enumerate() {
        if *kind == CellKind::Wall {
            ground[index] = 1000;
        } else if *kind == CellKind::WallInterior {
            ground[index] = 100;
        }
    }
    let data = MapData {
        width,
        height,
        ground,
        objects: vec![0; kinds.len()],
        flags,
    };
    let mut catalog = GraphicCatalog::new();
    catalog.insert_legacy(1000, 0, 1, 1);
    catalog.insert_legacy(100, 0, 1, 1);
    TerrainMap::classify(&data, &catalog)
}

#[test]
fn open_map_uses_eight_directions() {
    let map = terrain(3, 3, &[CellKind::Walkable; 9]);
    let plan = RoutePlanner::find_path(&map, Cell::new(0, 0), Cell::new(2, 2)).unwrap();
    assert_eq!(3, plan.path.len());
    assert!(!plan.uses_unknown);
}

#[test]
fn physical_octile_distance_beats_an_equal_step_zigzag() {
    let map = terrain(7, 5, &[CellKind::Walkable; 35]);

    let plan = RoutePlanner::find_path(&map, Cell::new(0, 2), Cell::new(6, 4)).unwrap();

    assert_eq!(7, plan.path.len());
    assert!(
        plan.path.iter().all(|cell| cell.south >= 2),
        "unexpected northward detour: {:?}",
        plan.path
    );
}

#[test]
fn diagonal_move_is_blocked_by_either_side_wall() {
    use CellKind::{Walkable, Wall};
    let map = terrain(2, 2, &[Walkable, Wall, Walkable, Walkable]);
    let plan = RoutePlanner::find_path(&map, Cell::new(0, 0), Cell::new(1, 1)).unwrap();
    assert_eq!(
        vec![Cell::new(0, 0), Cell::new(0, 1), Cell::new(1, 1)],
        plan.path
    );
}

#[test]
fn explored_route_wins_over_shorter_unknown_route() {
    use CellKind::{Unexplored, Walkable};
    let kinds = [
        Walkable, Walkable, Walkable, Walkable, Walkable, Walkable, Walkable, Walkable, Unexplored,
        Unexplored, Unexplored, Unexplored, Unexplored, Walkable,
    ];
    let map = terrain(7, 2, &kinds);

    let plan = RoutePlanner::find_path(&map, Cell::new(0, 1), Cell::new(6, 1)).unwrap();

    assert!(!plan.uses_unknown, "unexpected path: {:?}", plan.path);
    assert_eq!(9, plan.path.len());
    assert!(!plan.approximate);
}

#[test]
fn equal_length_route_prefers_explored_cells() {
    use CellKind::{Unexplored, Walkable};
    let mut kinds = [Walkable; 15];
    kinds[2] = Unexplored;
    let map = terrain(5, 3, &kinds);

    let plan = RoutePlanner::find_path(&map, Cell::new(0, 0), Cell::new(4, 2)).unwrap();

    assert_eq!(5, plan.path.len());
    assert!(!plan.uses_unknown, "unexpected path: {:?}", plan.path);
}

#[test]
fn unknown_cells_are_used_when_no_known_route_exists() {
    use CellKind::{Unexplored, Walkable};
    let map = terrain(
        5,
        1,
        &[Walkable, Unexplored, Unexplored, Unexplored, Walkable],
    );
    let plan = RoutePlanner::find_path(&map, Cell::new(0, 0), Cell::new(4, 0)).unwrap();
    assert!(plan.uses_unknown);
    assert_eq!(5, plan.path.len());
}

#[test]
fn many_teleport_cells_do_not_make_a_longer_detour_win() {
    use CellKind::{Teleport, Walkable};
    let mut kinds = [Walkable; 80];
    for kind in &mut kinds[41..79] {
        *kind = Teleport;
    }
    let map = terrain(40, 2, &kinds);

    let plan = RoutePlanner::find_path(&map, Cell::new(0, 1), Cell::new(39, 1)).unwrap();

    assert_eq!(40, plan.path.len());
    assert!(!plan.uses_unknown);
}

#[test]
fn wall_target_is_allowed_as_endpoint() {
    use CellKind::{Walkable, Wall};
    let map = terrain(2, 1, &[Walkable, Wall]);
    let plan = RoutePlanner::find_path(&map, Cell::new(0, 0), Cell::new(1, 0)).unwrap();
    assert_eq!(Cell::new(1, 0), *plan.path.last().unwrap());
}

#[test]
fn unreachable_target_returns_approximate_direction() {
    use CellKind::{Walkable, Wall};
    let map = terrain(3, 1, &[Walkable, Wall, Walkable]);
    let plan = RoutePlanner::find_path(&map, Cell::new(0, 0), Cell::new(2, 0)).unwrap();
    assert!(plan.approximate);
    assert_eq!(vec![Cell::new(0, 0), Cell::new(2, 0)], plan.path);
}
