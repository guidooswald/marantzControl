//! Custom-painted industrial Hi-Fi UI widgets mimicking Marantz aluminum hardware controls.
//!
//! Includes engraved section headings, jewel LED indicators, hardware push/toggle/swatch buttons,
//! a recessed 3-line OLED bezel with smooth marquee scrolling, a 270-degree rotary volume knob with
//! a soft-limit safety arc, and calibrated bipolar/unipolar faders.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::Arc;
use std::time::Duration;

use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontFamily, FontId, Pos2, Rect, Response, Sense, Shape,
    Stroke, StrokeKind, Ui, Vec2,
};

use crate::protocol::{PowerState, ReceiverState};
use crate::theme::HardwarePalette;

/// Seconds to hold the start of an overflowing OLED string legible before scrolling begins.
const OLED_MARQUEE_PAUSE_SECS: f64 = 1.8;
/// Horizontal scroll speed in logical pixels per second (matches M-CR510 front display cadence).
const OLED_MARQUEE_SPEED_PX_PER_SEC: f32 = 32.0;
/// Blank trailing gap (in pixels) separating the end of a scrolling line from its wrapped repeat.
const OLED_MARQUEE_GAP_PX: f32 = 42.0;

#[derive(Clone, Copy)]
struct OledMarqueeState {
    text_hash: u64,
    elapsed: f64,
    last_time: f64,
}

fn hash_oled_text(text: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}

/// Computes horizontal scroll offset for a continuous pause-then-scroll marquee cycle.
fn marquee_scroll_offset(elapsed_secs: f64, text_width: f32, viewport_width: f32) -> f32 {
    if text_width <= viewport_width || viewport_width <= 0.0 {
        return 0.0;
    }
    let cycle_dist = text_width + OLED_MARQUEE_GAP_PX;
    let scroll_secs = f64::from(cycle_dist) / f64::from(OLED_MARQUEE_SPEED_PX_PER_SEC);
    let total_cycle = OLED_MARQUEE_PAUSE_SECS + scroll_secs;
    let phase = elapsed_secs.max(0.0) % total_cycle;
    if phase < OLED_MARQUEE_PAUSE_SECS {
        0.0
    } else {
        ((phase - OLED_MARQUEE_PAUSE_SECS) * f64::from(OLED_MARQUEE_SPEED_PX_PER_SEC)) as f32
    }
}

/// Renders an uppercase hardware section label with a horizontal hairline divider rule.
pub fn section_heading(ui: &mut Ui, palette: &HardwarePalette, title: &str) {
    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new(title)
                .size(11.0)
                .color(palette.text_secondary)
                .strong(),
        );
        let avail = ui.available_rect_before_wrap();
        if avail.width() > 8.0 {
            let y = avail.center().y;
            ui.painter().line_segment(
                [Pos2::new(avail.left(), y), Pos2::new(avail.right(), y)],
                Stroke::new(1.0_f32, palette.border_subtle),
            );
        }
    });
}

/// Paints a recessed circular status LED with a dark bezel and specular glint when lit.
pub fn status_led(painter: &egui::Painter, center: Pos2, radius: f32, color: Color32, active: bool) {
    let bezel = Color32::from_rgb(0x10, 0x10, 0x0F);
    painter.circle_filled(center, radius + 1.4, bezel);
    let fill = if active {
        color
    } else {
        color.gamma_multiply(0.18)
    };
    painter.circle_filled(center, radius, fill);
    if active {
        painter.circle_filled(
            center - Vec2::new(radius * 0.25, radius * 0.25),
            (radius * 0.32).max(0.8),
            Color32::from_rgba_unmultiplied(255, 255, 255, 110),
        );
    }
}

/// Binary-truncates `text` with `'…'` until it fits within `max_width` pixels.
pub fn fit_text_to_width(
    painter: &egui::Painter,
    text: &str,
    font: &FontId,
    max_width: f32,
) -> String {
    if max_width <= 8.0 {
        return String::new();
    }
    let full = painter.layout_no_wrap(text.to_string(), font.clone(), Color32::WHITE);
    if full.size().x <= max_width {
        return text.to_string();
    }
    let mut chars: Vec<char> = text.chars().collect();
    while !chars.is_empty() {
        chars.pop();
        let mut candidate: String = chars.iter().collect();
        candidate.push('…');
        let g = painter.layout_no_wrap(candidate.clone(), font.clone(), Color32::WHITE);
        if g.size().x <= max_width {
            return candidate;
        }
    }
    "…".to_string()
}

