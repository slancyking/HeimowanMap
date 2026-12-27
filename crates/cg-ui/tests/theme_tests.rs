use cg_ui::theme::Theme;
use eframe::egui;

#[test]
fn checkboxes_keep_visible_borders_in_both_themes() {
    for theme in [Theme::light(), Theme::dark()] {
        for mut checked in [false, true] {
            for (enabled, hovered) in [(true, false), (true, true), (false, false)] {
                let ctx = egui::Context::default();
                theme.apply(&ctx);
                let mut checkbox = |ui: &mut egui::Ui| {
                    ui.add_enabled(enabled, egui::Checkbox::without_text(&mut checked))
                };
                let mut center = egui::Pos2::ZERO;
                let _ = ctx.run_ui(Default::default(), |ui| center = checkbox(ui).rect.center());
                let mut input = egui::RawInput::default();
                if hovered {
                    input.events.push(egui::Event::PointerMoved(center));
                }
                let output = ctx.run_ui(input, |ui| {
                    assert_eq!(checkbox(ui).hovered(), hovered);
                });
                let icon_size = egui::Vec2::splat(ctx.global_style().spacing.icon_width);
                let border = output
                    .shapes
                    .iter()
                    .find_map(|shape| match &shape.shape {
                        egui::Shape::Rect(rect) if rect.rect.size() == icon_size => {
                            Some(rect.stroke)
                        }
                        _ => None,
                    })
                    .expect("checkbox outline");
                assert!(border.width >= 1.0, "missing checkbox border: {border:?}");
                if hovered {
                    assert_eq!(border.color, theme.accent);
                }
                for bg in [theme.surface, theme.panel] {
                    let contrast = (bg.blend(border.color).intensity() - bg.intensity()).abs();
                    assert!(
                        contrast >= if enabled { 0.30 } else { 0.15 },
                        "checkbox border {border:?} blends into {bg:?}"
                    );
                }
            }
        }
    }
}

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
