use crate::theme::Theme;
use crate::view_model::{NpcFinderView, NpcFinderViewState, UiAction};
use cg_core::chinese::{ui_text, ChineseScript, NpcNameQuery};
use eframe::egui::{
    self, pos2, Align2, Color32, Context, Id, Key, Painter, Pos2, Rect, RichText, Stroke,
};
use std::time::Duration;

const CANDIDATE_LIMIT: usize = 5;

#[derive(Default)]
pub struct NpcFinderUi {
    pub open: bool,
    pub input: String,
    exact: bool,
    pub confirming: bool,
    pub error: Option<String>,
    focus_pending: bool,
}

impl NpcFinderUi {
    pub fn open(&mut self, finder: &NpcFinderView) {
        self.open = true;
        self.input = finder.target_name().unwrap_or_default().to_owned();
        self.exact = finder.exact;
        self.edit();
    }

    fn edit(&mut self) {
        self.confirming = false;
        self.error = None;
        self.focus_pending = true;
    }

    pub fn close(&mut self) {
        self.open = false;
        self.confirming = false;
        self.error = None;
    }

    /// Handles Escape before the global navigation shortcut can see it.
    pub fn escape(&mut self) -> bool {
        if !self.open {
            return false;
        }
        if self.confirming {
            self.edit();
        } else {
            self.close();
        }
        true
    }
}

pub fn candidate_names<'a>(names: &'a [String], query: &str, exact: bool) -> Vec<&'a str> {
    let query = NpcNameQuery::new(query, exact);
    let mut result = Vec::new();
    for name in names {
        if query.as_ref().is_some_and(|query| !query.matches(name)) {
            continue;
        }
        if result.contains(&name.as_str()) {
            continue;
        }
        result.push(name.as_str());
        if result.len() == CANDIDATE_LIMIT {
            break;
        }
    }
    result
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn show_search_popup(
    ctx: &Context,
    canvas: Rect,
    dock: Rect,
    state: &mut NpcFinderUi,
    finder: &NpcFinderView,
    script: ChineseScript,
    theme: &Theme,
    actions: &mut Vec<UiAction>,
) -> Rect {
    if !state.open {
        return Rect::NOTHING;
    }
    let popup_width = (canvas.width() - 16.0).clamp(220.0, 400.0);
    let area = egui::Area::new(Id::new("npc-finder-popup"))
        .order(egui::Order::Foreground)
        .pivot(Align2::CENTER_BOTTOM)
        .fixed_pos(pos2(canvas.center().x, dock.top() - 8.0))
        .constrain_to(canvas)
        .show(ctx, |ui| {
            egui::Frame::new()
                .fill(theme.surface)
                .stroke(Stroke::new(1.0, theme.accent.gamma_multiply(0.8)))
                .corner_radius(12.0)
                .shadow(egui::epaint::Shadow {
                    offset: [0, 3],
                    blur: 14,
                    spread: 0,
                    color: Color32::from_black_alpha(48),
                })
                .inner_margin(14.0)
                .show(ui, |ui| {
                    ui.set_width(popup_width - 28.0);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(ui_text("找NPC", script)).strong().size(16.0));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui
                                .small_button("×")
                                .on_hover_text(ui_text("关闭 Esc", script))
                                .clicked()
                            {
                                state.close();
                            }
                        });
                    });
                    if state.open {
                        if state.confirming {
                            confirm_content(ui, state, script, theme, actions);
                        } else {
                            input_content(ui, state, finder, script, theme, actions);
                        }
                    }
                });
        });
    let rect = area.response.rect;
    let clicked_outside = ctx.input(|input| {
        input.pointer.any_click()
            && input
                .pointer
                .interact_pos()
                .is_some_and(|pointer| !rect.contains(pointer) && !dock.contains(pointer))
    });
    if clicked_outside {
        state.close();
    }
    rect
}

fn input_content(
    ui: &mut egui::Ui,
    state: &mut NpcFinderUi,
    finder: &NpcFinderView,
    script: ChineseScript,
    theme: &Theme,
    actions: &mut Vec<UiAction>,
) {
    ui.horizontal_wrapped(|ui| {
        ui.checkbox(&mut state.exact, ui_text("完整匹配", script));
        let hint = if state.exact {
            "只找名称完全相同的 NPC"
        } else {
            "名称中包含关键词即可"
        };
        ui.label(
            RichText::new(ui_text(hint, script))
                .small()
                .color(theme.muted),
        );
    });
    ui.add_space(4.0);
    let response = ui.add(
        egui::TextEdit::singleline(&mut state.input)
            .id_salt("npc-finder-name")
            .return_key(None)
            .hint_text(ui_text(
                if state.exact {
                    "例如：仓库管理员"
                } else {
                    "例如：仓库"
                },
                script,
            ))
            .desired_width(f32::INFINITY)
            .vertical_align(egui::Align::Center),
    );
    let enter = crate::popup_input_entered(&response, &mut state.focus_pending);
    if let Some(error) = state.error.as_deref() {
        ui.colored_label(ui.visuals().error_fg_color, ui_text(error, script));
    }

    let candidates = candidate_names(&finder.available_names, &state.input, state.exact);
    if !candidates.is_empty() {
        ui.label(
            RichText::new(ui_text("当前附近", script))
                .small()
                .color(theme.muted),
        );
        ui.horizontal_wrapped(|ui| {
            for name in candidates {
                if ui.small_button(format!("● {name}")).clicked() {
                    state.input = name.to_owned();
                    state.confirming = true;
                    state.error = None;
                }
            }
        });
    }

    let mut proceed = false;
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        let primary = ui.add(
            egui::Button::new(RichText::new(ui_text("继续", script)).color(Color32::WHITE))
                .fill(theme.accent),
        );
        proceed = primary.clicked();
        if ui.button(ui_text("关闭", script)).clicked() {
            state.close();
        }
        if finder.target_name().is_some() && ui.button(ui_text("停止寻找", script)).clicked() {
            actions.push(UiAction::StopNpcFinder);
            state.close();
        }
    });
    if state.open && (proceed || enter) {
        if state.input.trim().is_empty() {
            state.error = Some("请输入要寻找的 NPC 名称".to_owned());
        } else {
            state.error = None;
            state.confirming = true;
        }
    }
}

