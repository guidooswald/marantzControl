use eframe::egui::{self, Color32, CornerRadius, Margin, Stroke, Visuals};

use crate::config::ThemeKind;

#[derive(Debug, Clone, Copy)]
pub struct HardwarePalette {
    pub is_dark: bool,
    pub chassis_bg: Color32,
    pub deck_panel: Color32,
    pub inset_well: Color32,
    pub control_face: Color32,
    pub control_hover: Color32,
    pub border_hairline: Color32,
    pub border_subtle: Color32,
    pub accent_brass: Color32,
    pub accent_amber: Color32,
    pub oled_bg: Color32,
    pub oled_border: Color32,
    pub oled_text: Color32,
    pub oled_dim: Color32,
    pub led_green: Color32,
    pub led_amber: Color32,
    pub led_red: Color32,
    pub text_primary: Color32,
    pub text_secondary: Color32,
    pub text_muted: Color32,
    pub knob_body: Color32,
    pub knob_rim_light: Color32,
    pub knob_rim_dark: Color32,
}

impl HardwarePalette {
    pub fn from_kind(kind: ThemeKind) -> Self {
        match kind {
            ThemeKind::Graphite => Self {
                is_dark: true,
                chassis_bg: Color32::from_rgb(0x16, 0x15, 0x13),
                deck_panel: Color32::from_rgb(0x1E, 0x1C, 0x19),
                inset_well: Color32::from_rgb(0x12, 0x11, 0x0F),
                control_face: Color32::from_rgb(0x27, 0x25, 0x21),
                control_hover: Color32::from_rgb(0x32, 0x2F, 0x2A),
                border_hairline: Color32::from_rgb(0x36, 0x33, 0x2D),
                border_subtle: Color32::from_rgb(0x29, 0x27, 0x22),
                accent_brass: Color32::from_rgb(0xC8, 0xA9, 0x6E),
                accent_amber: Color32::from_rgb(0xE0, 0x91, 0x32),
                oled_bg: Color32::from_rgb(0x0A, 0x0C, 0x0E),
                oled_border: Color32::from_rgb(0x2B, 0x30, 0x35),
                oled_text: Color32::from_rgb(0xE8, 0xEF, 0xF5),
                oled_dim: Color32::from_rgb(0x6D, 0x7A, 0x86),
                led_green: Color32::from_rgb(0x4F, 0xA0, 0x70),
                led_amber: Color32::from_rgb(0xD9, 0x8A, 0x32),
                led_red: Color32::from_rgb(0xC9, 0x4D, 0x4D),
                text_primary: Color32::from_rgb(0xEA, 0xE6, 0xDF),
                text_secondary: Color32::from_rgb(0x9E, 0x98, 0x8D),
                text_muted: Color32::from_rgb(0x6E, 0x69, 0x60),
                knob_body: Color32::from_rgb(0x24, 0x22, 0x1E),
                knob_rim_light: Color32::from_rgb(0x48, 0x44, 0x3C),
                knob_rim_dark: Color32::from_rgb(0x0D, 0x0C, 0x0B),
            },
            ThemeKind::Silver => Self {
                is_dark: false,
                chassis_bg: Color32::from_rgb(0xE7, 0xE3, 0xDB),
                deck_panel: Color32::from_rgb(0xDF, 0xDA, 0xD0),
                inset_well: Color32::from_rgb(0xD3, 0xCE, 0xC3),
                control_face: Color32::from_rgb(0xEF, 0xEC, 0xE6),
                control_hover: Color32::from_rgb(0xF7, 0xF5, 0xF0),
                border_hairline: Color32::from_rgb(0xB8, 0xB1, 0xA3),
                border_subtle: Color32::from_rgb(0xC8, 0xC2, 0xB5),
                accent_brass: Color32::from_rgb(0x9A, 0x6B, 0x2F),
                accent_amber: Color32::from_rgb(0xC8, 0x5A, 0x17),
                oled_bg: Color32::from_rgb(0x10, 0x13, 0x16),
                oled_border: Color32::from_rgb(0x88, 0x82, 0x76),
                oled_text: Color32::from_rgb(0xED, 0xF3, 0xF8),
                oled_dim: Color32::from_rgb(0x74, 0x82, 0x8F),
                led_green: Color32::from_rgb(0x3B, 0x8C, 0x5B),
                led_amber: Color32::from_rgb(0xC8, 0x68, 0x18),
                led_red: Color32::from_rgb(0xB8, 0x3E, 0x3E),
                text_primary: Color32::from_rgb(0x1D, 0x1C, 0x19),
                text_secondary: Color32::from_rgb(0x57, 0x53, 0x4B),
                text_muted: Color32::from_rgb(0x7C, 0x76, 0x6B),
                knob_body: Color32::from_rgb(0xDC, 0xD7, 0xCD),
                knob_rim_light: Color32::from_rgb(0xF7, 0xF4, 0xEE),
                knob_rim_dark: Color32::from_rgb(0x9E, 0x97, 0x8B),
            },
        }
    }

