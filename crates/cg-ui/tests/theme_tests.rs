use cg_ui::theme::Theme;

#[test]
fn light_and_dark_themes_have_complete_distinct_semantic_colors() {
    for theme in [Theme::light(), Theme::dark()] {
        let colors = [
            theme.walkable,
            theme.wall,
            theme.wall_interior,
            theme.unexplored,
            theme.teleport,
            theme.npc,
            theme.clue,
            theme.route,
            theme.route_unknown,
            theme.selection,
        ];
        for (index, left) in colors.iter().enumerate() {
            for right in &colors[index + 1..] {
                assert_ne!(left, right);
            }
        }
    }
}

#[test]
fn wall_interior_blocks_are_the_darkest_map_tier_in_both_themes() {
    for theme in [Theme::light(), Theme::dark()] {
        let brightness = |color: eframe::egui::Color32| {
            u32::from(color.r()) + u32::from(color.g()) + u32::from(color.b())
        };
        assert!(brightness(theme.wall_interior) < brightness(theme.wall));
        assert!(brightness(theme.wall) < brightness(theme.walkable));
        assert!(theme.wall_interior.r() < 32);
        assert!(theme.wall_interior.g() < 32);
        assert!(theme.wall_interior.b() < 40);
    }
}