fn confirm_content(
    ui: &mut egui::Ui,
    state: &mut NpcFinderUi,
    script: ChineseScript,
    theme: &Theme,
    actions: &mut Vec<UiAction>,
) {
    let target_name = state.input.trim().to_owned();
    let question = if state.exact {
        "只寻找名称完全一致的 NPC？"
    } else {
        "寻找名称包含以下关键词的 NPC？"
    };
    ui.label(RichText::new(ui_text(question, script)).strong().size(17.0));
    ui.add_space(4.0);
    ui.label(
        RichText::new(&target_name)
            .strong()
            .size(18.0)
            .color(theme.accent),
    );
    ui.add_space(4.0);
    for rule in [
        "✓ 简体／繁体、全角／半角、前后空格视为相同",
        "✓ 多个 NPC 符合条件时，导航到最近的一个",
        "✓ 换图后继续寻找，直到你点击停止寻找",
        "✓ 每次进图首次找到时提醒并自动导航",
    ] {
        ui.label(
            RichText::new(ui_text(rule, script))
                .small()
                .color(theme.text.gamma_multiply(0.86)),
        );
    }
    ui.add_space(4.0);
    let enter = ui.input(|input| input.key_pressed(Key::Enter));
    let mut start = false;
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        let primary = ui.add(
            egui::Button::new(RichText::new(ui_text("开始寻找", script)).color(Color32::WHITE))
                .fill(theme.accent),
        );
        start = primary.clicked();
        if ui.button(ui_text("返回修改", script)).clicked() {
            state.edit();
        }
    });
    if start || enter {
        actions.push(UiAction::StartNpcFinder {
            name: target_name,
            exact: state.exact,
        });
        state.close();
    }
}

pub(crate) fn show_status_overlay(
    ctx: &Context,
    canvas: Rect,
    dock: Rect,
    finder: &NpcFinderView,
    theme: &Theme,
    script: ChineseScript,
    actions: &mut Vec<UiAction>,
) -> Rect {
    if !finder.overlays_map() {
        return Rect::NOTHING;
    }
    let area = egui::Area::new(Id::new("npc-finder-status"))
        .order(egui::Order::Foreground)
        .pivot(Align2::CENTER_BOTTOM)
        .fixed_pos(pos2(canvas.center().x, dock.top() - 8.0))
        .constrain_to(canvas)
        .show(ctx, |ui| match &finder.state {
            NpcFinderViewState::Hidden | NpcFinderViewState::Acknowledged { .. } => {}
            NpcFinderViewState::Searching {
                target_name,
                paused,
            } => {
                let raw = if *paused {
                    format!("◎ 等待地图恢复：{target_name}")
                } else if finder.exact {
                    format!("◎ 正在找：{target_name}（完整匹配）")
                } else {
                    format!("◎ 正在找：名称包含「{target_name}」")
                };
                egui::Frame::new()
                    .fill(theme.surface)
                    .stroke(Stroke::new(1.0, theme.accent.gamma_multiply(0.65)))
                    .corner_radius(18.0)
                    .inner_margin(egui::Margin::symmetric(12, 7))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(ui_text(&raw, script))
                                    .strong()
                                    .color(theme.text),
                            );
                            if ui
                                .small_button("×")
                                .on_hover_text(ui_text("停止寻找", script))
                                .clicked()
                            {
                                actions.push(UiAction::StopNpcFinder);
                            }
                        });
                    });
            }
            NpcFinderViewState::Found {
                matched_name,
                cell,
                matching_count,
                in_sight,
                map_available,
                map_paused,
                navigating,
                remaining_steps,
                direction,
                ..
            } => {
                found_content(
                    ui,
                    canvas,
                    matched_name,
                    *cell,
                    *matching_count,
                    *in_sight,
                    *map_available,
                    *map_paused,
                    *navigating,
                    *remaining_steps,
                    *direction,
                    finder.sound_enabled,
                    theme,
                    script,
                    actions,
                );
            }
        });
    area.response.rect
}

