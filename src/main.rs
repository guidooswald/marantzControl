#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod config;
mod discovery;
mod protocol;
mod telnet;
mod theme;
mod widgets;

use std::fs;
use std::sync::Arc;

use eframe::egui::{self, FontData, FontDefinitions, FontFamily, ViewportBuilder};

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

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: ViewportBuilder::default()
            .with_title("Marantz M-CR510 Control")
            .with_inner_size([1060.0, 680.0])
            .with_min_inner_size([920.0, 590.0]),
        ..Default::default()
    };

    eframe::run_native(
        "Marantz M-CR510 Control",
        options,
        Box::new(|cc| {
            load_industrial_fonts(&cc.egui_ctx);
            Ok(Box::new(app::MarantzApp::new(cc)))
        }),
    )
}
