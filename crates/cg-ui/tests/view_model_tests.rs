use cg_core::Cell;
use cg_ui::view_model::direction_arrow;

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
