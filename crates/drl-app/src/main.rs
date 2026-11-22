//! DigitalRetroLogic: the Altair 8800 with its front panel and console.
//!
//! `DRL_MEDIA=<folder>` sets where tapes and loaders are looked for
//! (default `media/altair`); `DRL_DEMO=basic` boots 8K BASIC and types a
//! short session; `DRL_SCREENSHOT=<file.bmp>` saves a screenshot and exits.
#![forbid(unsafe_code)]
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod panel;
mod screenshot;
mod terminal;
mod waveform;

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("DigitalRetroLogic — Altair 8800")
            .with_inner_size([1060.0, 820.0])
            .with_min_inner_size([900.0, 700.0]),
        ..Default::default()
    };
    eframe::run_native(
        "DigitalRetroLogic",
        options,
        Box::new(|cc| Ok(Box::new(app::AltairApp::new(cc)))),
    )
}
