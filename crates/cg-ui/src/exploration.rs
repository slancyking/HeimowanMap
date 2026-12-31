//! Visual aids on the live map. Grid boundaries and tile centers use the
//! same projection as the terrain and navigation respectively.
use crate::theme::Theme;
use crate::view_model::{TrailView, UiAction, ViewModel};
use cg_core::chinese::ui_text;
use cg_core::Cell;
use eframe::egui::{self, pos2, vec2, Align2, Id, Pos2, Rect, RichText, Shape, Stroke, Vec2};

const SIGHT_RADIUS: f32 = 17.0;

fn sight_bounds(player: Cell, size: Vec2) -> Option<Rect> {
    let tile = pos2(player.east as f32, player.south as f32);
    if tile.x < 0.0 || tile.y < 0.0 || tile.x >= size.x || tile.y >= size.y {
        return None;
    }
    // The last visible tile is inclusive. Its outer edge is one unit farther.
    let extent = Vec2::splat(SIGHT_RADIUS);
    Some(Rect::from_min_max(
        (tile - extent).max(Pos2::ZERO),
        (tile + extent + Vec2::splat(1.0)).min(size.to_pos2()),
    ))
}

pub(crate) fn paint_sight(
    painter: &egui::Painter,
    player: Cell,
    size: Vec2,
    project: impl Fn(f32, f32) -> Pos2,
    theme: &Theme,
) {
    let Some(bounds) = sight_bounds(player, size) else {
        return;
    };
    let corners = [
        bounds.left_top(),
        bounds.right_top(),
        bounds.right_bottom(),
        bounds.left_bottom(),
        bounds.left_top(),
    ]
    .map(|p| project(p.x, p.y));
    // Scale short dashes down on large maps. Keep the center transparent.
    let dash = (corners[0]
        .distance(corners[1])
        .min(corners[1].distance(corners[2]))
        / 5.0)
        .clamp(2.0, 6.0);
    for stroke in [
        Stroke::new(3.1, theme.surface.gamma_multiply(0.88)),
        Stroke::new(1.55, theme.sight()),
    ] {
        painter.extend(Shape::dashed_line(&corners, stroke, dash, dash * 0.7));
    }
}

pub(crate) fn paint_trail(
    painter: &egui::Painter,
    trail: &TrailView,
    project: impl Fn(Cell) -> Pos2,
    theme: &Theme,
) {
    if trail.hidden || trail.segments.is_empty() {
        return;
    }
    let clip = painter.clip_rect().expand(2.0);
    let mut points = Vec::new();
    let mut last = None;
    let mut direction = None;
    let stroke = Stroke::new(2.25, theme.trail());
    // Batch connected edges and remove intermediate points on straight runs.
    for &[from, to] in trail.segments.iter() {
        let a = project(from);
        let b = project(to);
        if !clip.intersects(Rect::from_two_pos(a, b)) {
            continue;
        }
        let delta = (to.east - from.east, to.south - from.south);
        if last != Some(from) {
            if !points.is_empty() {
                painter.add(Shape::line(std::mem::take(&mut points), stroke));
            }
            points.push(a);
        } else if direction == Some(delta) {
            points.pop();
        }
        points.push(b);
        direction = Some(delta);
        last = Some(to);
    }
    if !points.is_empty() {
        painter.add(Shape::line(points, stroke));
    }
}

#[derive(Default)]
pub(crate) struct TrailPanel {
    pub open: bool,
    confirming: bool,
}

impl TrailPanel {
    pub fn close(&mut self) {
        *self = Self::default();
    }

