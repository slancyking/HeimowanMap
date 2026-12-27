use crate::theme::Theme;
use crate::view_model::{ConnectionStatus, ShareConfig, UiAction, ViewModel};
use cg_core::chinese::ui_text;
use eframe::egui::{self, RichText};

#[derive(Default)]
pub(crate) struct OnlinePanel {
    draft: Option<ShareConfig>,
}

impl OnlinePanel {
    pub fn show(&mut self, ui: &mut egui::Ui, view: &ViewModel, actions: &mut Vec<UiAction>) {
        let t = |text: &str| ui_text(text, view.chinese_script);
        let state = &view.sharing;
        let draft = self.draft.get_or_insert_with(|| ShareConfig {
            endpoint: state.endpoint.clone(),
            ..Default::default()
        });
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(t("联机迷宫探索")).size(20.0).strong());
            if state.enabled {
                if ui.button(t("关闭共享")).clicked() {
                    actions.push(UiAction::SetSharing(None));
                }
            } else if ui.button(t("开启共享")).clicked() {
                let mut config = draft.clone();
                if !state.server.is_empty() && !config.fallback_line.trim().is_empty() {
                    config.fallback_line =
                        format!("{} {}", state.server, config.fallback_line.trim());
                }
                actions.push(UiAction::SetSharing(Some(config)));
            }
        });
        let theme = Theme::for_dark_mode(view.dark_mode);
        if state.enabled {
            ui.colored_label(
                if state.connected {
                    theme.clue
                } else {
                    theme.text
                },
                t(&state.status),
            );
            ui.small(t(
                "读取迷宫时共享已探索区域、楼梯和跳转点，并发送角色名统计贡献。",
            ));
        } else {
            if !state.status.is_empty() && state.status != "已关闭" {
                ui.colored_label(ui.visuals().error_fg_color, t(&state.status));
            }
            ui.small(t("已关闭共享。只显示本机地图，不上传或接收迷宫数据。"));
        }
        egui::CollapsingHeader::new(t("服务地址与共享说明"))
            .id_salt("online-exploration")
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    for (name, color) in [
                        ("本机道路", theme.walkable),
                        ("共享道路", theme.shared_road()),
                        ("共享墙体", theme.shared_wall()),
                        ("共享出口", theme.shared_stair()),
                    ] {
                        let (r, _) =
                            ui.allocate_exact_size(egui::vec2(12.0, 12.0), egui::Sense::hover());
                        ui.painter().rect_filled(r, 2.0, color);
                        ui.small(t(name));
                    }
                });
                let blue = view.active_client == cg_core::ClientKind::BlueCg;
                let can_fill = state.line.is_empty()
                    && (!blue || state.server.is_empty())
                    && matches!(view.connection, ConnectionStatus::Online);
                if !state.line.is_empty() {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(t(&format!("区服 {} · 线路 {}", state.server, state.line)));
                        if blue {
                            ui.small(t("全线共享"));
                        }
                    });
                } else if blue && !state.server.is_empty() {
                    ui.label(t(&format!("区服 {} · 全线共享", state.server)));
                } else if !state.server.is_empty() {
                    ui.label(t(&format!("区服 {} · 正在识别线路", state.server)));
                } else {
                    ui.label(t("等待自动识别区服和线路"));
                }
                ui.label(t("服务地址"));
                if state.enabled {
                    ui.add(egui::Label::new(&state.endpoint).wrap());
                    draft.fallback_line.clear();
                } else {
                    ui.add(
                        egui::TextEdit::singleline(&mut draft.endpoint)
                            .desired_width(f32::INFINITY)
                            .hint_text("wss://map.example.com/v1/maze/sync"),
                    );
                    if can_fill {
                        let hint = if state.server.is_empty() {
                            "未识别时可补填完整线路，如 露比 I"
                        } else {
                            "未识别时可补填线路编号，如 I"
                        };
                        ui.add(
                            egui::TextEdit::singleline(&mut draft.fallback_line)
                                .desired_width(f32::INFINITY)
                                .hint_text(t(hint)),
                        );
                    } else {
                        draft.fallback_line.clear();
                    }
                }
                let scope = if blue {
                    "同区服全线共享，地图匹配后可沿共享道路规划路线。"
                } else {
                    "同区服同线路共享，地图匹配后可沿共享道路规划路线。"
                };
                ui.small(t(scope));
                ui.small(t("关闭后会移除共享区域，改用本机地图规划路线。"));
                ui.small(t(
                    "地图缓存 8 小时。角色名和首次共享的格数会长期保留，用于贡献排行。",
                ));
            });
        ui.separator();
    }
}
