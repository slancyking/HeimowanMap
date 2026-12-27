use eframe::egui::{self, Color32};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Theme {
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

impl Theme {
    pub fn shared_road(&self) -> Color32 {
        if self.dark {
            Color32::from_rgb(73, 184, 175)
        } else {
            Color32::from_rgb(126, 222, 210)
        }
    }

    pub fn shared_wall(&self) -> Color32 {
        if self.dark {
            Color32::from_rgb(17, 85, 91)
        } else {
            Color32::from_rgb(23, 105, 113)
        }
    }

    pub fn shared_stair(&self) -> Color32 {
        Color32::from_rgb(18, 245, 215)
    }

    pub const fn light() -> Self {
        Self {
            walkable: Color32::from_rgb(232, 237, 242),
            wall: Color32::from_rgb(63, 70, 82),
            wall_interior: Color32::from_rgb(22, 26, 34),
            unexplored: Color32::from_rgb(104, 113, 126),
            teleport: Color32::from_rgb(181, 61, 160),
            npc: Color32::from_rgb(0, 151, 190),
            clue: Color32::from_rgb(37, 150, 87),
            route: Color32::from_rgb(34, 103, 220),
            route_unknown: Color32::from_rgb(224, 55, 55),
            selection: Color32::from_rgb(242, 161, 25),
            accent: Color32::from_rgb(39, 111, 235),
            surface: Color32::from_rgb(252, 253, 255),
            panel: Color32::from_rgb(242, 245, 249),
            text: Color32::from_rgb(28, 35, 45),
            muted: Color32::from_rgb(99, 110, 125),
            dark: false,
        }
    }

    pub const fn dark() -> Self {
        Self {
            walkable: Color32::from_rgb(176, 188, 202),
            wall: Color32::from_rgb(42, 48, 59),
            wall_interior: Color32::from_rgb(8, 11, 17),
            unexplored: Color32::from_rgb(78, 86, 101),
            teleport: Color32::from_rgb(238, 110, 216),
            npc: Color32::from_rgb(48, 203, 229),
            clue: Color32::from_rgb(76, 195, 123),
            route: Color32::from_rgb(96, 157, 255),
            route_unknown: Color32::from_rgb(255, 91, 91),
            selection: Color32::from_rgb(255, 191, 74),
            accent: Color32::from_rgb(101, 159, 255),
            surface: Color32::from_rgb(25, 30, 39),
            panel: Color32::from_rgb(18, 22, 30),
            text: Color32::from_rgb(235, 239, 245),
            muted: Color32::from_rgb(151, 162, 180),
            dark: true,
        }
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
        visuals.panel_fill = self.panel;
        visuals.window_fill = self.surface;
        visuals.faint_bg_color = self.panel;
        visuals.override_text_color = Some(self.text);
        visuals.selection.bg_fill = self.accent.gamma_multiply(0.35);
        visuals.selection.stroke.color = self.accent;
        visuals.widgets.noninteractive.bg_stroke.color = self.muted.gamma_multiply(0.35);
        visuals.widgets.inactive.bg_fill = self.surface;
        // Checkboxes can sit on the same surface as their fill, even without a label.
        visuals.widgets.inactive.bg_stroke = egui::Stroke::new(1.0, self.muted.gamma_multiply(0.8));
        visuals.widgets.hovered.bg_fill = self.accent.gamma_multiply(0.18);
        visuals.widgets.hovered.bg_stroke = egui::Stroke::new(1.0, self.accent);
        visuals.widgets.active.bg_fill = self.accent.gamma_multiply(0.28);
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
