//! DigitalRetroLogic: the circuit editor and the Altair 8800 with its front
//! panel and console.
//!
//! The window opens on the main menu: projects for the editor, and the
//! machines. Development switches:
//!
//! - `DRL_DEMO=editor` opens the editor on a sample circuit;
//!   `DRL_OPEN=<project folder>` (with `DRL_CHIP=<name>`) opens a project.
//! - `DRL_DEMO=basic` boots 8K BASIC on the Altair and types a short
//!   session; `DRL_DEMO=cpm` boots CP/M from its 8" disk; `DRL_DEMO=analyzer` shows the logic analyzer; `DRL_ALTAIR=1`
//!   opens the Altair. `DRL_MEDIA=<folder>` sets where tapes and loaders are
//!   looked for (default `media/altair`).
//! - `DRL_PDP8=1` opens the PDP-8/E; `DRL_DEMO=pdp8` also loads FOCAL,1969.
//! - `DRL_IMSAI=1` opens the IMSAI 8080; `DRL_DEMO=imsai` also boots CP/M.
//! - `DRL_APPLE1=1` opens the Apple I; `DRL_DEMO=apple1` also starts
//!   Integer BASIC and types a program.
//! - `DRL_SCREENSHOT=<file.bmp>` saves a screenshot and exits.
#![forbid(unsafe_code)]
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod apple1_app;
mod edit;
mod imsai_app;
mod panel;
mod pdp8_app;
mod screenshot;
mod terminal;
mod waveform;

use edit::session::{MainMenu, MenuChoice, Session};

/// What the window shows.
enum Screen {
    Menu,
    Editor(Box<Session>),
    Altair(Box<app::AltairApp>),
    Apple1(Box<apple1_app::Apple1App>),
    Imsai(Box<imsai_app::ImsaiApp>),
    Pdp8(Box<pdp8_app::Pdp8App>),
}

struct Root {
    screen: Screen,
    menu: MainMenu,
    screenshot: Option<screenshot::Screenshot>,
}

impl Root {
    fn new(cc: &eframe::CreationContext<'_>) -> Root {
        let mut visuals = egui::Visuals::dark();
        visuals.panel_fill = edit::theme::PANEL;
        visuals.window_fill = egui::Color32::from_rgb(38, 38, 41);
        cc.egui_ctx.set_theme(egui::ThemePreference::Dark);
        cc.egui_ctx.set_visuals_of(egui::Theme::Dark, visuals);
        let demo = std::env::var("DRL_DEMO").unwrap_or_default();
        let altair = demo == "basic" || demo == "cpm" || demo == "analyzer" || std::env::var_os("DRL_ALTAIR").is_some();
        let screen = if altair {
            Screen::Altair(Box::new(app::AltairApp::new()))
        } else if demo == "pdp8" || std::env::var_os("DRL_PDP8").is_some() {
            let mut a = pdp8_app::Pdp8App::new();
            if demo == "pdp8" {
                a.demo();
            }
            Screen::Pdp8(Box::new(a))
        } else if demo == "imsai" || std::env::var_os("DRL_IMSAI").is_some() {
            let mut a = imsai_app::ImsaiApp::new();
            if demo == "imsai" {
                a.demo();
            }
            Screen::Imsai(Box::new(a))
        } else if demo == "apple1" || std::env::var_os("DRL_APPLE1").is_some() {
            let mut a = apple1_app::Apple1App::new();
            if demo == "apple1" {
                a.demo();
            }
            Screen::Apple1(Box::new(a))
        } else if let Some(s) = edit::demo::open_from_env() {
            Screen::Editor(Box::new(s))
        } else if demo == "editor" {
            edit::demo::session().map_or(Screen::Menu, |s| Screen::Editor(Box::new(s)))
        } else {
            Screen::Menu
        };
        Root {
            screen,
            menu: MainMenu::default(),
            screenshot: screenshot::Screenshot::from_env(),
        }
    }
}

impl eframe::App for Root {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        if let Some(shot) = self.screenshot.as_mut() {
            shot.tick(ui.ctx());
        }
        let back = match &mut self.screen {
            Screen::Menu => {
                match self.menu.show(ui) {
                    Some(MenuChoice::Open(s)) => self.screen = Screen::Editor(s),
                    Some(MenuChoice::Altair) => self.screen = Screen::Altair(Box::new(app::AltairApp::new())),
                    Some(MenuChoice::Apple1) => self.screen = Screen::Apple1(Box::new(apple1_app::Apple1App::new())),
                    Some(MenuChoice::Imsai) => self.screen = Screen::Imsai(Box::new(imsai_app::ImsaiApp::new())),
                    Some(MenuChoice::Pdp8) => self.screen = Screen::Pdp8(Box::new(pdp8_app::Pdp8App::new())),
                    None => {}
                }
                false
            }
            Screen::Editor(s) => edit::session::show(s, ui),
            Screen::Altair(a) => {
                eframe::App::ui(a.as_mut(), ui, frame);
                a.back
            }
            Screen::Apple1(a) => {
                a.show(ui);
                a.back
            }
            Screen::Imsai(a) => {
                a.show(ui);
                a.back
            }
            Screen::Pdp8(a) => {
                a.show(ui);
                a.back
            }
        };
        if back {
            self.screen = Screen::Menu;
        }
    }
}

fn main() -> eframe::Result {
    // DRL_WINDOW=WIDTHxHEIGHT sets the initial size (handy for checking layouts).
    let size = std::env::var("DRL_WINDOW")
        .ok()
        .and_then(|v| {
            v.split_once('x')
                .and_then(|(w, h)| Some([w.parse().ok()?, h.parse().ok()?]))
        })
        .unwrap_or([1280.0, 840.0]);
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("DigitalRetroLogic")
            .with_inner_size(size)
            .with_min_inner_size([900.0, 600.0]),
        ..Default::default()
    };
    eframe::run_native("DigitalRetroLogic", options, Box::new(|cc| Ok(Box::new(Root::new(cc)))))
}
