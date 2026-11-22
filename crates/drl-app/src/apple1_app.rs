//! The Apple I window: its 40×24 screen and keyboard, with the 6502 either
//! simulated or at transistor level.
//!
//! The Woz Monitor and Integer BASIC are looked up in `DRL_MEDIA_APPLE1`
//! (default `media/apple1`): `wozmon.bin`, `apple1basic.bin`. The Visual
//! 6502 netlist in `DRL_MEDIA_VISUAL6502` (default `media/visual6502`).

use std::path::PathBuf;
use std::time::Instant;

use egui::{Color32, CornerRadius, FontId, RichText, Sense, vec2};

use drl_machines::apple1::{Apple1, BASIC, CLOCK_HZ};

/// Screen size.
const COLS: usize = 40;
const ROWS: usize = 24;

fn dir(var: &str, default: &str) -> PathBuf {
    std::env::var_os(var).map_or_else(|| PathBuf::from(default), PathBuf::from)
}

/// The Apple I's screen: characters scroll up; no lower case.
#[derive(Default)]
struct Screen {
    lines: Vec<String>,
}

impl Screen {
    fn put(&mut self, s: &str) {
        if self.lines.is_empty() {
            self.lines.push(String::new());
        }
        for c in s.chars() {
            if c == '\n' {
                self.lines.push(String::new());
            } else {
                if self.lines.last().is_some_and(|l| l.len() >= COLS) {
                    self.lines.push(String::new());
                }
                if let Some(l) = self.lines.last_mut() {
                    l.push(c);
                }
            }
        }
        let extra = self.lines.len().saturating_sub(ROWS);
        self.lines.drain(..extra);
    }
}

/// The Apple I window.
pub struct Apple1App {
    m: Option<Apple1>,
    screen: Screen,
    message: String,
    focus: bool,
    transistors: bool,
    last: Instant,
    /// Asks to go back to the main menu.
    pub back: bool,
}

impl Apple1App {
    /// An Apple I, powered up with the simulated 6502.
    pub fn new() -> Apple1App {
        let mut a = Apple1App {
            m: None,
            screen: Screen::default(),
            message: String::new(),
            focus: true,
            transistors: false,
            last: Instant::now(),
            back: false,
        };
        a.power_up();
        a
    }

    fn power_up(&mut self) {
        let media = dir("DRL_MEDIA_APPLE1", "media/apple1");
        let Ok(mon) = std::fs::read(media.join("wozmon.bin")) else {
            self.m = None;
            self.message = format!(
                "The Woz Monitor is Apple's and is not included: put wozmon.bin (256 bytes) in {}",
                media.display()
            );
            return;
        };
        let m = if self.transistors {
            match Apple1::with_transistors(&mon, &dir("DRL_MEDIA_VISUAL6502", "media/visual6502")) {
                Ok(m) => m,
                Err(e) => {
                    self.message = format!("No transistor-level 6502: {e}");
                    self.transistors = false;
                    Apple1::new(&mon)
                }
            }
        } else {
            Apple1::new(&mon)
        };
        self.m = Some(m);
        self.screen = Screen::default();
        self.message = if self.transistors {
            "6502 at transistor level (Visual 6502 netlist): a few thousand cycles a second".into()
        } else {
            "Woz Monitor: type an address (FF00), a range (FF00.FF0F), or 300: A9 C1 ... then 300R".into()
        };
    }

    /// Starts Integer BASIC and types a short program (for screenshots).
    pub fn demo(&mut self) {
        if let Some(m) = self.m.as_mut() {
            m.run_cycles(200_000);
        }
        self.load_basic();
        if let Some(m) = self.m.as_mut() {
            m.type_str("PRINT \"HELLO FROM 1976\"\n10 FOR I=1 TO 8\n20 PRINT I*I;\" \";\n30 NEXT I\n40 END\nRUN\n");
        }
    }

    fn load_basic(&mut self) {
        let media = dir("DRL_MEDIA_APPLE1", "media/apple1");
        match (std::fs::read(media.join("apple1basic.bin")), self.m.as_mut()) {
            (Ok(b), Some(m)) => {
                m.load(BASIC, &b);
                m.type_str("E000R\n");
                self.message = "Integer BASIC loaded at E000 and started (E000R). Programs end with END.".into();
            }
            (Err(_), _) => {
                self.message = format!(
                    "Integer BASIC is Apple's and is not included: put apple1basic.bin (4 KiB) in {}",
                    media.display()
                );
            }
            _ => {}
        }
    }

