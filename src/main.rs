//! Entry point and native desktop shell configuration for Marantz M-CR510 Control.
//!
//! Configures the Windows GUI subsystem, parses optional CLI testing/automation flags, loads
//! native Windows system fonts (`Bahnschrift` + `Consolas`), embeds the procedural Marantz dial
//! window icon, and launches the `eframe` event loop.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod config;
mod discovery;
mod http_api;
mod protocol;
mod radio_browser;
mod relay;
mod telnet;
mod theme;
mod upnp;
mod widgets;
mod win_chrome;

use std::env;
use std::fs;
use std::sync::Arc;

use config::ThemeKind;
use eframe::egui::{self, FontData, FontDefinitions, FontFamily, ViewportBuilder};

#[derive(Debug, Clone, Default)]
pub struct LaunchOptions {
    pub demo: bool,
    pub theme_override: Option<ThemeKind>,
    pub tab_override: Option<String>,
    pub screenshot_path: Option<String>,
}

impl LaunchOptions {
    fn from_args() -> Self {
        let mut opts = Self::default();
        let args: Vec<String> = env::args().skip(1).collect();
        let mut i = 0;
        while i < args.len() {
            match args[i].as_str() {
                "--demo" => opts.demo = true,
                "--theme" => {
                    if let Some(val) = args.get(i + 1) {
                        match val.to_ascii_lowercase().as_str() {
                            "graphite" | "dark" => opts.theme_override = Some(ThemeKind::Graphite),
                            "silver" | "light" => opts.theme_override = Some(ThemeKind::Silver),
                            _ => {}
                        }
                        i += 1;
                    }
                }
                "--tab" => {
                    if let Some(val) = args.get(i + 1) {
                        opts.tab_override = Some(val.to_ascii_lowercase());
                        i += 1;
                    }
                }
                "--screenshot" => {
                    if let Some(val) = args.get(i + 1) {
                        opts.screenshot_path = Some(val.clone());
                        i += 1;
                    }
                }
                _ => {}
            }
            i += 1;
        }
        opts
    }
}

fn load_industrial_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();

    if let Ok(bytes) = fs::read(r"C:\Windows\Fonts\bahnschrift.ttf") {
        fonts
            .font_data
            .insert("bahnschrift".to_owned(), Arc::new(FontData::from_owned(bytes)));
        fonts
            .families
            .entry(FontFamily::Proportional)
            .or_default()
            .insert(0, "bahnschrift".to_owned());
    }

    if let Ok(bytes) = fs::read(r"C:\Windows\Fonts\consola.ttf") {
        fonts
            .font_data
            .insert("consolas".to_owned(), Arc::new(FontData::from_owned(bytes)));
        fonts
            .families
            .entry(FontFamily::Monospace)
            .or_default()
            .insert(0, "consolas".to_owned());
    }

    ctx.set_fonts(fonts);
}

/// Default main viewport width in logical pixels (compact mini-controller footprint).
pub const DEFAULT_WINDOW_WIDTH: f32 = 820.0;
/// Default main viewport height when the bottom Console drawer is collapsed.
pub const DEFAULT_WINDOW_HEIGHT: f32 = 508.0;
/// Extra vertical viewport height added/subtracted when expanding or collapsing the Console drawer.
pub const CONSOLE_DRAWER_HEIGHT: f32 = 210.0;
/// Minimum resizable width ensuring the 4 workspace tabs + Setup button never clip.
pub const MIN_WINDOW_WIDTH: f32 = 760.0;
/// Minimum resizable height preserving a scrollbar-free Left Deck and workspace tabs.
pub const MIN_WINDOW_HEIGHT: f32 = 496.0;
/// Default separate Web Radio Browser viewport width.
pub const RADIO_WINDOW_WIDTH: f32 = 960.0;
/// Default separate Web Radio Browser viewport height.
pub const RADIO_WINDOW_HEIGHT: f32 = 620.0;
/// Minimum resizable Web Radio Browser viewport width.
pub const RADIO_MIN_WIDTH: f32 = 780.0;
/// Minimum resizable Web Radio Browser viewport height.
pub const RADIO_MIN_HEIGHT: f32 = 500.0;

fn main() -> eframe::Result<()> {
    let launch_opts = LaunchOptions::from_args();
    let radio_screenshot =
        launch_opts.tab_override.as_deref() == Some("radio") && launch_opts.screenshot_path.is_some();
    let (initial_width, initial_height) = if radio_screenshot {
        (RADIO_WINDOW_WIDTH, RADIO_WINDOW_HEIGHT)
    } else if launch_opts.tab_override.as_deref() == Some("console") {
        (DEFAULT_WINDOW_WIDTH, DEFAULT_WINDOW_HEIGHT + CONSOLE_DRAWER_HEIGHT)
    } else {
        (DEFAULT_WINDOW_WIDTH, DEFAULT_WINDOW_HEIGHT)
    };

    let options = eframe::NativeOptions {
        viewport: ViewportBuilder::default()
            .with_title(format!("Marantz M-CR510 Control · v{}", env!("APP_VERSION_SHORT")))
            .with_icon(Arc::new(win_chrome::app_icon_data()))
            .with_inner_size([initial_width, initial_height])
            .with_min_inner_size([MIN_WINDOW_WIDTH, MIN_WINDOW_HEIGHT]),
        ..Default::default()
    };

    eframe::run_native(
        "Marantz M-CR510 Control",
        options,
        Box::new(move |cc| {
            load_industrial_fonts(&cc.egui_ctx);
            Ok(Box::new(app::MarantzApp::new(cc, launch_opts)))
        }),
    )
}
