use cg_core::CellKind;
use cg_map::{MapColors, MapPixels};

#[test]
fn renders_each_cell_kind_with_a_distinct_rgba_color() {
    let colors = MapColors::default();
    let pixels = MapPixels::from_kinds(
        5,
        1,
        &[
            CellKind::Walkable,
            CellKind::Wall,
            CellKind::WallInterior,
            CellKind::Unexplored,
            CellKind::Teleport,
        ],
        colors,
    );
    assert_eq!(20, pixels.rgba.len());
    assert_eq!(colors.walkable, pixels.pixel(0, 0));
    assert_eq!(colors.wall, pixels.pixel(1, 0));
    assert_eq!(colors.wall_interior, pixels.pixel(2, 0));
    assert_eq!(colors.unexplored, pixels.pixel(3, 0));
    assert_eq!(colors.teleport, pixels.pixel(4, 0));
    assert_ne!(colors.walkable, colors.wall);
    let brightness =
        |color: [u8; 4]| u32::from(color[0]) + u32::from(color[1]) + u32::from(color[2]);
    assert!(brightness(colors.wall_interior) < brightness(colors.wall));
    assert!(brightness(colors.wall) < brightness(colors.walkable));
}

#[test]
fn can_render_a_terrain_map() {
    let pixels = MapPixels::from_kinds(1, 1, &[CellKind::Walkable], MapColors::default());
    assert_eq!(1, pixels.width);
    assert_eq!(1, pixels.height);
}