pub fn hw_button(
    ui: &mut Ui,
    palette: &HardwarePalette,
    label: &str,
    width: f32,
    height: f32,
    active: bool,
    enabled: bool,
) -> Response {
    hw_button_inner(
        ui,
        palette,
        label,
        FontId::new(12.0, FontFamily::Proportional),
        width,
        height,
        active,
        enabled,
    )
}

pub fn hw_button_mono(
    ui: &mut Ui,
    palette: &HardwarePalette,
    label: &str,
    width: f32,
    height: f32,
    active: bool,
    enabled: bool,
) -> Response {
    hw_button_inner(
        ui,
        palette,
        label,
        FontId::new(11.5, FontFamily::Monospace),
        width,
        height,
        active,
        enabled,
    )
}

#[allow(clippy::too_many_arguments)]
fn hw_button_inner(
    ui: &mut Ui,
    palette: &HardwarePalette,
    label: &str,
    font: FontId,
    width: f32,
    height: f32,
    active: bool,
    enabled: bool,
) -> Response {
    let w = if width <= 0.0 {
        ui.available_width().max(24.0)
    } else {
        width
    };
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(Vec2::new(w, height), sense);
    let painter = ui.painter_at(rect);

    let bg = if !enabled {
        palette.disabled_bg
    } else if active || response.hovered() {
        palette.control_hover
    } else {
        palette.control_face
    };

    let border_col = if !enabled {
        palette.border_subtle
    } else if active || response.hovered() {
        palette.accent_brass
    } else {
        palette.border_hairline
    };

    painter.rect(
        rect,
        CornerRadius::same(3),
        bg,
        Stroke::new(1.0_f32, border_col),
        StrokeKind::Inside,
    );

    if active && enabled {
        let bar = Rect::from_min_max(
            Pos2::new(rect.left() + 1.0, rect.bottom() - 3.5),
            Pos2::new(rect.right() - 1.0, rect.bottom() - 1.0),
        );
        painter.rect_filled(bar, CornerRadius::ZERO, palette.accent_brass);
    }

    let text_col = if !enabled {
        palette.text_muted
    } else if active {
        palette.accent_brass
    } else {
        palette.text_primary
    };

    let fitted = fit_text_to_width(&painter, label, &font, rect.width() - 10.0);
    painter.text(
        rect.center(),
        Align2::CENTER_CENTER,
        fitted,
        font,
        text_col,
    );

    response
}

/// Machined toggle button with embedded jewel LED returning its `egui::Response` (for hover tooltips).
#[allow(clippy::too_many_arguments)]
pub fn hw_toggle_button_resp(
    ui: &mut Ui,
    palette: &HardwarePalette,
    label: &str,
    active: bool,
    led_color: Color32,
    width: f32,
    height: f32,
    enabled: bool,
) -> Response {
    let w = if width <= 0.0 {
        ui.available_width().max(40.0)
    } else {
        width
    };
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(Vec2::new(w, height), sense);
    let painter = ui.painter_at(rect);

    let bg = if !enabled {
        palette.disabled_bg
    } else if active || response.hovered() {
        palette.control_hover
    } else {
        palette.control_face
    };

    let border = if !enabled {
        palette.border_subtle
    } else if active {
        led_color.gamma_multiply(0.85)
    } else if response.hovered() {
        palette.accent_brass
    } else {
        palette.border_hairline
    };

    painter.rect(
        rect,
        CornerRadius::same(3),
        bg,
        Stroke::new(1.0_f32, border),
        StrokeKind::Inside,
    );

    let led_center = Pos2::new(rect.left() + 14.0, rect.center().y);
    status_led(&painter, led_center, 4.0, led_color, active && enabled);

    let font = FontId::new(12.0, FontFamily::Proportional);
    let text_area_left = rect.left() + 24.0;
    let text_area_right = rect.right() - 8.0;
    let text_center = Pos2::new((text_area_left + text_area_right) * 0.5, rect.center().y);
    let fitted = fit_text_to_width(&painter, label, &font, text_area_right - text_area_left);

    painter.text(
        text_center,
        Align2::CENTER_CENTER,
        fitted,
        font,
        if enabled {
            palette.text_primary
        } else {
            palette.text_muted
        },
    );

    response
}

/// Convenience wrapper around [`hw_toggle_button_resp`] returning `true` only when clicked while enabled.
#[allow(clippy::too_many_arguments)]
pub fn hw_toggle_button(
    ui: &mut Ui,
    palette: &HardwarePalette,
    label: &str,
    active: bool,
    led_color: Color32,
    width: f32,
    height: f32,
    enabled: bool,
) -> bool {
    hw_toggle_button_resp(ui, palette, label, active, led_color, width, height, enabled).clicked()
        && enabled
}

