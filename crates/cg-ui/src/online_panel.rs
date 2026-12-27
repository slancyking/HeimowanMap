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
        });
        ui.small(t("开启后，与同区服、同线路、同一轮迷宫的玩家共享已探索的地形、楼梯和跳转点。仅本次运行有效。"));
        ui.small(t("服务端接收区服、线路和地图标识，地图缓存 8 小时。角色名和首次共享的格数会长期保留，用于贡献排行。"));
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
