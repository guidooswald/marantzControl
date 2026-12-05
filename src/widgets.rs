use std::f32::consts::PI;

use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontFamily, FontId, Pos2, Rect, Response, Sense, Shape,
    Stroke, StrokeKind, Ui, Vec2,
};

use crate::protocol::{PowerState, ReceiverState};
use crate::theme::HardwarePalette;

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

pub fn oled_display(
    ui: &mut Ui,
    palette: &HardwarePalette,
    state: &ReceiverState,
    connected: bool,
    demo_mode: bool,
) {
    let desired = Vec2::new(ui.available_width(), 106.0);
    let (rect, _) = ui.allocate_exact_size(desired, Sense::hover());
    let painter = ui.painter_at(rect);

    // Recessed glass window bezel
    painter.rect(
        rect,
        CornerRadius::same(3),
        palette.oled_bg,
        Stroke::new(1.0_f32, palette.oled_border),
        StrokeKind::Inside,
    );

    // Subtle inner top bevel shadow line
    painter.line_segment(
        [
            Pos2::new(rect.left() + 2.0, rect.top() + 1.5),
            Pos2::new(rect.right() - 2.0, rect.top() + 1.5),
        ],
        Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 16)),
    );

    let pad_x = rect.left() + 11.0;
    let right_x = rect.right() - 11.0;

    // Top micro status strip inside OLED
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
    let by = rect.top() + 12.0;
    for (tag, col) in badges.iter().take(4) {
        let galley = painter.layout_no_wrap(
            tag.to_ascii_uppercase(),
            FontId::new(9.5, FontFamily::Monospace),
            *col,
        );
        let w = galley.size().x + 8.0;
        let b_rect = Rect::from_min_size(Pos2::new(bx, by - 7.0), Vec2::new(w, 14.0));
        painter.rect_stroke(
            b_rect,
            CornerRadius::same(2),
            Stroke::new(1.0_f32, col.gamma_multiply(0.55)),
            StrokeKind::Inside,
        );
        painter.galley(Pos2::new(bx + 4.0, by - 5.5), galley, *col);
        bx += w + 5.0;
    }

    if let Some(mins) = state.sleep_minutes
        && connected
    {
        painter.text(
            Pos2::new(right_x, by),
            Align2::RIGHT_CENTER,
            format!("SLP {mins}m"),
            FontId::new(9.5, FontFamily::Monospace),
            palette.accent_amber,
        );
    }

    // Main 3-line OLED readout
    let (line0, line1, line2) = if !connected {
        (
            "NO LINK".to_string(),
            "Enter M-CR510 IP or Scan LAN".to_string(),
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
            .unwrap_or_else(|| format!("VOL {:02} / {:02}", state.volume.round() as u8, state.max_volume.round() as u8));

        (l0, l1, l2)
    };

    painter.text(
        Pos2::new(pad_x, rect.top() + 36.0),
        Align2::LEFT_CENTER,
        truncate_oled(&line0, 32),
        FontId::new(11.5, FontFamily::Monospace),
        palette.oled_dim,
    );
    painter.text(
        Pos2::new(pad_x, rect.top() + 60.0),
        Align2::LEFT_CENTER,
        truncate_oled(&line1, 29),
        FontId::new(14.5, FontFamily::Monospace),
        palette.oled_text,
    );
    painter.text(
        Pos2::new(pad_x, rect.top() + 85.0),
        Align2::LEFT_CENTER,
        truncate_oled(&line2, 34),
        FontId::new(11.5, FontFamily::Monospace),
        palette.oled_dim,
    );
}

