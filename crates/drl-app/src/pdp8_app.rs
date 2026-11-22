//! The PDP-8/E window: its front panel (address and data lamps, the
//! register selector, the twelve switch register keys in groups of three,
//! the control keys) and an ASR-33 teletype printing on paper.
//!
//! Tapes are looked up in `DRL_MEDIA_PDP8` (default `media/pdp8`):
//! `dec-08-ajae-pb` is FOCAL,1969.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::time::Instant;

use egui::{Align2, Color32, CornerRadius, FontId, Pos2, Rect, RichText, Sense, Ui, pos2, vec2};

use drl_machines::pdp8::{Key, Machine};

const PANEL: Color32 = Color32::from_rgb(70, 38, 22);
const PANEL_DARK: Color32 = Color32::from_rgb(40, 22, 14);
const ORANGE: Color32 = Color32::from_rgb(232, 122, 38);
const AMBER: Color32 = Color32::from_rgb(242, 196, 110);
const LIT: Color32 = Color32::from_rgb(255, 214, 120);
const UNLIT: Color32 = Color32::from_rgb(60, 40, 24);
const LABEL: Color32 = Color32::from_rgb(240, 226, 206);
const PAPER: Color32 = Color32::from_rgb(244, 238, 214);
const INK: Color32 = Color32::from_rgb(36, 34, 40);
/// The ASR-33's line.
const COLUMNS: usize = 72;
/// Lines kept on the paper shown.
const LINES: usize = 24;
/// FOCAL,1969.
const FOCAL: &str = "dec-08-ajae-pb";

fn media() -> PathBuf {
    std::env::var_os("DRL_MEDIA_PDP8").map_or_else(|| PathBuf::from("media/pdp8"), PathBuf::from)
}

/// Which register the display lamps show (the 8/E's rotary switch).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Show {
    Ac,
    Md,
    Mq,
}

/// The paper in the teletype.
#[derive(Default)]
struct Paper {
    lines: Vec<String>,
    col: usize,
}

impl Paper {
    fn put(&mut self, s: &str) {
        if self.lines.is_empty() {
            self.lines.push(String::new());
        }
        for c in s.chars() {
            match c {
                '\r' => self.col = 0,
                '\n' => self.lines.push(String::new()),
                '\u{7}' => {}
                c if (' '..='~').contains(&c) => {
                    if self.col >= COLUMNS {
                        self.lines.push(String::new());
                        self.col = 0;
                    }
                    if let Some(l) = self.lines.last_mut() {
                        while l.chars().count() < self.col {
                            l.push(' ');
                        }
                        if l.chars().count() == self.col {
                            l.push(c);
                        } else {
                            // Overstrike: the newer character shows.
                            let mut v: Vec<char> = l.chars().collect();
                            v[self.col] = c;
                            *l = v.into_iter().collect();
                        }
                    }
                    self.col += 1;
                }
                _ => {}
            }
        }
        let extra = self.lines.len().saturating_sub(200);
        self.lines.drain(..extra);
    }
}

fn lamp(p: &egui::Painter, c: Pos2, on: bool) {
    p.circle_filled(c, 6.0, PANEL_DARK);
    p.circle_filled(c, 4.6, if on { LIT } else { UNLIT });
}

/// The PDP-8/E window.
pub struct Pdp8App {
    m: Machine,
    paper: Paper,
    show: Show,
    focus: bool,
    full_speed: bool,
    message: String,
    last: Instant,
    /// Lines a demo types, one at each prompt.
    script: VecDeque<String>,
    /// The last characters printed.
    tail: String,
    /// Asks to go back to the main menu.
    pub back: bool,
}

impl Pdp8App {
    /// A PDP-8/E with 8K, halted.
    pub fn new() -> Pdp8App {
        Pdp8App {
            m: Machine::new(8),
            paper: Paper::default(),
            show: Show::Ac,
            focus: true,
            full_speed: false,
            message: "Load FOCAL,1969 (or a BIN tape), or key a program in: switches, ADDR LOAD, DEP...".into(),
            last: Instant::now(),
            script: VecDeque::new(),
            tail: String::new(),
            back: false,
        }
    }