#[allow(clippy::too_many_arguments)]
pub fn hw_swatch_button(
    ui: &mut Ui,
    palette: &HardwarePalette,
    label: &str,
    swatch_color: Color32,
    active: bool,
    width: f32,
    height: f32,
    enabled: bool,
) -> Response {
    let w = if width <= 0.0 {
        ui.available_width().max(40.0)
    } else {
        width
    };
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(Vec2::new(w, height), sense);
    let painter = ui.painter_at(rect);

    let bg = if !enabled {
        palette.disabled_bg
    } else if active || response.hovered() {
        palette.control_hover
    } else {
        palette.control_face
    };

    let border_col = if !enabled {
        palette.border_subtle
    } else if active || response.hovered() {
        palette.accent_brass
    } else {
        palette.border_hairline
    };

    painter.rect(
        rect,
        CornerRadius::same(3),
        bg,
        Stroke::new(1.0_f32, border_col),
        StrokeKind::Inside,
    );

    if active && enabled {
        let bar = Rect::from_min_max(
            Pos2::new(rect.left() + 1.0, rect.bottom() - 3.5),
            Pos2::new(rect.right() - 1.0, rect.bottom() - 1.0),
        );
        painter.rect_filled(bar, CornerRadius::ZERO, palette.accent_brass);
    }

    let dot_center = Pos2::new(rect.left() + 14.0, rect.center().y);
    painter.circle_filled(dot_center, 5.2, Color32::from_rgb(0x1C, 0x1A, 0x17));
    painter.circle_filled(
        dot_center,
        4.0,
        if enabled {
            swatch_color
        } else {
            swatch_color.gamma_multiply(0.35)
        },
    );

    let font = FontId::new(12.0, FontFamily::Proportional);
    let text_area_left = rect.left() + 24.0;
    let text_area_right = rect.right() - 8.0;
    let text_center = Pos2::new((text_area_left + text_area_right) * 0.5, rect.center().y);
    let fitted = fit_text_to_width(&painter, label, &font, text_area_right - text_area_left);

    painter.text(
        text_center,
        Align2::CENTER_CENTER,
        fitted,
        font,
        if !enabled {
            palette.text_muted
        } else if active {
            palette.accent_brass
        } else {
            palette.text_primary
        },
    );

    response
}