fn truncate_oled(s: &str, max_chars: usize) -> String {
    let count = s.chars().count();
    if count <= max_chars {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max_chars.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

pub fn rotary_volume_knob(
    ui: &mut Ui,
    palette: &HardwarePalette,
    volume: f32,
    max_volume: f32,
    soft_limit: u8,
    muted: bool,
    enabled: bool,
) -> Option<u8> {
    let size = Vec2::splat(164.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click_and_drag());
    let painter = ui.painter_at(rect);
    let center = rect.center();

    // Drag & scroll interaction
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

    // Angles: 225° (bottom-left, 0) clockwise to -45° (bottom-right, max)
    // Screen coordinates: +Y is down, so standard math angle -225° -> +45° clockwise.
    // Let t in [0, 1] map to screen-angle from 135° (bottom-left) clockwise through 270° (top) to 405° (bottom-right).
    let start_deg = 135.0_f32;
    let sweep_deg = 270.0_f32;
    let max_v = max_volume.max(1.0);
    let norm = (volume / max_v).clamp(0.0, 1.0);
    let soft_norm = (soft_limit as f32 / max_v).clamp(0.0, 1.0);

    // 31 radial tick marks around outer bezel
    let tick_count = 30usize;
    for i in 0..=tick_count {
        let t = i as f32 / tick_count as f32;
        let ang = (start_deg + sweep_deg * t).to_radians();
        let dir = Vec2::new(ang.cos(), ang.sin());
        let is_major = i % 5 == 0;
        let r_in = if is_major { 68.0 } else { 71.0 };
        let r_out = 76.0;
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

    // Active progress arc track
    let arc_r = 62.5;
    let steps = 48usize;
    let bg_pts: Vec<Pos2> = (0..=steps)
        .map(|i| {
            let t = i as f32 / steps as f32;
            let a = (start_deg + sweep_deg * t).to_radians();
            center + Vec2::new(a.cos(), a.sin()) * arc_r
        })
        .collect();
    painter.add(Shape::line(bg_pts, Stroke::new(2.5_f32, palette.inset_well)));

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
        painter.add(Shape::line(act_pts, Stroke::new(2.5_f32, arc_col)));
    }

    // Machined aluminum knob body
    let knob_r = 54.0;
    painter.circle_filled(center + Vec2::new(0.0, 2.0), knob_r + 1.5, palette.knob_rim_dark);
    painter.circle_filled(center, knob_r, palette.knob_body);
    painter.circle_stroke(center, knob_r, Stroke::new(1.2_f32, palette.knob_rim_light));
    painter.circle_stroke(center, knob_r - 3.5, Stroke::new(1.0_f32, palette.border_subtle));

    // Chamfered pointer line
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
        [center + ptr_dir * 34.0, center + ptr_dir * (knob_r - 5.0)],
        Stroke::new(2.4_f32, ptr_col),
    );

    // Center recessed numeric readout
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
        center - Vec2::new(0.0, 4.0),
        Align2::CENTER_CENTER,
        readout,
        FontId::new(22.0, FontFamily::Monospace),
        readout_col,
    );
    painter.text(
        center + Vec2::new(0.0, 16.0),
        Align2::CENTER_CENTER,
        format!("/ {}", max_volume.round() as u8),
        FontId::new(10.0, FontFamily::Monospace),
        palette.text_muted,
    );

    // Subtle 0 / MAX labels at arc endpoints
    let left_ang = (start_deg - 10.0).to_radians();
    let right_ang = (start_deg + sweep_deg + 10.0).to_radians();
    let _ = PI;
    painter.text(
        center + Vec2::new(left_ang.cos(), left_ang.sin()) * 73.0,
        Align2::CENTER_CENTER,
        "MIN",
        FontId::new(8.5, FontFamily::Monospace),
        palette.text_muted,
    );
    painter.text(
        center + Vec2::new(right_ang.cos(), right_ang.sin()) * 73.0,
        Align2::CENTER_CENTER,
        "MAX",
        FontId::new(8.5, FontFamily::Monospace),
        palette.text_muted,
    );

    new_vol
}