    pub fn show(
        &mut self,
        ctx: &egui::Context,
        canvas: Rect,
        dock: Rect,
        view: &ViewModel,
        theme: &Theme,
        actions: &mut Vec<UiAction>,
    ) -> Rect {
        let trail = &view.trail;
        let t = |label: &str| ui_text(label, view.chinese_script);
        let area = egui::Area::new(Id::new("walk-trail-panel"))
            .order(egui::Order::Foreground)
            .pivot(Align2::CENTER_BOTTOM)
            .fixed_pos(pos2(canvas.center().x, dock.top() - 6.0))
            .constrain_to(canvas)
            .movable(false)
            .show(ctx, |ui| {
                egui::Frame::new()
                    .fill(theme.surface)
                    .stroke(Stroke::new(1.0, theme.divider()))
                    .corner_radius(10.0)
                    .inner_margin(10.0)
                    .show(ui, |ui| {
                        let width = (canvas.width() - 40.0).min(218.0);
                        ui.set_width(width);
                        let button_size = vec2((width - 6.0) / 2.0, 24.0);
                        ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                        ui.spacing_mut().button_padding = vec2(8.0, 4.0);
                        ui.horizontal(|ui| {
                            let state = if trail.recording {
                                "记录中"
                            } else {
                                "已暂停"
                            };
                            ui.label(RichText::new(t(state)).strong().color(theme.trail()));
                            ui.label(t(&format!("本图 {} 步", trail.steps)));
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if ui.small_button("×").on_hover_text(t("收起面板")).clicked()
                                    {
                                        self.close();
                                    }
                                },
                            );
                        });
                        if self.confirming {
                            ui.label(t("只清空本图，保留其他地图的轨迹。"));
                            ui.horizontal(|ui| {
                                if ui
                                    .add_sized(button_size, egui::Button::new(t("取消")))
                                    .clicked()
                                {
                                    self.confirming = false;
                                }
                                if ui
                                    .add_sized(
                                        button_size,
                                        egui::Button::new(
                                            RichText::new(t("确认清空")).color(theme.route_unknown),
                                        ),
                                    )
                                    .clicked()
                                {
                                    actions.push(UiAction::ClearCurrentTrail);
                                    self.close();
                                }
                            });
                        } else {
                            ui.horizontal(|ui| {
                                let mut visible = !trail.hidden;
                                if ui
                                    .checkbox(&mut visible, t("显示轨迹"))
                                    .on_hover_text(t("隐藏不影响记录"))
                                    .changed()
                                {
                                    actions.push(UiAction::SetTrailVisible(visible));
                                }
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        ui.label(
                                            RichText::new(t(&format!(
                                                "已记录 {} 张图",
                                                trail.map_count
                                            )))
                                            .size(12.0)
                                            .color(theme.muted),
                                        );
                                    },
                                );
                            });
                            ui.horizontal(|ui| {
                                let label = if trail.recording {
                                    "暂停记录"
                                } else {
                                    "继续记录"
                                };
                                if ui
                                    .add_sized(button_size, egui::Button::new(t(label)))
                                    .clicked()
                                {
                                    actions.push(UiAction::SetTrailRecording(!trail.recording));
                                }
                                if ui
                                    .add_enabled(
                                        trail.steps > 0,
                                        egui::Button::new(t("清空本图")).min_size(button_size),
                                    )
                                    .clicked()
                                {
                                    self.confirming = true;
                                }
                            });
                        }
                    });
            });
        let rect = area.response.rect;
        if ctx.input(|input| {
            input.pointer.any_click()
                && input
                    .pointer
                    .interact_pos()
                    .is_some_and(|p| !rect.contains(p) && !dock.contains(p))
        }) {
            self.close();
        }
        rect
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trail_draws_disconnected_runs_without_joining_them_and_can_be_hidden() {
        let ctx = egui::Context::default();
        let trail = TrailView {
            segments: std::sync::Arc::new(vec![
                [Cell::new(1, 1), Cell::new(2, 1)],
                [Cell::new(2, 1), Cell::new(3, 1)],
                [Cell::new(9, 9), Cell::new(9, 8)],
            ]),
            ..Default::default()
        };
        let render = |hidden| {
            let mut view = trail.clone();
            view.hidden = hidden;
            ctx.run_ui(egui::RawInput::default(), |ui| {
                paint_trail(
                    ui.painter(),
                    &view,
                    |cell| pos2(cell.east as f32 * 10.0, cell.south as f32 * 10.0),
                    &Theme::light(),
                );
            })
            .shapes
            .into_iter()
            .filter_map(|item| match item.shape {
                Shape::Path(path) => Some(path.points),
                _ => None,
            })
            .collect::<Vec<_>>()
        };
        assert_eq!(
            render(false),
            [
                [pos2(10., 10.), pos2(30., 10.)],
                [pos2(90., 90.), pos2(90., 80.)],
            ]
        );
        assert!(render(true).is_empty());
    }

    #[test]
    fn sight_includes_the_seventeenth_tile_and_clips_at_each_map_edge() {
        let size = vec2(90., 80.);
        let center = sight_bounds(Cell::new(31, 51), size).unwrap();
        assert_eq!(center.min, pos2(14., 34.));
        assert_eq!(center.max, pos2(49., 69.));
        assert_eq!(center.size(), vec2(35., 35.));
        assert_eq!(
            sight_bounds(Cell::new(0, 0), size).unwrap().max,
            pos2(18., 18.)
        );
        assert_eq!(
            sight_bounds(Cell::new(89, 79), size).unwrap().min,
            pos2(72., 62.)
        );
        assert_eq!(
            sight_bounds(Cell::new(5, 2), vec2(8., 6.)).unwrap().size(),
            vec2(8., 6.)
        );
        assert!(sight_bounds(Cell::new(90, 1), size).is_none());
    }
}