/// Paints the recessed 3-line OLED front-panel display with mode badges, Sleep indicator, and marquee scrolling.
pub fn oled_display(
    ui: &mut Ui,
    palette: &HardwarePalette,
    state: &ReceiverState,
    connected: bool,
    demo_mode: bool,
) {
    let desired = Vec2::new(ui.available_width(), 78.0);
    let (rect, response) = ui.allocate_exact_size(desired, Sense::hover());
    let painter = ui.painter_at(rect);
    let paused = response.hovered();

    painter.rect(
        rect,
        CornerRadius::same(3),
        palette.oled_bg,
        Stroke::new(1.0_f32, palette.oled_border),
        StrokeKind::Inside,
    );

    painter.line_segment(
        [
            Pos2::new(rect.left() + 2.0, rect.top() + 1.5),
            Pos2::new(rect.right() - 2.0, rect.top() + 1.5),
        ],
        Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 16)),
    );

    let pad_x = rect.left() + 9.0;
    let right_x = rect.right() - 9.0;

    let mut badges: Vec<(&str, Color32)> = Vec::new();
    if demo_mode {
        badges.push(("DEMO", palette.accent_amber));
    }
    if connected {
        if let Some(src) = &state.input {
            badges.push((src.label(), palette.accent_brass));
        }
        if state.source_direct {
            badges.push(("DIRECT", palette.oled_text));
        }
        if state.dbb {
            badges.push(("DBB", palette.accent_brass));
        }
        if state.muted {
            badges.push(("MUTE", palette.led_red));
        }
    }

    let mut bx = pad_x;
    let by = rect.top() + 9.5;
    for (tag, col) in badges.iter().take(4) {
        let galley = painter.layout_no_wrap(
            tag.to_ascii_uppercase(),
            FontId::new(8.5, FontFamily::Monospace),
            *col,
        );
        let w = galley.size().x + 6.0;
        let b_rect = Rect::from_min_size(Pos2::new(bx, by - 6.0), Vec2::new(w, 12.0));
        painter.rect_stroke(
            b_rect,
            CornerRadius::same(2),
            Stroke::new(1.0_f32, col.gamma_multiply(0.55)),
            StrokeKind::Inside,
        );
        painter.galley(Pos2::new(bx + 3.0, by - 4.5), galley, *col);
        bx += w + 4.0;
    }

    if let Some(mins) = state.sleep_minutes
        && connected
    {
        painter.text(
            Pos2::new(right_x, by),
            Align2::RIGHT_CENTER,
            format!("SLP {mins}m"),
            FontId::new(8.5, FontFamily::Monospace),
            palette.accent_amber,
        );
    }

    let (line0, line1, line2) = if !connected {
        (
            "NO LINK".to_string(),
            "Press Connect or open Setup".to_string(),
            "Port 23 · Network Control: Always On".to_string(),
        )
    } else if state.power == PowerState::Standby {
        (
            "STANDBY".to_string(),
            "Network Control Active".to_string(),
            "Press Power to wake unit".to_string(),
        )
    } else {
        let l0 = if !state.nse_lines[0].text.is_empty() {
            state.nse_lines[0].text.clone()
        } else {
            state
                .input
                .as_ref()
                .map(|s| s.label().to_string())
                .unwrap_or_else(|| "MARANTZ M-CR510".to_string())
        };

        let cursor_line = state
            .nse_lines
            .iter()
            .skip(1)
            .find(|l| l.is_cursor && !l.text.is_empty())
            .map(|l| l.text.clone());

        let l1 = cursor_line
            .or_else(|| {
                state
                    .nse_lines
                    .iter()
                    .skip(1)
                    .find(|l| !l.text.is_empty())
                    .map(|l| l.text.clone())
            })
            .unwrap_or_else(|| "Ready".to_string());

        let l2 = state
            .nse_lines
            .iter()
            .skip(2)
            .find(|l| !l.text.is_empty() && l.text != l1)
            .map(|l| l.text.clone())
            .unwrap_or_else(|| {
                format!(
                    "VOL {:02} / {:02}",
                    state.volume.round() as u8,
                    state.max_volume.round() as u8
                )
            });

        (l0, l1, l2)
    };

    let ov0 = paint_oled_marquee_line(
        ui,
        0,
        &line0,
        FontId::new(10.0, FontFamily::Monospace),
        palette.oled_dim,
        palette.oled_bg,
        pad_x,
        right_x,
        rect.top() + 27.0,
        paused,
    );
    let ov1 = paint_oled_marquee_line(
        ui,
        1,
        &line1,
        FontId::new(12.5, FontFamily::Monospace),
        palette.oled_text,
        palette.oled_bg,
        pad_x,
        right_x,
        rect.top() + 45.5,
        paused,
    );
    let ov2 = paint_oled_marquee_line(
        ui,
        2,
        &line2,
        FontId::new(10.0, FontFamily::Monospace),
        palette.oled_dim,
        palette.oled_bg,
        pad_x,
        right_x,
        rect.top() + 64.5,
        paused,
    );

    if ov0 || ov1 || ov2 {
        if !paused {
            ui.ctx().request_repaint_after(Duration::from_millis(33));
        }
        let full_text: Vec<&str> = [line0.as_str(), line1.as_str(), line2.as_str()]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect();
        if !full_text.is_empty() {
            response.on_hover_text(full_text.join("\n"));
        }
    }
}

