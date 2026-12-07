//! Windows native window chrome helpers: themed DWM titlebars and runtime window icon.
//!
//! `eframe` provides cross-platform window creation via `winit`, which defaults to a black/white
//! titlebar and a generic `"e"` icon unless overridden. This module generates the Marantz M-CR510
//! rotary-dial icon as raw RGBA pixels for `ViewportBuilder::with_icon` and calls Windows 11's
//! Desktop Window Manager (`dwmapi.dll` -> `DwmSetWindowAttribute`) so the native caption bar,
//! title text, and border match the active [`HardwarePalette`] (`Graphite` or `Silver`).

use eframe::egui::{self, Color32};

use crate::theme::HardwarePalette;

/// Edge length (in pixels) of the runtime titlebar/taskbar window icon.
const APP_ICON_SIZE: u32 = 64;

/// Packs an `egui::Color32` into a Win32 `COLORREF` (`0x00BBGGRR`, ignoring alpha).
pub fn colorref(c: Color32) -> u32 {
    u32::from(c.r()) | (u32::from(c.g()) << 8) | (u32::from(c.b()) << 16)
}

/// Renders the Marantz M-CR510 rotary-dial emblem as a 64x64 top-down RGBA [`egui::IconData`].
///
/// This mirrors the procedural `.ico` artwork embedded into the executable by `build.rs` so the
/// running application window titlebar, Alt-Tab switcher, and taskbar button share one consistent
/// visual identity instead of falling back to `eframe`'s default white `"e"` icon.
pub fn app_icon_data() -> egui::IconData {
    let size = APP_ICON_SIZE;
    let mut rgba = Vec::with_capacity((size * size * 4) as usize);

    let s = size as f32;
    let cx = (s - 1.0) * 0.5;
    let cy = (s - 1.0) * 0.5;
    let half = s * 0.47;
    let corner = s * 0.16;

    // 1 o'clock pointer vector in top-down screen space (+X right, -Y up -> 60 deg CW from +X is +60 above +X).
    let angle = 60.0_f32.to_radians();
    let nx = angle.cos();
    let ny = -angle.sin();

    // `egui::IconData` expects rows ordered top-to-bottom in `[R, G, B, A]` byte order.
    for row in 0..size {
        let py = row as f32;
        for col in 0..size {
            let px = col as f32;

            // Signed distance to a rounded square centered at (cx, cy).
            let dx = (px - cx).abs() - (half - corner);
            let dy = (py - cy).abs() - (half - corner);
            let outside_dist = (dx.max(0.0).powi(2) + dy.max(0.0).powi(2)).sqrt()
                + dx.max(dy).min(0.0)
                - corner;

            if outside_dist > 0.75 {
                rgba.extend_from_slice(&[0, 0, 0, 0]);
                continue;
            }

            // Soft 1.5 px edge feathering for crisp anti-aliased corners at 16/24/32 px DPI scaling.
            let alpha = if outside_dist > -0.75 {
                ((-outside_dist + 0.75) / 1.5).clamp(0.0, 1.0)
            } else {
                1.0
            };

            let r_dist = ((px - cx).powi(2) + (py - cy).powi(2)).sqrt();
            let ring_outer = s * 0.34;
            let ring_inner = s * 0.27;
            let inner_disc = s * 0.24;

            // Base anodized graphite chassis (`#161513`).
            let mut r = 0x16_u8;
            let mut g = 0x15_u8;
            let mut b = 0x13_u8;

            // Subtle machined outer chassis bevel (`#38342E`).
            if outside_dist > -s * 0.045 {
                r = 0x38;
                g = 0x34;
                b = 0x2E;
            }

            // Champagne gold bezel ring (`#C8A96E`) framing the machined inner dial (`#26231F`).
            if r_dist <= ring_outer && r_dist >= ring_inner {
                r = 0xC8;
                g = 0xA9;
                b = 0x6E;
            } else if r_dist < inner_disc {
                r = 0x26;
                g = 0x23;
                b = 0x1F;
            }

            // Illuminated amber pointer notch (`#E09132`) at the 1 o'clock dial position.
            let vx = px - cx;
            let vy = py - cy;
            let proj = vx * nx + vy * ny;
            let perp = (vx * (-ny) + vy * nx).abs();
            if proj >= s * 0.08 && proj <= s * 0.23 && perp <= (s * 0.025).max(0.9) {
                r = 0xE0;
                g = 0x91;
                b = 0x32;
            }

            let a = (alpha * 255.0).round() as u8;
            rgba.extend_from_slice(&[r, g, b, a]);
        }
    }

    egui::IconData {
        rgba,
        width: size,
        height: size,
    }
}