    fn load_focal(&mut self) {
        let path = media().join(FOCAL);
        match std::fs::read(&path) {
            Ok(tape) => {
                self.m = Machine::new(8);
                self.paper = Paper::default();
                match self.m.load_tape(&tape) {
                    Ok(n) => {
                        self.m.start(0o200);
                        self.message = format!(
                            "FOCAL,1969 read from the BIN tape ({n} words), started at 0200. Try TYPE FSQT(2) or 1.1 FOR I=1,5; TYPE I*I,! then GO."
                        );
                    }
                    Err(e) => self.message = format!("{FOCAL}: {e}"),
                }
            }
            Err(_) => {
                self.message = format!("Put FOCAL,1969 ({FOCAL}) in {}", media().display());
            }
        }
    }

    /// Loads FOCAL and types a short program (for screenshots).
    pub fn demo(&mut self) {
        self.load_focal();
        self.full_speed = true;
        for l in [
            "TYPE FSQT(2),!",
            "1.1 FOR I=1,6; TYPE I, I*I, FEXP(I),!",
            "1.2 TYPE \"FOCAL,1969 ON A PDP-8/E\",!",
            "GO",
        ] {
            self.script.push_back(l.to_string());
        }
    }

    fn run(&mut self) {
        let dt = self.last.elapsed().as_secs_f64().min(0.05);
        self.last = Instant::now();
        let ns = if self.full_speed {
            200_000_000
        } else {
            (dt * 1e9) as u64
        };
        self.m.run_for(ns);
        let out = self.m.take_output();
        if !out.is_empty() {
            self.paper.put(&out);
            self.tail.push_str(&out);
            let cut = self.tail.len().saturating_sub(16);
            self.tail.drain(..cut);
        }
        // A demo types its next line at FOCAL's prompt.
        if self.tail.trim_end().ends_with('*')
            && self.m.keys_waiting() == 0
            && let Some(l) = self.script.pop_front()
        {
            self.m.type_str(&l);
            self.m.type_str("\n");
            self.tail.clear();
        }
    }

