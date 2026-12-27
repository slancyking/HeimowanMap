use crate::theme::Theme;
use crate::view_model::{ConnectionStatus, ShareConfig, ShareMode, UiAction, ViewModel};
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
        let title = if state.enabled {
            "联机探索 · 已开启"
        } else {
            "联机探索"
        };
        egui::CollapsingHeader::new(RichText::new(t(title)).strong())
            .id_salt("online-exploration")
            .show(ui, |ui| self.controls(ui, view, actions));
        ui.separator();
    }

    fn controls(&mut self, ui: &mut egui::Ui, view: &ViewModel, actions: &mut Vec<UiAction>) {
        let t = |text: &str| ui_text(text, view.chinese_script);
        let state = &view.sharing;
        let theme = Theme::for_dark_mode(view.dark_mode);
        let draft = self.draft.get_or_insert_with(|| ShareConfig {
            endpoint: state.endpoint.clone(),
            ..Default::default()
        });
        ui.horizontal_wrapped(|ui| {
            for (name, color) in [
                ("本机道路", theme.walkable),
                ("共享道路", theme.shared_road()),
                ("共享墙体", theme.shared_wall()),
                ("共享出口", theme.shared_stair()),
            ] {
                let (r, _) = ui.allocate_exact_size(egui::vec2(12.0, 12.0), egui::Sense::hover());
                ui.painter().rect_filled(r, 2.0, color);
                ui.small(t(name));
            }
        });
        let can_fill = state.line.is_empty() && matches!(view.connection, ConnectionStatus::Online);
        if !state.line.is_empty() {
            ui.label(t(&format!("区服 {} · 线路 {}", state.server, state.line)));
        } else if !state.server.is_empty() {
            ui.label(t(&format!("区服 {} · 正在识别线路", state.server)));
        } else {
            ui.label(t("等待自动识别区服和线路"));
        }
        ui.add_enabled_ui(!state.enabled, |ui| {
            ui.label(t("服务地址"));
            ui.add(
                egui::TextEdit::singleline(&mut draft.endpoint)
                    .desired_width(f32::INFINITY)
                    .hint_text("wss://map.example.com/v1/maze/sync"),
            );
            if can_fill && !state.enabled {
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
            ui.horizontal_wrapped(|ui| {
                for (value, label) in [
                    (ShareMode::Public, "公共频道"),
                    (ShareMode::Create, "创建房间"),
                    (ShareMode::Join, "加入房间"),
                ] {
                    ui.selectable_value(&mut draft.mode, value, t(label));
                }
            });
            if draft.mode == ShareMode::Join {
                ui.add(
                    egui::TextEdit::singleline(&mut draft.invitation)
                        .desired_width(f32::INFINITY)
                        .hint_text(t("粘贴房间邀请码")),
                );
            }
        });
        if let Some(code) = &state.invitation {
            ui.horizontal_wrapped(|ui| {
                if ui.button(t("复制邀请码")).clicked() {
                    ui.ctx().copy_text(code.clone());
                }
                ui.monospace(code);
            });
        }
        ui.small(t(
            "开启后向所填服务发送区服、线路、地图标识、已探索地形、楼梯和跳转点。仅本次运行有效。",
        ));
        ui.small(t(match draft.mode {
            ShareMode::Public => "公共频道会与同区服、同线路且迷宫匹配的玩家共享。",
            ShareMode::Create => "进入迷宫后可复制邀请码。换图后请将新码发给队友。",
            ShareMode::Join => "邀请码仅限当前地图，需与房主在同一区服、同一线路。",
        }));
        ui.horizontal_wrapped(|ui| {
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
            let color = if state.connected {
                theme.clue
            } else {
                theme.text
            };
            ui.colored_label(color, t(&state.status));
        });
    }
}
