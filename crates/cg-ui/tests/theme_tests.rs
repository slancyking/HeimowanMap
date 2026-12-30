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

fn contrast(a: egui::Color32, b: egui::Color32) -> f32 {
    let luminance = |c: egui::Color32| {
        let [r, g, b, _] = egui::Rgba::from(c).to_array();
        0.2126 * r + 0.7152 * g + 0.0722 * b
    };
    let (x, y) = (luminance(a), luminance(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

#[test]
fn roads_stay_lighter_than_walls_in_both_themes() {
    for theme in [Theme::light(), Theme::dark()] {
        assert!(theme.wall.intensity() > theme.wall_interior.intensity());
        assert!(contrast(theme.wall, theme.wall_interior) >= 1.3);
        let min_contrast = if theme.dark { 2.5 } else { 1.6 };
        // Local and shared cells may be adjacent on the same map.
        for road in [theme.walkable, theme.shared_road()] {
            for blocked in [theme.wall, theme.wall_interior, theme.shared_wall()] {
                assert!(
                    road.intensity() > blocked.intensity(),
                    "{road:?} vs {blocked:?}"
                );
                assert!(
                    contrast(road, blocked) >= min_contrast,
                    "{road:?} vs {blocked:?}"
                );
            }
            assert!(road.intensity() > theme.unexplored.intensity());
            assert!(contrast(road, theme.unexplored) >= 1.6);
        }
    }
}

#[test]
fn map_border_contrasts_with_the_canvas_in_both_themes() {
    for theme in [Theme::light(), Theme::dark()] {
        assert!(contrast(theme.map_border(), theme.wall_interior) >= 3.0);
    }
}

#[test]
fn navigation_lines_contrast_with_roads_and_the_route_summary() {
    for theme in [Theme::light(), Theme::dark()] {
        for path in [theme.route, theme.route_unknown] {
            for bg in [theme.walkable, theme.shared_road(), theme.surface] {
                assert!(contrast(path, bg) >= 3.0, "{path:?} on {bg:?}");
            }
        }
    }
}

#[test]
fn primary_and_secondary_text_are_readable_on_panels_and_toolbars() {
    for theme in [Theme::light(), Theme::dark()] {
        for fg in [
            theme.text,
            theme.muted,
            theme.accent,
            theme.route_unknown,
            theme.npc,
            theme.teleport,
            theme.clue,
            theme.selection,
        ] {
            for bg in [theme.surface, theme.panel] {
                assert!(contrast(fg, bg) >= 4.5, "{fg:?} on {bg:?}");
            }
        }
    }
}