    fn panel(&mut self, ui: &mut Ui) {
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 250.0), Sense::hover());
        let p = ui.painter_at(rect);
        p.rect_filled(rect, CornerRadius::same(6), PANEL);
        p.text(
            rect.min + vec2(18.0, 14.0),
            Align2::LEFT_TOP,
            "pdp8/e",
            FontId::proportional(26.0),
            LABEL,
        );
        p.text(
            rect.min + vec2(18.0, 46.0),
            Align2::LEFT_TOP,
            "digital",
            FontId::proportional(12.0),
            LABEL,
        );
        let l = self.m.lamps();
        let left = rect.min.x + 150.0;
        let step = (rect.width() - 200.0) / 16.0;
        let x = |i: usize| left + step * i as f32 + (i / 3) as f32 * 6.0;
        let small = FontId::proportional(10.0);
        // EMA and memory address.
        let y1 = rect.min.y + 42.0;
        p.text(
            pos2(left, y1 - 20.0),
            Align2::LEFT_CENTER,
            "EMA      MEMORY ADDRESS",
            small.clone(),
            LABEL,
        );
        for i in 0..3 {
            lamp(&p, pos2(x(i), y1), (l.field >> (2 - i)) & 1 == 1);
        }
        for i in 0..12 {
            lamp(&p, pos2(x(i + 3), y1), (l.address >> (11 - i)) & 1 == 1);
        }
        lamp(&p, pos2(x(15) + 30.0, y1), l.run);
        p.text(
            pos2(x(15) + 30.0, y1 + 10.0),
            Align2::CENTER_TOP,
            "RUN",
            small.clone(),
            LABEL,
        );
        // The display register.
        let (value, name) = match self.show {
            Show::Ac => (l.ac, "AC"),
            Show::Md => (l.data, "MD"),
            Show::Mq => (l.mq, "MQ"),
        };
        let y2 = rect.min.y + 92.0;
        p.text(
            pos2(left, y2 - 20.0),
            Align2::LEFT_CENTER,
            format!("LINK  {name}"),
            small.clone(),
            LABEL,
        );
        lamp(&p, pos2(x(2), y2), l.link);
        for i in 0..12 {
            lamp(&p, pos2(x(i + 3), y2), (value >> (11 - i)) & 1 == 1);
        }
        lamp(&p, pos2(x(15) + 30.0, y2), l.ion);
        p.text(
            pos2(x(15) + 30.0, y2 + 10.0),
            Align2::CENTER_TOP,
            "ION",
            small.clone(),
            LABEL,
        );
        // Register selector.
        for (i, (s, n)) in [(Show::Ac, "AC"), (Show::Md, "MD"), (Show::Mq, "MQ")]
            .into_iter()
            .enumerate()
        {
            let r = Rect::from_center_size(pos2(rect.min.x + 40.0 + i as f32 * 36.0, y2 + 4.0), vec2(32.0, 18.0));
            let resp = ui.interact(r, ui.scope_id().with(n), Sense::click());
            p.rect_filled(
                r,
                CornerRadius::same(3),
                if self.show == s { AMBER } else { PANEL_DARK },
            );
            p.text(
                r.center(),
                Align2::CENTER_CENTER,
                n,
                small.clone(),
                if self.show == s { INK } else { LABEL },
            );
            if resp.clicked() {
                self.show = s;
            }
        }
        // Switch register: twelve keys, orange and amber by threes.
        let y3 = rect.min.y + 150.0;
        p.text(
            pos2(left, y3 - 30.0),
            Align2::LEFT_CENTER,
            "SWITCH REGISTER",
            small.clone(),
            LABEL,
        );
        for i in 0..12usize {
            let bit = 11 - i;
            let up = self.m.cpu.sr >> bit & 1 == 1;
            let c = pos2(x(i + 3), y3);
            let r = Rect::from_center_size(c, vec2(step * 0.8, 38.0));
            let resp = ui.interact(r, ui.scope_id().with(("sr", i)), Sense::click());
            let colour = if (i / 3) % 2 == 0 { ORANGE } else { AMBER };
            let face = if up {
                Rect::from_min_size(r.min, vec2(r.width(), 22.0))
            } else {
                Rect::from_min_size(r.min + vec2(0.0, 16.0), vec2(r.width(), 22.0))
            };
            p.rect_filled(r, CornerRadius::same(2), PANEL_DARK);
            p.rect_filled(
                face,
                CornerRadius::same(2),
                if resp.hovered() {
                    colour.linear_multiply(1.15)
                } else {
                    colour
                },
            );
            if resp.clicked() {
                self.m.cpu.sr ^= 1 << bit;
            }
        }
        // Control keys.
        let y4 = rect.max.y - 30.0;
        let keys = [
            ("ADDR LOAD", Key::AddrLoad),
            ("EXTD ADDR", Key::ExtdAddrLoad),
            ("CLEAR", Key::Clear),
            ("CONT", Key::Cont),
            ("EXAM", Key::Exam),
            ("HALT", Key::Halt),
            ("SING STEP", Key::SingStep),
            ("DEP", Key::Dep),
        ];
        for (i, (name, k)) in keys.into_iter().enumerate() {
            let r = Rect::from_center_size(
                pos2(left + 30.0 + i as f32 * (rect.width() - 230.0) / 8.0, y4),
                vec2(70.0, 24.0),
            );
            let resp = ui.interact(r, ui.scope_id().with(name), Sense::click());
            let colour = if i % 2 == 0 { ORANGE } else { AMBER };
            p.rect_filled(
                r,
                CornerRadius::same(3),
                if resp.hovered() {
                    colour.linear_multiply(1.15)
                } else {
                    colour
                },
            );
            p.text(r.center(), Align2::CENTER_CENTER, name, FontId::proportional(9.5), INK);
            if resp.clicked() {
                self.m.press(k);
            }
        }
    }

    fn teletype(&mut self, ui: &mut Ui) {
        let font = FontId::monospace(15.0);
        let glyph = ui.fonts_mut(|f| f.glyph_width(&font, 'M'));
        let line_h = 19.0;
        let size = vec2(glyph * COLUMNS as f32 + 24.0, line_h * LINES as f32 + 16.0);
        let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
        if resp.clicked() {
            self.focus = true;
        } else if ui.input(|i| i.pointer.any_click()) && !resp.hovered() {
            self.focus = false;
        }
        let p = ui.painter_at(rect);
        p.rect_filled(rect, CornerRadius::same(2), PAPER);
        let start = self.paper.lines.len().saturating_sub(LINES);
        for (row, line) in self.paper.lines[start..].iter().enumerate() {
            p.text(
                rect.min + vec2(12.0, 8.0 + row as f32 * line_h),
                Align2::LEFT_TOP,
                line,
                font.clone(),
                INK,
            );
        }
        if !self.focus {
            p.text(
                rect.right_bottom() - vec2(8.0, 6.0),
                Align2::RIGHT_BOTTOM,
                "click to type",
                FontId::proportional(11.0),
                Color32::from_gray(120),
            );
            return;
        }
        let events = ui.input(|i| i.events.clone());
        for e in events {
            match e {
                egui::Event::Text(t) => self.m.type_str(&t),
                egui::Event::Key {
                    key: egui::Key::Enter,
                    pressed: true,
                    ..
                } => self.m.type_str("\n"),
                egui::Event::Key {
                    key: egui::Key::Backspace,
                    pressed: true,
                    ..
                } => self.m.cpu.tty.input.push_back(0xFF),
                egui::Event::Key {
                    key: egui::Key::C,
                    pressed: true,
                    modifiers,
                    ..
                } if modifiers.ctrl => self.m.cpu.tty.input.push_back(0x83),
                _ => {}
            }
        }
    }

    /// Draws the window.
    pub fn show(&mut self, ui: &mut Ui) {
        self.run();
        egui::CentralPanel::default().show(ui, |ui| {
            ui.horizontal(|ui| {
                if ui.button("\u{25c2} Main menu").clicked() {
                    self.back = true;
                }
                ui.separator();
                ui.label(RichText::new("PDP-8/E").strong());
                ui.separator();
                if ui.button("Load FOCAL,1969").clicked() {
                    self.load_focal();
                }
                if ui.button("Load BIN tape\u{2026}").clicked()
                    && let Some(path) = rfd::FileDialog::new().set_directory(media()).pick_file()
                {
                    match std::fs::read(&path)
                        .map_err(|e| e.to_string())
                        .and_then(|t| self.m.load_tape(&t))
                    {
                        Ok(n) => {
                            self.message = format!("{n} words loaded; set the start address, ADDR LOAD, CLEAR, CONT.")
                        }
                        Err(e) => self.message = e,
                    }
                }
                if ui.button("Power cycle").clicked() {
                    self.m = Machine::new(8);
                    self.paper = Paper::default();
                }
                ui.checkbox(&mut self.full_speed, "Full speed");
                let c = &self.m.cpu;
                ui.label(
                    RichText::new(format!(
                        "PC {}:{:04o}  AC {:04o}  {} instructions",
                        c.if_,
                        c.pc,
                        c.ac(),
                        c.instructions
                    ))
                    .monospace()
                    .weak(),
                );
            });
            ui.label(RichText::new(&self.message).weak());
            ui.add_space(4.0);
            self.panel(ui);
            ui.add_space(8.0);
            self.teletype(ui);
        });
        ui.ctx().request_repaint();
    }
}