    pub fn apply_to_ctx(&self, ctx: &egui::Context) {
        let mut style = (*ctx.style()).clone();
        let mut visuals = if self.is_dark {
            Visuals::dark()
        } else {
            Visuals::light()
        };

        visuals.panel_fill = self.chassis_bg;
        visuals.window_fill = self.deck_panel;
        visuals.extreme_bg_color = self.inset_well;
        visuals.faint_bg_color = self.deck_panel;
        visuals.override_text_color = Some(self.text_primary);
        visuals.selection.bg_fill = self.accent_brass.gamma_multiply(0.32);
        visuals.selection.stroke = Stroke::new(1.0_f32, self.accent_brass);

        let cr = CornerRadius::same(3);
        visuals.widgets.noninteractive.bg_fill = self.deck_panel;
        visuals.widgets.noninteractive.weak_bg_fill = self.deck_panel;
        visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, self.border_subtle);
        visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, self.text_primary);
        visuals.widgets.noninteractive.corner_radius = cr;

        visuals.widgets.inactive.bg_fill = self.control_face;
        visuals.widgets.inactive.weak_bg_fill = self.control_face;
        visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, self.border_hairline);
        visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, self.text_primary);
        visuals.widgets.inactive.corner_radius = cr;

        visuals.widgets.hovered.bg_fill = self.control_hover;
        visuals.widgets.hovered.weak_bg_fill = self.control_hover;
        visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, self.accent_brass);
        visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, self.text_primary);
        visuals.widgets.hovered.corner_radius = cr;

        visuals.widgets.active.bg_fill = self.accent_brass.gamma_multiply(0.24);
        visuals.widgets.active.weak_bg_fill = self.accent_brass.gamma_multiply(0.24);
        visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, self.accent_amber);
        visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, self.text_primary);
        visuals.widgets.active.corner_radius = cr;

        visuals.window_corner_radius = CornerRadius::same(4);
        visuals.window_stroke = Stroke::new(1.0_f32, self.border_hairline);

        style.visuals = visuals;
        style.spacing.item_spacing = egui::vec2(8.0, 6.0);
        style.spacing.button_padding = egui::vec2(10.0, 5.0);
        ctx.set_style(style);
    }

    pub fn panel_frame(&self) -> egui::Frame {
        egui::Frame::new()
            .fill(self.deck_panel)
            .stroke(Stroke::new(1.0_f32, self.border_hairline))
            .corner_radius(CornerRadius::same(3))
            .inner_margin(Margin::same(12))
    }

    pub fn well_frame(&self) -> egui::Frame {
        egui::Frame::new()
            .fill(self.inset_well)
            .stroke(Stroke::new(1.0_f32, self.border_subtle))
            .corner_radius(CornerRadius::same(3))
            .inner_margin(Margin::same(8))
    }
}
