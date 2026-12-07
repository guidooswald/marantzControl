//! Industrial Hi-Fi color palettes and `egui` visual skinning.
//!
//! Defines the two switchable Marantz chassis finishes (**Anodized Graphite** and
//! **Champagne Silver**) and translates them into `egui::Visuals` and recessed bezel frames.

use eframe::egui::{self, Color32, CornerRadius, Margin, Stroke, Visuals};

use crate::config::ThemeKind;

/// Complete semantic color sheet for one hardware chassis finish.
#[derive(Debug, Clone, Copy)]
pub struct HardwarePalette {
    pub is_dark: bool,
    pub chassis_bg: Color32,
    pub deck_panel: Color32,
    pub inset_well: Color32,
    pub disabled_bg: Color32,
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
    /// Builds the palette matching the requested hardware chassis finish.
    pub fn from_kind(kind: ThemeKind) -> Self {
        match kind {
            ThemeKind::Graphite => Self {
                is_dark: true,
                chassis_bg: Color32::from_rgb(0x16, 0x15, 0x13),
                deck_panel: Color32::from_rgb(0x1E, 0x1C, 0x19),
                inset_well: Color32::from_rgb(0x12, 0x11, 0x0F),
                disabled_bg: Color32::from_rgb(0x19, 0x18, 0x15),
                control_face: Color32::from_rgb(0x2A, 0x28, 0x24),
                control_hover: Color32::from_rgb(0x36, 0x33, 0x2D),
                border_hairline: Color32::from_rgb(0x3D, 0x39, 0x32),
                border_subtle: Color32::from_rgb(0x2C, 0x29, 0x24),
                accent_brass: Color32::from_rgb(0xC8, 0xA9, 0x6E),
                accent_amber: Color32::from_rgb(0xE0, 0x91, 0x32),
                oled_bg: Color32::from_rgb(0x0A, 0x0C, 0x0E),
                oled_border: Color32::from_rgb(0x2B, 0x30, 0x35),
                oled_text: Color32::from_rgb(0xE8, 0xEF, 0xF5),
                oled_dim: Color32::from_rgb(0x76, 0x84, 0x91),
                led_green: Color32::from_rgb(0x4F, 0xA0, 0x70),
                led_amber: Color32::from_rgb(0xD9, 0x8A, 0x32),
                led_red: Color32::from_rgb(0xC9, 0x4D, 0x4D),
                text_primary: Color32::from_rgb(0xED, 0xE9, 0xE2),
                text_secondary: Color32::from_rgb(0xB4, 0xAE, 0xA3),
                text_muted: Color32::from_rgb(0x84, 0x7E, 0x74),
                knob_body: Color32::from_rgb(0x24, 0x22, 0x1E),
                knob_rim_light: Color32::from_rgb(0x48, 0x44, 0x3C),
                knob_rim_dark: Color32::from_rgb(0x0D, 0x0C, 0x0B),
            },
            ThemeKind::Silver => Self {
                is_dark: false,
                chassis_bg: Color32::from_rgb(0xE7, 0xE3, 0xDB),
                deck_panel: Color32::from_rgb(0xDF, 0xDA, 0xD0),
                inset_well: Color32::from_rgb(0xD3, 0xCE, 0xC3),
                disabled_bg: Color32::from_rgb(0xD8, 0xD3, 0xC8),
                control_face: Color32::from_rgb(0xEC, 0xE8, 0xE0),
                control_hover: Color32::from_rgb(0xF6, 0xF3, 0xED),
                border_hairline: Color32::from_rgb(0xAE, 0xA7, 0x99),
                border_subtle: Color32::from_rgb(0xC2, 0xBB, 0xB0),
                accent_brass: Color32::from_rgb(0x9A, 0x6B, 0x2F),
                accent_amber: Color32::from_rgb(0xC8, 0x5A, 0x17),
                oled_bg: Color32::from_rgb(0x10, 0x13, 0x16),
                oled_border: Color32::from_rgb(0x88, 0x82, 0x76),
                oled_text: Color32::from_rgb(0xED, 0xF3, 0xF8),
                oled_dim: Color32::from_rgb(0x7B, 0x89, 0x96),
                led_green: Color32::from_rgb(0x3B, 0x8C, 0x5B),
                led_amber: Color32::from_rgb(0xC8, 0x68, 0x18),
                led_red: Color32::from_rgb(0xB8, 0x3E, 0x3E),
                text_primary: Color32::from_rgb(0x1A, 0x19, 0x17),
                text_secondary: Color32::from_rgb(0x4D, 0x49, 0x42),
                text_muted: Color32::from_rgb(0x6E, 0x69, 0x60),
                knob_body: Color32::from_rgb(0xDC, 0xD7, 0xCD),
                knob_rim_light: Color32::from_rgb(0xF7, 0xF4, 0xEE),
                knob_rim_dark: Color32::from_rgb(0x9E, 0x97, 0x8B),
            },
        }
    }

    /// Applies palette colors and sharp `3 px` machined geometry across `egui` dark/light styles.
    pub fn apply_to_ctx(&self, ctx: &egui::Context) {
        let target_theme = if self.is_dark {
            egui::Theme::Dark
        } else {
            egui::Theme::Light
        };
        ctx.set_theme(target_theme);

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

        visuals.widgets.open.bg_fill = self.control_hover;
        visuals.widgets.open.weak_bg_fill = self.control_hover;
        visuals.widgets.open.bg_stroke = Stroke::new(1.0_f32, self.accent_brass);
        visuals.widgets.open.fg_stroke = Stroke::new(1.0_f32, self.text_primary);
        visuals.widgets.open.corner_radius = cr;

        visuals.window_corner_radius = CornerRadius::same(4);
        visuals.window_stroke = Stroke::new(1.0_f32, self.border_hairline);

        style.visuals = visuals;
        style.spacing.item_spacing = egui::vec2(6.0, 4.0);
        style.spacing.button_padding = egui::vec2(8.0, 4.0);

        // Sync both Dark and Light internal egui style slots so theme flips never flash stale colors.
        ctx.set_style_of(egui::Theme::Dark, style.clone());
        ctx.set_style_of(egui::Theme::Light, style.clone());
        ctx.set_style(style);
    }

    /// Outer deck container frame (`1 px` hairline aluminum seam).
    pub fn panel_frame(&self) -> egui::Frame {
        egui::Frame::new()
            .fill(self.deck_panel)
            .stroke(Stroke::new(1.0_f32, self.border_hairline))
            .corner_radius(CornerRadius::same(3))
            .inner_margin(Margin::same(8))
    }

    /// Recessed interior well frame for faders, navigation clusters, and status pills.
    pub fn well_frame(&self) -> egui::Frame {
        egui::Frame::new()
            .fill(self.inset_well)
            .stroke(Stroke::new(1.0_f32, self.border_subtle))
            .corner_radius(CornerRadius::same(3))
            .inner_margin(Margin::same(6))
    }
}
