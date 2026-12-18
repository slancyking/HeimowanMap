use cg_core::{Cell, CellKind, CollisionMode};

#[test]
fn cell_uses_east_and_south_components() {
    let cell = Cell::new(12, 34);
    assert_eq!(12, cell.east);
    assert_eq!(34, cell.south);
}

#[test]
fn cell_kinds_are_distinct() {
    assert_ne!(CellKind::Walkable, CellKind::Wall);
    assert_ne!(CellKind::Wall, CellKind::WallInterior);
    assert!(CellKind::Wall.is_blocked());
    assert!(CellKind::WallInterior.is_blocked());
    assert_ne!(CellKind::Unexplored, CellKind::Teleport);
}

#[test]
fn runtime_collision_modes_are_decoded_explicitly() {
    assert_eq!(
        CollisionMode::GraphicInfo,
        CollisionMode::from_runtime_value(0)
    );
    assert_eq!(CollisionMode::Flags, CollisionMode::from_runtime_value(1));
    assert_eq!(
        CollisionMode::GraphicInfo,
        CollisionMode::from_runtime_value(2)
    );
    assert_eq!(
        CollisionMode::GraphicInfo,
        CollisionMode::from_runtime_value(-1)
    );
}