/// Draws one OLED line, scrolling horizontally like hardware whenever text exceeds the viewport (`returns overflow`).
#[allow(clippy::too_many_arguments)]
fn paint_oled_marquee_line(
    ui: &Ui,
    line_idx: usize,
    text: &str,
    font: FontId,
    color: Color32,
    oled_bg: Color32,
    left_x: f32,
    right_x: f32,
    center_y: f32,
    paused: bool,
) -> bool {
    let avail_w = (right_x - left_x).max(1.0);
    let galley = ui.painter().layout_no_wrap(text.to_string(), font, color);
    let text_w = galley.size().x;
    let text_h = galley.size().y;
    let top_y = center_y - text_h * 0.5;

    let clip_rect = Rect::from_min_max(
        Pos2::new(left_x, top_y - 1.0),
        Pos2::new(right_x, top_y + text_h + 1.0),
    );
    let line_painter = ui.painter_at(clip_rect);

    if text_w <= avail_w + 0.5 {
        line_painter.galley(Pos2::new(left_x, top_y), galley, color);
        return false;
    }

    let now = ui.input(|i| i.time);
    let text_hash = hash_oled_text(text);
    let id = egui::Id::new(("oled_marquee", line_idx));
    let elapsed = ui.ctx().data_mut(|d| {
        let mut state = match d.get_temp::<OledMarqueeState>(id) {
            Some(prev) if prev.text_hash == text_hash => {
                let dt = (now - prev.last_time).clamp(0.0, 0.25);
                OledMarqueeState {
                    text_hash,
                    elapsed: if paused {
                        prev.elapsed
                    } else {
                        prev.elapsed + dt
                    },
                    last_time: now,
                }
            }
            _ => OledMarqueeState {
                text_hash,
                elapsed: 0.0,
                last_time: now,
            },
        };
        let elapsed = state.elapsed;
        state.last_time = now;
        d.insert_temp(id, state);
        elapsed
    });

    let offset = marquee_scroll_offset(elapsed, text_w, avail_w);
    let cycle_dist = text_w + OLED_MARQUEE_GAP_PX;
    let primary_x = left_x - offset;
    line_painter.galley(Pos2::new(primary_x, top_y), Arc::clone(&galley), color);
    if primary_x + cycle_dist < right_x {
        line_painter.galley(Pos2::new(primary_x + cycle_dist, top_y), galley, color);
    }

    let alphas = [75_u8, 155_u8, 235_u8];
    let strip_w = 2.0_f32;
    for (idx, alpha) in alphas.iter().enumerate() {
        let fade_col = Color32::from_rgba_unmultiplied(oled_bg.r(), oled_bg.g(), oled_bg.b(), *alpha);
        let rx0 = right_x - (3 - idx) as f32 * strip_w;
        line_painter.rect_filled(
            Rect::from_min_max(Pos2::new(rx0, top_y - 1.0), Pos2::new(rx0 + strip_w, top_y + text_h + 1.0)),
            CornerRadius::ZERO,
            fade_col,
        );
    }
    if offset > 0.5 {
        for (idx, alpha) in alphas.iter().rev().enumerate() {
            let fade_col =
                Color32::from_rgba_unmultiplied(oled_bg.r(), oled_bg.g(), oled_bg.b(), *alpha);
            let lx0 = left_x + idx as f32 * strip_w;
            line_painter.rect_filled(
                Rect::from_min_max(
                    Pos2::new(lx0, top_y - 1.0),
                    Pos2::new(lx0 + strip_w, top_y + text_h + 1.0),
                ),
                CornerRadius::ZERO,
                fade_col,
            );
        }
    }

    true
}