#[allow(clippy::too_many_arguments)]
fn found_content(
    ui: &mut egui::Ui,
    canvas: Rect,
    matched_name: &str,
    cell: cg_core::Cell,
    matching_count: usize,
    in_sight: bool,
    map_available: bool,
    map_paused: bool,
    navigating: bool,
    remaining_steps: Option<usize>,
    direction: Option<&str>,
    sound_enabled: bool,
    theme: &Theme,
    script: ChineseScript,
    actions: &mut Vec<UiAction>,
) {
    let width = (canvas.width() - 16.0).clamp(220.0, 520.0);
    let fill = if theme.dark {
        Color32::from_rgb(48, 42, 25)
    } else {
        Color32::from_rgb(255, 247, 222)
    };
    egui::Frame::new()
        .fill(fill)
        .stroke(Stroke::new(1.5, theme.selection))
        .corner_radius(11.0)
        .inner_margin(egui::Margin::symmetric(12, 9))
        .show(ui, |ui| {
            ui.set_max_width(width - 24.0);
            let title_raw = if map_available && !in_sight {
                format!("「{matched_name}」已离开视野")
            } else if navigating {
                format!("已找到并开始导航：{matched_name}")
            } else {
                format!("刚才发现「{matched_name}」")
            };
            let subtitle_raw = if map_paused {
                format!("东 {}，南 {} · 等待地图恢复", cell.east, cell.south)
            } else if !map_available {
                format!(
                    "最后位置：东 {}，南 {} · 已离开发现它的地图",
                    cell.east, cell.south
                )
            } else if navigating {
                format!(
                    "东 {}，南 {} · 还差 {} 步 {}",
                    cell.east,
                    cell.south,
                    remaining_steps.unwrap_or(0),
                    direction.unwrap_or("")
                )
            } else {
                format!("东 {}，南 {} · 当前未导航", cell.east, cell.south)
            };
            let subtitle_raw = if map_available && !in_sight {
                format!("最后位置：{subtitle_raw}")
            } else if matching_count > 1 {
                format!("{subtitle_raw} · 匹配 {matching_count} 个")
            } else {
                subtitle_raw
            };
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(if sound_enabled { "♪" } else { "●" })
                        .size(24.0)
                        .color(theme.selection),
                );
                ui.vertical(|ui| {
                    ui.label(
                        RichText::new(ui_text(&title_raw, script))
                            .strong()
                            .color(theme.text),
                    );
                    ui.label(
                        RichText::new(ui_text(&subtitle_raw, script))
                            .small()
                            .color(theme.text.gamma_multiply(0.82)),
                    );
                });
            });
            ui.add_space(2.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button(ui_text("知道了", script)).clicked() {
                    actions.push(UiAction::DismissNpcFinder);
                }
                if ui.button(ui_text("停止寻找", script)).clicked() {
                    actions.push(UiAction::StopNpcFinder);
                }
                if map_available
                    && !navigating
                    && ui
                        .add(
                            egui::Button::new(
                                RichText::new(ui_text("重新导航", script))
                                    .color(Color32::from_rgb(35, 28, 12)),
                            )
                            .fill(theme.selection),
                        )
                        .clicked()
                {
                    actions.push(UiAction::NavigateNpcFinder);
                }
            });
        });
}

pub(crate) fn paint_found_target(
    painter: &Painter,
    center: Pos2,
    elapsed: Duration,
    color: Color32,
) {
    let phase = (elapsed.as_secs_f32() % 1.0).min(1.0);
    let radius = 11.0 + phase * 12.0;
    let alpha = (220.0 * (1.0 - phase) + 35.0) as u8;
    painter.circle_stroke(
        center,
        radius,
        Stroke::new(
            3.0,
            Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), alpha),
        ),
    );
    painter.circle_stroke(center, 9.0, Stroke::new(1.5, color));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nearby_candidates_follow_normalized_matching_rules() {
        let names = vec!["倉庫管理員".to_owned(), "仓库管理员助手".to_owned()];
        assert_eq!(
            candidate_names(&names, " 库管 ", false),
            vec!["倉庫管理員", "仓库管理员助手"]
        );
        assert_eq!(
            candidate_names(&names, "仓库管理员", true),
            vec!["倉庫管理員"]
        );
    }

    #[test]
    fn nearby_candidates_are_filtered_in_order_deduplicated_and_capped() {
        let names = vec![
            "仓库管理员".to_owned(),
            "仓库管理员助手".to_owned(),
            "医师".to_owned(),
            "仓库管理员".to_owned(),
            "仓管".to_owned(),
            "仓库协调员".to_owned(),
            "仓库记录员".to_owned(),
            "仓库看守".to_owned(),
        ];
        assert_eq!(
            candidate_names(&names, "仓库", false),
            vec![
                "仓库管理员",
                "仓库管理员助手",
                "仓库协调员",
                "仓库记录员",
                "仓库看守",
            ]
        );
        assert_eq!(
            candidate_names(&names, "", false),
            vec!["仓库管理员", "仓库管理员助手", "医师", "仓管", "仓库协调员",]
        );
    }
}