pub fn hardware_source_button(
    ui: &mut Ui,
    palette: &HardwarePalette,
    label: &str,
    sublabel: &str,
    active: bool,
    enabled: bool,
) -> Response {
    let desired = Vec2::new(ui.available_width(), 54.0);
    let (rect, response) = ui.allocate_exact_size(desired, Sense::click());
    let painter = ui.painter_at(rect);

    let bg = if !enabled {
        palette.inset_well
    } else if active {
        palette.control_hover
    } else if response.hovered() {
        palette.control_hover
    } else {
        palette.control_face
    };

    let stroke_col = if active && enabled {
        palette.accent_brass
    } else if response.hovered() && enabled {
        palette.accent_brass.gamma_multiply(0.65)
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

    // Top illuminated indicator bar when active
    if active && enabled {
        let bar = Rect::from_min_max(
            Pos2::new(rect.left() + 1.0, rect.top() + 1.0),
            Pos2::new(rect.right() - 1.0, rect.top() + 4.0),
        );
        painter.rect_filled(bar, CornerRadius::ZERO, palette.accent_amber);
    }

    let title_col = if !enabled {
        palette.text_muted
    } else if active {
        palette.text_primary
    } else {
        palette.text_primary.gamma_multiply(0.9)
    };

    painter.text(
        Pos2::new(rect.left() + 10.0, rect.center().y - 7.0),
        Align2::LEFT_CENTER,
        label,
        FontId::new(13.0, FontFamily::Proportional),
        title_col,
    );
    painter.text(
        Pos2::new(rect.left() + 10.0, rect.center().y + 10.0),
        Align2::LEFT_CENTER,
        sublabel,
        FontId::new(10.0, FontFamily::Monospace),
        palette.text_muted,
    );

    response
}

pub fn rocker_switch(
    ui: &mut Ui,
    palette: &HardwarePalette,
    label: &str,
    active: bool,
    led_color: Color32,
    enabled: bool,
) -> bool {
    let desired = Vec2::new(ui.available_width().min(185.0), 34.0);
    let (rect, response) = ui.allocate_exact_size(desired, Sense::click());
    let painter = ui.painter_at(rect);

    let bg = if !enabled {
        palette.inset_well
    } else if active || response.hovered() {
        palette.control_hover
    } else {
        palette.control_face
    };
    let border = if active && enabled {
        led_color.gamma_multiply(0.8)
    } else if response.hovered() && enabled {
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

    painter.text(
        Pos2::new(rect.left() + 26.0, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        FontId::new(12.0, FontFamily::Proportional),
        if enabled {
            palette.text_primary
        } else {
            palette.text_muted
        },
    );

    enabled && response.clicked()
}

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
    let mut updated: Option<i8> = None;

    ui.horizontal(|ui| {
        ui.allocate_ui_with_layout(
            Vec2::new(84.0, 28.0),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                ui.label(
                    egui::RichText::new(label)
                        .size(12.0)
                        .color(if enabled {
                            palette.text_primary
                        } else {
                            palette.text_muted
                        }),
                );
            },
        );

        let track_w = (ui.available_width() - 68.0).max(110.0);
        let (rect, response) = ui.allocate_exact_size(Vec2::new(track_w, 28.0), Sense::click_and_drag());
        let painter = ui.painter_at(rect);

        let span = (max - min) as f32;
        let norm = ((value - min) as f32 / span).clamp(0.0, 1.0);
        let pad = 10.0;
        let left_x = rect.left() + pad;
        let right_x = rect.right() - pad;
        let usable = (right_x - left_x).max(1.0);
        let cy = rect.center().y;
        let center_x = left_x + usable * 0.5;
        let thumb_x = left_x + usable * norm;

        if enabled {
            if response.double_clicked() {
                if value != 0 {
                    updated = Some(0);
                }
            } else if (response.clicked() || response.dragged())
                && let Some(pos) = response.interact_pointer_pos()
            {
                let t = ((pos.x - left_x) / usable).clamp(0.0, 1.0);
                let v = (min as f32 + t * span).round() as i8;
                if v != value {
                    updated = Some(v);
                }
            } else if response.hovered() {
                let scroll = ui.input(|i| i.raw_scroll_delta.y);
                if scroll.abs() > 0.5 {
                    let step = if scroll > 0.0 { 1 } else { -1 };
                    let v = (value + step).clamp(min, max);
                    if v != value {
                        updated = Some(v);
                    }
                }
            }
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

        // Center detent tick
        painter.line_segment(
            [Pos2::new(center_x, cy - 8.0), Pos2::new(center_x, cy + 8.0)],
            Stroke::new(1.2_f32, palette.text_muted),
        );

        // Active bar from center to thumb
        if enabled {
            let (fill_l, fill_r) = if thumb_x >= center_x {
                (center_x, thumb_x)
            } else {
                (thumb_x, center_x)
            };
            if (fill_r - fill_l) > 1.0 {
                let fill_rect =
                    Rect::from_min_max(Pos2::new(fill_l, cy - 2.0), Pos2::new(fill_r, cy + 2.0));
                painter.rect_filled(fill_rect, CornerRadius::ZERO, palette.accent_brass);
            }
        }

        // Machined rectangular thumb cap
        let thumb_rect = Rect::from_center_size(Pos2::new(thumb_x, cy), Vec2::new(11.0, 18.0));
        painter.rect(
            thumb_rect,
            CornerRadius::same(2),
            if enabled {
                palette.control_hover
            } else {
                palette.deck_panel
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
            [
                Pos2::new(thumb_x, cy - 5.0),
                Pos2::new(thumb_x, cy + 5.0),
            ],
            Stroke::new(
                1.2_f32,
                if enabled {
                    palette.accent_amber
                } else {
                    palette.text_muted
                },
            ),
        );

        ui.allocate_ui_with_layout(
            Vec2::new(58.0, 28.0),
            egui::Layout::right_to_left(egui::Align::Center),
            |ui| {
                ui.label(
                    egui::RichText::new(readout)
                        .monospace()
                        .size(12.0)
                        .color(if enabled {
                            palette.text_primary
                        } else {
                            palette.text_muted
                        }),
                );
            },
        );
    });

    updated
}