    fn run(&mut self) {
        let dt = self.last.elapsed().as_secs_f64().min(0.05);
        self.last = Instant::now();
        let Some(m) = self.m.as_mut() else { return };
        if m.transistors() {
            // As much as fits in a frame.
            let start = Instant::now();
            while start.elapsed().as_millis() < 12 {
                m.run_cycles(100);
            }
        } else {
            m.run_cycles((dt * CLOCK_HZ as f64) as u64);
        }
        let out = m.take_output();
        if !out.is_empty() {
            self.screen.put(&out);
        }
    }

    fn keys(&mut self, ui: &egui::Ui) {
        let Some(m) = self.m.as_mut() else { return };
        let events = ui.input(|i| i.events.clone());
        for e in events {
            match e {
                egui::Event::Text(t) => m.type_str(&t),
                egui::Event::Key {
                    key: egui::Key::Enter,
                    pressed: true,
                    ..
                } => m.type_str("\n"),
                egui::Event::Key {
                    key: egui::Key::Backspace,
                    pressed: true,
                    ..
                } => m.type_str("_"),
                egui::Event::Key {
                    key: egui::Key::Escape,
                    pressed: true,
                    ..
                } => m.type_str("\u{1b}"),
                _ => {}
            }
        }
    }

    /// Draws the window.
    pub fn show(&mut self, ui: &mut egui::Ui) {
        self.run();
        egui::CentralPanel::default().show(ui, |ui| {
            ui.horizontal(|ui| {
                if ui.button("\u{25c2} Main menu").clicked() {
                    self.back = true;
                }
                ui.separator();
                ui.label(RichText::new("APPLE I").strong());
                ui.separator();
                if ui.button("RESET").clicked()
                    && let Some(m) = self.m.as_mut()
                {
                    m.reset();
                }
                if ui.button("Load Integer BASIC").clicked() {
                    self.load_basic();
                }
                if ui.button("Clear screen").clicked() {
                    self.screen = Screen::default();
                }
                let mut t = self.transistors;
                if ui
                    .checkbox(&mut t, "6502 at transistor level")
                    .on_hover_text("The Visual 6502 netlist, switched transistor by transistor (slow)")
                    .changed()
                {
                    self.transistors = t;
                    self.power_up();
                }
                if let Some(m) = &self.m {
                    ui.label(RichText::new(format!("{} cycles", m.cycles)).weak());
                }
            });
            ui.label(RichText::new(&self.message).weak());
            ui.add_space(6.0);
            let font = FontId::monospace(18.0);
            let glyph = ui.fonts_mut(|f| f.glyph_width(&font, 'M'));
            let line_h = 22.0;
            let size = vec2(glyph * COLS as f32 + 24.0, line_h * ROWS as f32 + 16.0);
            let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
            if resp.clicked() {
                self.focus = true;
            } else if ui.input(|i| i.pointer.any_click()) && !resp.hovered() {
                self.focus = false;
            }
            let p = ui.painter_at(rect);
            p.rect_filled(rect, CornerRadius::same(4), Color32::from_rgb(4, 10, 6));
            let green = Color32::from_rgb(120, 255, 150);
            for (row, line) in self.screen.lines.iter().enumerate() {
                p.text(
                    rect.min + vec2(12.0, 8.0 + row as f32 * line_h),
                    egui::Align2::LEFT_TOP,
                    line,
                    font.clone(),
                    green,
                );
            }
            // The Apple I's cursor: a blinking @.
            let row = self.screen.lines.len().saturating_sub(1);
            let col = self.screen.lines.last().map_or(0, String::len);
            if ((ui.input(|i| i.time) * 2.0) as u64).is_multiple_of(2) {
                p.text(
                    rect.min + vec2(12.0 + col as f32 * glyph, 8.0 + row as f32 * line_h),
                    egui::Align2::LEFT_TOP,
                    "@",
                    font.clone(),
                    green,
                );
            }
            if self.focus {
                self.keys(ui);
            } else {
                p.text(
                    rect.right_bottom() - vec2(8.0, 6.0),
                    egui::Align2::RIGHT_BOTTOM,
                    "click to type",
                    FontId::proportional(11.0),
                    Color32::from_gray(110),
                );
            }
        });
        ui.ctx().request_repaint();
    }
}
