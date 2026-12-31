//! Original desktop interface for the map helper.

pub mod app;
mod exploration;
pub mod icon_cache;
pub mod map_view;
pub mod npc_finder_ui;
mod online_panel;
pub mod task_panel;
pub mod theme;
pub mod view_model;

/// Set the flag on opening or returning to the editor, never on repaint.
fn focus_input_once(response: &eframe::egui::Response, focus_pending: &mut bool) {
    if std::mem::take(focus_pending) && !response.has_focus() {
        #[expect(
            clippy::disallowed_methods,
            reason = "Only request focus once per opening"
        )]
        response.request_focus();
    }
}

/// For single-line popups with `return_key(None)`: Enter may belong to the
/// input method. Keep focus while committing a candidate or correcting input.
fn popup_input_entered(response: &eframe::egui::Response, focus_pending: &mut bool) -> bool {
    use eframe::egui::{Event, Key};
    focus_input_once(response, focus_pending);
    response.has_focus()
        && response.ctx.input(|input| {
            input.key_pressed(Key::Enter)
                && !input
                    .events
                    .iter()
                    .any(|event| matches!(event, Event::Ime(_)))
        })
}