/// Paints the 270-degree machined rotary volume knob supporting drag, scroll-wheel, soft-limit ticks, and double-click reset.
pub fn rotary_volume_knob(
    ui: &mut Ui,
    palette: &HardwarePalette,
    volume: f32,
    max_volume: f32,
    soft_limit: u8,
    muted: bool,
    enabled: bool,
) -> Option<u8> {
    let size = Vec2::splat(110.0);
    let sense = if enabled {
        Sense::click_and_drag()
    } else {
        Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(size, sense);
    let painter = ui.painter_at(rect);
    let center = rect.center();

    let mut new_vol: Option<u8> = None;
    if enabled {
        let max_v = max_volume.max(10.0);
        if response.double_clicked() {
            new_vol = Some(20u8.min(max_v as u8));
        } else if response.dragged() {
            let delta = response.drag_delta();
            let step = (-delta.y + delta.x * 0.45) * 0.28;
            if step.abs() >= 0.01 {
                let target = (volume + step).clamp(0.0, max_v).round() as u8;
                if target != volume.round() as u8 {
                    new_vol = Some(target);
                }
            }
        }
        if response.hovered() {
            let scroll = ui.input(|i| i.raw_scroll_delta.y);
            if scroll.abs() > 0.5 {
                let dir = if scroll > 0.0 { 1.0 } else { -1.0 };
                let target = (volume + dir).clamp(0.0, max_v).round() as u8;
                if target != volume.round() as u8 {
                    new_vol = Some(target);
                }
            }
        }
    }

    let start_deg = 135.0_f32;
    let sweep_deg = 270.0_f32;
    let max_v = max_volume.max(1.0);
    let norm = (volume / max_v).clamp(0.0, 1.0);
    let soft_norm = (soft_limit as f32 / max_v).clamp(0.0, 1.0);

    let tick_count = 30usize;
    for i in 0..=tick_count {
        let t = i as f32 / tick_count as f32;
        let ang = (start_deg + sweep_deg * t).to_radians();
        let dir = Vec2::new(ang.cos(), ang.sin());
        let is_major = i % 5 == 0;
        let r_in = if is_major { 43.5 } else { 46.0 };
        let r_out = 50.0;
        let active_tick = t <= norm + 0.005;
        let col = if !enabled {
            palette.text_muted.gamma_multiply(0.35)
        } else if active_tick {
            if muted {
                palette.led_red.gamma_multiply(0.75)
            } else if t > soft_norm {
                palette.accent_amber
            } else {
                palette.accent_brass
            }
        } else if t > soft_norm {
            palette.led_red.gamma_multiply(0.28)
        } else {
            palette.text_muted.gamma_multiply(0.55)
        };
        painter.line_segment(
            [center + dir * r_in, center + dir * r_out],
            Stroke::new(if is_major { 1.6_f32 } else { 1.0_f32 }, col),
        );
    }

    let arc_r = 40.0;
    let steps = 48usize;
    let bg_pts: Vec<Pos2> = (0..=steps)
        .map(|i| {
            let t = i as f32 / steps as f32;
            let a = (start_deg + sweep_deg * t).to_radians();
            center + Vec2::new(a.cos(), a.sin()) * arc_r
        })
        .collect();
    painter.add(Shape::line(bg_pts, Stroke::new(2.0_f32, palette.inset_well)));

    let active_steps = ((steps as f32 * norm).round() as usize).max(1);
    if enabled && norm > 0.005 {
        let act_pts: Vec<Pos2> = (0..=active_steps)
            .map(|i| {
                let t = (i as f32 / steps as f32).min(norm);
                let a = (start_deg + sweep_deg * t).to_radians();
                center + Vec2::new(a.cos(), a.sin()) * arc_r
            })
            .collect();
        let arc_col = if muted {
            palette.led_red.gamma_multiply(0.7)
        } else {
            palette.accent_brass
        };
        painter.add(Shape::line(act_pts, Stroke::new(2.0_f32, arc_col)));
    }

    let knob_r = 34.0;
    painter.circle_filled(center + Vec2::new(0.0, 1.5), knob_r + 1.5, palette.knob_rim_dark);
    painter.circle_filled(center, knob_r, palette.knob_body);
    painter.circle_stroke(center, knob_r, Stroke::new(1.2_f32, palette.knob_rim_light));
    painter.circle_stroke(center, knob_r - 3.0, Stroke::new(1.0_f32, palette.border_subtle));

    let ptr_ang = (start_deg + sweep_deg * norm).to_radians();
    let ptr_dir = Vec2::new(ptr_ang.cos(), ptr_ang.sin());
    let ptr_col = if !enabled {
        palette.text_muted
    } else if muted {
        palette.led_red
    } else {
        palette.accent_amber
    };
    painter.line_segment(
        [center + ptr_dir * 21.0, center + ptr_dir * (knob_r - 4.0)],
        Stroke::new(2.0_f32, ptr_col),
    );

    let readout = if muted {
        "MUTE".to_string()
    } else {
        format!("{:02}", volume.round() as u8)
    };
    let readout_col = if !enabled {
        palette.text_muted
    } else if muted {
        palette.led_red
    } else {
        palette.text_primary
    };
    painter.text(
        center - Vec2::new(0.0, 3.5),
        Align2::CENTER_CENTER,
        readout,
        FontId::new(17.0, FontFamily::Monospace),
        readout_col,
    );
    painter.text(
        center + Vec2::new(0.0, 11.5),
        Align2::CENTER_CENTER,
        format!("/ {}", max_volume.round() as u8),
        FontId::new(8.5, FontFamily::Monospace),
        palette.text_muted,
    );

    let left_ang = (start_deg - 10.0).to_radians();
    let right_ang = (start_deg + sweep_deg + 10.0).to_radians();
    painter.text(
        center + Vec2::new(left_ang.cos(), left_ang.sin()) * 48.0,
        Align2::CENTER_CENTER,
        "MIN",
        FontId::new(7.5, FontFamily::Monospace),
        palette.text_muted,
    );
    painter.text(
        center + Vec2::new(right_ang.cos(), right_ang.sin()) * 48.0,
        Align2::CENTER_CENTER,
        "MAX",
        FontId::new(7.5, FontFamily::Monospace),
        palette.text_muted,
    );

    new_vol
}

/// Paints a large two-line input source selector tile with an amber active top bar.
pub fn hardware_source_button(
    ui: &mut Ui,
    palette: &HardwarePalette,
    label: &str,
    sublabel: &str,
    active: bool,
    enabled: bool,
) -> Response {
    let desired = Vec2::new(ui.available_width(), 35.0);
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(desired, sense);
    let painter = ui.painter_at(rect);

    let bg = if !enabled {
        palette.disabled_bg
    } else if active || response.hovered() {
        palette.control_hover
    } else {
        palette.control_face
    };

    let stroke_col = if !enabled {
        palette.border_subtle
    } else if active || response.hovered() {
        palette.accent_brass
    } else {
        palette.border_hairline
    };

    painter.rect(
        rect,
        CornerRadius::same(3),
        bg,
        Stroke::new(1.0_f32, stroke_col),
        StrokeKind::Inside,
    );

    if active && enabled {
        let bar = Rect::from_min_max(
            Pos2::new(rect.left() + 1.0, rect.top() + 1.0),
            Pos2::new(rect.right() - 1.0, rect.top() + 3.5),
        );
        painter.rect_filled(bar, CornerRadius::ZERO, palette.accent_amber);
    }

    let title_col = if !enabled {
        palette.text_muted
    } else if active {
        palette.accent_brass
    } else {
        palette.text_primary
    };

    let text_w = (rect.width() - 16.0).max(16.0);
    let title_font = FontId::new(12.0, FontFamily::Proportional);
    let sub_font = FontId::new(9.5, FontFamily::Monospace);
    let fitted_title = fit_text_to_width(&painter, label, &title_font, text_w);
    let fitted_sub = fit_text_to_width(&painter, sublabel, &sub_font, text_w);

    painter.text(
        Pos2::new(rect.left() + 8.0, rect.center().y - 6.0),
        Align2::LEFT_CENTER,
        fitted_title,
        title_font,
        title_col,
    );
    painter.text(
        Pos2::new(rect.left() + 8.0, rect.center().y + 8.0),
        Align2::LEFT_CENTER,
        fitted_sub,
        sub_font,
        palette.text_muted,
    );

    response
}

/// Calibrated center-zero horizontal fader for Bass, Treble, and Balance (`double-click` resets to 0).
#[allow(clippy::too_many_arguments)]
pub fn bipolar_fader(
    ui: &mut Ui,
    palette: &HardwarePalette,
    label: &str,
    value: i8,
    min: i8,
    max: i8,
    readout: &str,
    enabled: bool,
) -> Option<i8> {
    fader_row(
        ui,
        palette,
        label,
        value as f32,
        min as f32,
        max as f32,
        true,
        readout,
        enabled,
    )
    .map(|v| (v.round() as i8).clamp(min, max))
}

/// Unipolar horizontal fader for scalar settings such as the Master Volume soft limit.
#[allow(clippy::too_many_arguments)]
pub fn unipolar_fader(
    ui: &mut Ui,
    palette: &HardwarePalette,
    label: &str,
    value: u8,
    min: u8,
    max: u8,
    readout: &str,
    enabled: bool,
) -> Option<u8> {
    fader_row(
        ui,
        palette,
        label,
        value as f32,
        min as f32,
        max as f32,
        false,
        readout,
        enabled,
    )
    .map(|v| (v.round() as u8).clamp(min, max))
}

#[allow(clippy::too_many_arguments)]
fn fader_row(
    ui: &mut Ui,
    palette: &HardwarePalette,
    label: &str,
    value: f32,
    min: f32,
    max: f32,
    bipolar: bool,
    readout: &str,
    enabled: bool,
) -> Option<f32> {
    let row_w = ui.available_width().max(220.0);
    let sense = if enabled {
        Sense::click_and_drag()
    } else {
        Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(Vec2::new(row_w, 28.0), sense);
    let painter = ui.painter_at(rect);

    let cy = rect.center().y;
    let label_x = rect.left() + 4.0;
    let left_x = rect.left() + 84.0;
    let right_x = (rect.right() - 64.0).max(left_x + 40.0);
    let usable = (right_x - left_x).max(1.0);
    let readout_x = rect.right() - 4.0;

    let span = (max - min).max(1.0);
    let norm = ((value - min) / span).clamp(0.0, 1.0);
    let center_x = left_x + usable * 0.5;
    let thumb_x = left_x + usable * norm;

    let mut updated: Option<f32> = None;
    if enabled {
        if bipolar && response.double_clicked() {
            if value.abs() > 0.01 {
                updated = Some(0.0);
            }
        } else if (response.clicked() || response.dragged())
            && let Some(pos) = response.interact_pointer_pos()
        {
            let t = ((pos.x - left_x) / usable).clamp(0.0, 1.0);
            let v = (min + t * span).round();
            if (v - value).abs() > 0.01 {
                updated = Some(v);
            }
        } else if response.hovered() {
            let scroll = ui.input(|i| i.raw_scroll_delta.y);
            if scroll.abs() > 0.5 {
                let step = if scroll > 0.0 { 1.0 } else { -1.0 };
                let v = (value + step).clamp(min, max).round();
                if (v - value).abs() > 0.01 {
                    updated = Some(v);
                }
            }
        }
    }

    // Fixed-column Label
    painter.text(
        Pos2::new(label_x, cy),
        Align2::LEFT_CENTER,
        label,
        FontId::new(11.5, FontFamily::Proportional),
        if enabled {
            palette.text_primary
        } else {
            palette.text_muted
        },
    );

    // 5 subtle graduation ticks behind the groove
    for step in 0..=4 {
        let t = step as f32 / 4.0;
        let tx = left_x + usable * t;
        let is_mid = bipolar && step == 2;
        let tick_h = if is_mid { 9.0 } else { 5.0 };
        painter.line_segment(
            [Pos2::new(tx, cy - tick_h), Pos2::new(tx, cy + tick_h)],
            Stroke::new(
                if is_mid { 1.2_f32 } else { 1.0_f32 },
                if is_mid {
                    palette.text_secondary
                } else {
                    palette.border_hairline
                },
            ),
        );
    }

    // Groove background
    let groove = Rect::from_min_max(Pos2::new(left_x, cy - 2.5), Pos2::new(right_x, cy + 2.5));
    painter.rect(
        groove,
        CornerRadius::same(1),
        palette.inset_well,
        Stroke::new(1.0_f32, palette.border_subtle),
        StrokeKind::Inside,
    );

    // Active fill bar
    if enabled {
        let (fill_l, fill_r) = if bipolar {
            if thumb_x >= center_x {
                (center_x, thumb_x)
            } else {
                (thumb_x, center_x)
            }
        } else {
            (left_x, thumb_x)
        };
        if (fill_r - fill_l) > 1.0 {
            let fill_rect =
                Rect::from_min_max(Pos2::new(fill_l, cy - 2.0), Pos2::new(fill_r, cy + 2.0));
            painter.rect_filled(fill_rect, CornerRadius::ZERO, palette.accent_brass);
        }
    }

    // Machined rectangular thumb cap
    let thumb_rect = Rect::from_center_size(Pos2::new(thumb_x, cy), Vec2::new(10.0, 16.0));
    painter.rect(
        thumb_rect,
        CornerRadius::same(2),
        if enabled {
            palette.control_hover
        } else {
            palette.disabled_bg
        },
        Stroke::new(
            1.0_f32,
            if enabled {
                palette.accent_brass
            } else {
                palette.border_subtle
            },
        ),
        StrokeKind::Inside,
    );
    painter.line_segment(
        [Pos2::new(thumb_x, cy - 4.5), Pos2::new(thumb_x, cy + 4.5)],
        Stroke::new(
            1.2_f32,
            if enabled {
                palette.accent_amber
            } else {
                palette.text_muted
            },
        ),
    );

    // Fixed-column Readout
    painter.text(
        Pos2::new(readout_x, cy),
        Align2::RIGHT_CENTER,
        readout,
        FontId::new(11.5, FontFamily::Monospace),
        if enabled {
            palette.text_primary
        } else {
            palette.text_muted
        },
    );

    updated
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marquee_stays_zero_when_text_fits() {
        assert_eq!(marquee_scroll_offset(0.0, 120.0, 200.0), 0.0);
        assert_eq!(marquee_scroll_offset(5.0, 200.0, 200.0), 0.0);
        assert_eq!(marquee_scroll_offset(10.0, 300.0, 0.0), 0.0);
    }

    #[test]
    fn marquee_pauses_then_scrolls_and_wraps() {
        let text_w = 320.0;
        let view_w = 210.0;

        assert_eq!(marquee_scroll_offset(0.0, text_w, view_w), 0.0);
        assert_eq!(
            marquee_scroll_offset(OLED_MARQUEE_PAUSE_SECS - 0.1, text_w, view_w),
            0.0
        );

        let mid = marquee_scroll_offset(OLED_MARQUEE_PAUSE_SECS + 1.0, text_w, view_w);
        assert!((mid - OLED_MARQUEE_SPEED_PX_PER_SEC).abs() < 0.01);

        let cycle_secs = f64::from(text_w + OLED_MARQUEE_GAP_PX)
            / f64::from(OLED_MARQUEE_SPEED_PX_PER_SEC);
        let wrapped = marquee_scroll_offset(
            OLED_MARQUEE_PAUSE_SECS + cycle_secs + 0.1,
            text_w,
            view_w,
        );
        assert_eq!(wrapped, 0.0);
    }
}
