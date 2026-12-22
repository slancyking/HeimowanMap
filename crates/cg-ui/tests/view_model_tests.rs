use cg_core::Cell;
use cg_ui::view_model::{direction_arrow, map_file_name, map_file_stem_id};

#[test]
fn direction_arrows_match_the_isometric_game_coordinates() {
    let player = Cell::new(10, 10);
    assert_eq!(direction_arrow(player, Cell::new(10, 11)), "↘");
    assert_eq!(direction_arrow(player, Cell::new(11, 11)), "→");
    assert_eq!(direction_arrow(player, Cell::new(11, 10)), "↗");
    assert_eq!(direction_arrow(player, Cell::new(11, 9)), "↑");
    assert_eq!(direction_arrow(player, Cell::new(10, 9)), "↖");
    assert_eq!(direction_arrow(player, Cell::new(9, 9)), "←");
    assert_eq!(direction_arrow(player, Cell::new(9, 10)), "↙");
    assert_eq!(direction_arrow(player, Cell::new(9, 11)), "↓");
    assert_eq!(direction_arrow(player, Cell::new(10, 10)), "↘");
}

#[test]
fn map_paths_expose_their_file_name_and_short_map_id() {
    assert_eq!(map_file_name(r"map\0\1170.dat"), Some("1170.dat"));
    assert_eq!(map_file_name("map/1/6/935.DAT"), Some("935.DAT"));
    assert_eq!(map_file_stem_id(r"map\0\1170.dat"), Some("1170"));
    assert_eq!(map_file_stem_id("bluecg:map/0/402.2.dat"), Some("402.2"));
    assert_eq!(map_file_stem_id("map/0/935.DAT"), Some("935"));
    assert_eq!(map_file_stem_id(r"map\0\1170"), None);
    assert_eq!(map_file_name(""), None);
}