/// Applies the active [`HardwarePalette`] colors to the native Windows titlebar and border via DWM.
///
/// Uses Windows 11 DWM attributes (`DWMWA_USE_IMMERSIVE_DARK_MODE`, `DWMWA_BORDER_COLOR`,
/// `DWMWA_CAPTION_COLOR`, `DWMWA_TEXT_COLOR`). Older Windows 10 builds cleanly ignore unsupported
/// attributes (`34`, `35`, `36`) while still honoring dark-mode attribute `20`.
#[cfg(target_os = "windows")]
pub fn apply_window_theme(handle: &impl raw_window_handle::HasWindowHandle, palette: &HardwarePalette) {
    use std::ffi::c_void;
    use std::mem::size_of;

    use raw_window_handle::RawWindowHandle;

    // Win32 `DWMWINDOWATTRIBUTE` constants from `dwmapi.h`.
    const DWMWA_USE_IMMERSIVE_DARK_MODE: u32 = 20;
    const DWMWA_BORDER_COLOR: u32 = 34;
    const DWMWA_CAPTION_COLOR: u32 = 35;
    const DWMWA_TEXT_COLOR: u32 = 36;

    #[link(name = "dwmapi")]
    unsafe extern "system" {
        fn DwmSetWindowAttribute(
            hwnd: isize,
            dw_attribute: u32,
            pv_attribute: *const c_void,
            cb_attribute: u32,
        ) -> i32;
    }

    let Ok(win_handle) = handle.window_handle() else {
        return;
    };
    let RawWindowHandle::Win32(win32) = win_handle.as_raw() else {
        return;
    };

    let hwnd = win32.hwnd.get();
    let use_dark: i32 = i32::from(palette.is_dark);
    let caption_col = colorref(palette.chassis_bg);
    let text_col = colorref(palette.text_primary);
    let border_col = colorref(palette.border_hairline);

    // SAFETY: `hwnd` is a valid live Win32 window handle borrowed from `HasWindowHandle`, and each
    // attribute pointer points to a properly aligned stack `i32`/`u32` whose exact byte size is passed.
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&raw const use_dark).cast::<c_void>(),
            size_of::<i32>() as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_CAPTION_COLOR,
            (&raw const caption_col).cast::<c_void>(),
            size_of::<u32>() as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_TEXT_COLOR,
            (&raw const text_col).cast::<c_void>(),
            size_of::<u32>() as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_BORDER_COLOR,
            (&raw const border_col).cast::<c_void>(),
            size_of::<u32>() as u32,
        );
    }
}

/// Non-Windows stub so the codebase stays portable across platforms without conditional callers.
#[cfg(not(target_os = "windows"))]
pub fn apply_window_theme(
    _handle: &impl raw_window_handle::HasWindowHandle,
    _palette: &HardwarePalette,
) {
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colorref_packs_rgb_into_win32_bgr_order() {
        let graphite = HardwarePalette::from_kind(crate::config::ThemeKind::Graphite);
        let silver = HardwarePalette::from_kind(crate::config::ThemeKind::Silver);

        assert_eq!(colorref(graphite.chassis_bg), 0x0013_1516);
        assert_eq!(colorref(silver.chassis_bg), 0x00DB_E3E7);
    }

    #[test]
    fn app_icon_has_expected_dimensions_and_features() {
        let icon = app_icon_data();
        assert_eq!(icon.width, 64);
        assert_eq!(icon.height, 64);
        assert_eq!(icon.rgba.len(), 64 * 64 * 4);

        let pixel = |x: u32, y: u32| -> [u8; 4] {
            let idx = ((y * 64 + x) * 4) as usize;
            [
                icon.rgba[idx],
                icon.rgba[idx + 1],
                icon.rgba[idx + 2],
                icon.rgba[idx + 3],
            ]
        };

        // Rounded outer corners must be transparent; dead center must be opaque dial metal.
        assert_eq!(pixel(0, 0)[3], 0);
        assert_eq!(pixel(32, 32)[3], 255);

        // Verify presence of both champagne gold bezel ring (`#C8A96E`) and 1 o'clock amber pointer (`#E09132`).
        let mut saw_gold_ring = false;
        let mut saw_upper_right_amber = false;
        for y in 0..64 {
            for x in 0..64 {
                let [r, g, b, a] = pixel(x, y);
                if a == 255 && r == 0xC8 && g == 0xA9 && b == 0x6E {
                    saw_gold_ring = true;
                }
                if a == 255 && r == 0xE0 && g == 0x91 && b == 0x32 && x > 32 && y < 32 {
                    saw_upper_right_amber = true;
                }
            }
        }
        assert!(saw_gold_ring, "expected champagne gold bezel ring pixels");
        assert!(
            saw_upper_right_amber,
            "expected amber 1 o'clock indicator pixels in upper-right quadrant"
        );
    }
}
