use eframe::egui::{self, Color32};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Theme {
    // Preserve the same luminance order across themes: road > wall > wall interior.
    pub walkable: Color32,
    pub wall: Color32,
    pub wall_interior: Color32,
    pub unexplored: Color32,
    pub teleport: Color32,
    pub npc: Color32,
    pub clue: Color32,
    pub route: Color32,
    pub route_unknown: Color32,
    pub selection: Color32,
    pub accent: Color32,
    pub surface: Color32,
    pub panel: Color32,
    pub text: Color32,
    pub muted: Color32,
    pub dark: bool,
}

/// Keep pale roads visible in the legend, even on white panels.
pub(crate) fn legend_swatch(ui: &mut egui::Ui, size: f32, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(egui::Vec2::splat(size), egui::Sense::hover());
    let outline = ui.visuals().text_color().gamma_multiply(0.36);
    ui.painter().rect(
        rect,
        2.0,
        color,
        egui::Stroke::new(1.0, outline),
        egui::StrokeKind::Inside,
    );
}

impl Theme {
    pub(crate) fn trail(&self) -> Color32 {
        if self.dark {
            Color32::from_rgb(255, 153, 213)
        } else {
            Color32::from_rgb(166, 33, 118)
        }
    }

    pub(crate) fn sight(&self) -> Color32 {
        if self.dark {
            Color32::from_rgb(255, 225, 121)
        } else {
            Color32::from_rgb(154, 87, 0)
        }
    }

    pub fn map_border(&self) -> Color32 {
        if self.dark {
            self.muted
        } else {
            self.text
        }
    }

    pub fn shared_road(&self) -> Color32 {
        if self.dark {
            Color32::from_rgb(47, 123, 118)
        } else {
            Color32::from_rgb(175, 247, 235)
        }
    }

    pub fn shared_wall(&self) -> Color32 {
        if self.dark {
            Color32::from_rgb(11, 57, 63)
        } else {
            Color32::from_rgb(56, 125, 135)
        }
    }

    pub fn shared_stair(&self) -> Color32 {
        Color32::from_rgb(18, 245, 215)
    }

    pub const fn light() -> Self {
        Self {
            walkable: Color32::from_rgb(244, 249, 255),
            wall: Color32::from_rgb(164, 183, 204),
            wall_interior: Color32::from_rgb(126, 148, 172),
            unexplored: Color32::from_rgb(102, 114, 141),
            teleport: Color32::from_rgb(125, 72, 196),
            npc: Color32::from_rgb(0, 120, 128),
            clue: Color32::from_rgb(8, 122, 82),
            route: Color32::from_rgb(20, 92, 228),
            route_unknown: Color32::from_rgb(195, 47, 64),
            selection: Color32::from_rgb(170, 87, 4),
            accent: Color32::from_rgb(24, 92, 196),
            surface: Color32::WHITE,
            panel: Color32::from_rgb(240, 244, 249),
            text: Color32::from_rgb(29, 44, 66),
            muted: Color32::from_rgb(87, 106, 132),
            dark: false,
        }
    }

    pub const fn dark() -> Self {
        Self {
            walkable: Color32::from_rgb(88, 114, 140),
            wall: Color32::from_rgb(35, 52, 71),
            wall_interior: Color32::from_rgb(13, 22, 35),
            unexplored: Color32::from_rgb(46, 58, 84),
            teleport: Color32::from_rgb(201, 161, 255),
            npc: Color32::from_rgb(60, 218, 203),
            clue: Color32::from_rgb(96, 212, 151),
            route: Color32::from_rgb(113, 216, 255),
            route_unknown: Color32::from_rgb(255, 184, 184),
            selection: Color32::from_rgb(255, 191, 93),
            accent: Color32::from_rgb(127, 184, 255),
            surface: Color32::from_rgb(22, 33, 49),
            panel: Color32::from_rgb(31, 45, 65),
            text: Color32::from_rgb(231, 239, 250),
            muted: Color32::from_rgb(161, 179, 203),
            dark: true,
        }
    }

    pub fn divider(&self) -> Color32 {
        self.surface.blend(self.muted.gamma_multiply(0.20))
    }

    // Keep button borders quiet in toolbars while retaining visible checkbox
    // outlines in forms and dialogs.
    pub(crate) fn toolbar(&self, ui: &mut egui::Ui) {
        let widgets = &mut ui.visuals_mut().widgets;
        widgets.inactive.bg_stroke = egui::Stroke::NONE;
        widgets.hovered.bg_stroke = egui::Stroke::new(1.5, self.accent);
        widgets.active.bg_stroke = egui::Stroke::NONE;
        ui.spacing_mut().button_padding = egui::vec2(10.0, 6.0);
    }

    pub fn for_dark_mode(dark: bool) -> Self {
        if dark {
            Self::dark()
        } else {
            Self::light()
        }
    }

    pub fn apply(&self, ctx: &egui::Context) {
        let mut visuals = if self.dark {
            egui::Visuals::dark()
        } else {
            egui::Visuals::light()
        };
        visuals.interact_cursor = Some(egui::CursorIcon::PointingHand);
        visuals.panel_fill = self.panel;
        visuals.window_fill = self.surface;
        visuals.faint_bg_color = self.panel;
        visuals.override_text_color = Some(self.text);
        visuals.extreme_bg_color = self.panel;
        visuals.window_stroke = egui::Stroke::new(1.0, self.divider());
        visuals.selection.bg_fill =
            self.surface.blend(
                self.accent
                    .gamma_multiply(if self.dark { 0.22 } else { 0.12 }),
            );
        visuals.selection.stroke.color = self.accent;
        visuals.widgets.noninteractive.bg_stroke.color = self.divider();
        visuals.widgets.noninteractive.fg_stroke.color = self.text;
        visuals.widgets.inactive.weak_bg_fill = self.panel;
        visuals.widgets.inactive.fg_stroke.color = self.text;
        visuals.widgets.hovered.weak_bg_fill = self.surface.blend(self.accent.gamma_multiply(0.10));
        visuals.widgets.active.weak_bg_fill = visuals.selection.bg_fill;
        for widget in [
            &mut visuals.widgets.inactive,
            &mut visuals.widgets.hovered,
            &mut visuals.widgets.active,
            &mut visuals.widgets.open,
        ] {
            widget.corner_radius = egui::CornerRadius::same(7);
            widget.expansion = 0.0;
        }
        visuals.widgets.inactive.bg_fill = self.surface;
        // Checkboxes can sit on the same surface as their fill, even without a label.
        visuals.widgets.inactive.bg_stroke = egui::Stroke::new(1.0, self.muted.gamma_multiply(0.8));
        visuals.widgets.hovered.bg_fill = visuals.widgets.hovered.weak_bg_fill;
        visuals.widgets.hovered.bg_stroke = egui::Stroke::new(1.0, self.accent);
        visuals.widgets.active.bg_fill = visuals.selection.bg_fill;
        visuals.widgets.active.bg_stroke = egui::Stroke::new(1.0, self.accent);
        visuals.window_corner_radius = egui::CornerRadius::same(12);
        ctx.set_theme(if self.dark {
            egui::ThemePreference::Dark
        } else {
            egui::ThemePreference::Light
        });
        ctx.set_visuals(visuals);
        ctx.all_styles_mut(|style| {
            style.spacing.item_spacing = egui::vec2(8.0, 8.0);
            style.spacing.button_padding = egui::vec2(12.0, 7.0);
        });
    }
}
