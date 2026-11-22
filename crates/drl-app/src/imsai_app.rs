//! The IMSAI 8080 window: its front panel (black, with blue and red
//! paddles in octal groups and the programmed output lamps), the console
//! terminal, and booting CP/M from the FIF floppy interface.
//!
//! The MPU-A ROM and the disks are looked up in `DRL_MEDIA_IMSAI` (default
//! `media/imsai`): `mpu-a-rom.hex`, `cpm22.dsk`, `imsai-cpm13.dsk`.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::time::Instant;

use egui::{Align2, Color32, CornerRadius, FontId, Pos2, Rect, RichText, Sense, Ui, pos2, vec2};

use drl_machines::altair::{Switch, hex_image};
use drl_machines::imsai::{CLOCK_HZ, Imsai};

use crate::terminal::{COLS, ROWS, Terminal};

const PANEL: Color32 = Color32::from_rgb(16, 18, 24);
const TRIM: Color32 = Color32::from_rgb(40, 70, 150);
const RED: Color32 = Color32::from_rgb(196, 40, 36);
const BLUE: Color32 = Color32::from_rgb(40, 90, 200);
const LIT: Color32 = Color32::from_rgb(255, 60, 40);
const UNLIT: Color32 = Color32::from_rgb(60, 16, 14);
const LABEL: Color32 = Color32::from_rgb(225, 228, 236);

/// The CP/M disks the window boots.
const DISKS: [(&str, &str); 2] = [("CP/M 2.2", "cpm22.dsk"), ("IMSAI CP/M 1.3", "imsai-cpm13.dsk")];

fn media() -> PathBuf {
    std::env::var_os("DRL_MEDIA_IMSAI").map_or_else(|| PathBuf::from("media/imsai"), PathBuf::from)
}

/// X of bit `bit` (15..0), in octal groups of three from the right.
fn bit_x(left: f32, width: f32, bit: u32) -> f32 {
    let slot = 15 - bit;
    let gaps = 5.0 - (bit / 3) as f32;
    let step = width / 18.5;
    left + step * (slot as f32 + gaps * 0.5) + step * 0.5
}

/// Paddles alternate red and blue by octal group, as on the IMSAI.
fn paddle_colour(bit: u32) -> Color32 {
    if (bit / 3).is_multiple_of(2) { RED } else { BLUE }
}

fn lamp(p: &egui::Painter, c: Pos2, on: bool, label: &str) {
    p.circle_filled(c, 6.5, Color32::BLACK);
    p.circle_filled(c, 5.0, if on { LIT } else { UNLIT });
    p.text(
        c + vec2(0.0, 11.0),
        Align2::CENTER_TOP,
        label,
        FontId::proportional(9.5),
        LABEL,
    );
}

/// A paddle switch; returns true when clicked.
fn paddle(ui: &mut Ui, p: &egui::Painter, c: Pos2, up: bool, colour: Color32, id: &str) -> bool {
    let r = Rect::from_center_size(c, vec2(18.0, 40.0));
    let resp = ui.interact(r, ui.scope_id().with(id), Sense::click());
    let face = if up {
        Rect::from_min_size(r.min, vec2(18.0, 24.0))
    } else {
        Rect::from_min_size(r.min + vec2(0.0, 16.0), vec2(18.0, 24.0))
    };
    let c = if resp.hovered() {
        colour.linear_multiply(1.3)
    } else {
        colour
    };
    p.rect_filled(face, CornerRadius::same(3), c);
    p.rect_filled(
        Rect::from_center_size(face.center(), vec2(12.0, 2.0)),
        CornerRadius::ZERO,
        Color32::from_white_alpha(70),
    );
    resp.clicked()
}

/// The IMSAI window.
pub struct ImsaiApp {
    m: Imsai,
    term: Terminal,
    focus: bool,
    full_speed: bool,
    message: String,
    last: Instant,
    script: VecDeque<Vec<u8>>,
    quiet: u32,
    /// Asks to go back to the main menu.
    pub back: bool,
}

impl ImsaiApp {
    /// An IMSAI with the MPU-A ROM if it is found, stopped.
    pub fn new() -> ImsaiApp {
        let mut a = ImsaiApp {
            m: Imsai::default(),
            term: Terminal::default(),
            focus: true,
            full_speed: false,
            message: String::new(),
            last: Instant::now(),
            script: VecDeque::new(),
            quiet: 0,
            back: false,
        };
        a.power_up(None);
        a
    }

    fn rom(&mut self) -> Option<Vec<u8>> {
        let path = media().join("mpu-a-rom.hex");
        match std::fs::read_to_string(&path)
            .map_err(|e| e.to_string())
            .and_then(|t| hex_image(&t))
        {
            Ok((0xD800, rom)) => Some(rom),
            Ok((a, _)) => {
                self.message = format!("mpu-a-rom.hex starts at {a:04X}h, not D800h");
                None
            }
            Err(_) => {
                self.message = format!("Put the MPU-A ROM, mpu-a-rom.hex, in {}", media().display());
                None
            }
        }
    }

    /// Powers up, with `disk` in drive A if given, and RUN.
    fn power_up(&mut self, disk: Option<&str>) {
        let rom = self.rom();
        let has_rom = rom.is_some();
        self.m = Imsai::new(rom);
        self.term = Terminal::default();
        if let Some(d) = disk {
            match std::fs::read(media().join(d)) {
                Ok(image) => self.m.fif.mount(0, image),
                Err(_) => {
                    self.message = format!("Put {d} in {}", media().display());
                    return;
                }
            }
            if has_rom {
                self.m.press(Switch::Run);
                self.message = format!("{d} in drive A; the MPU-A ROM boots it (jump-start to D800h, RUN).");
            }
        } else if has_rom {
            self.message = "MPU-A ROM at D800h. Boot a CP/M disk, or key a program in and RUN.".into();
        }
    }

    /// Boots CP/M 2.2 and types DIR (for screenshots).
    pub fn demo(&mut self) {
        self.power_up(Some(DISKS[0].1));
        self.full_speed = true;
        self.script.push_back(b"DIR\r".to_vec());
    }

    fn run(&mut self) {
        let dt = self.last.elapsed().as_secs_f64().min(0.05);
        self.last = Instant::now();
        if !self.m.running() {
            return;
        }
        let cycles = if self.full_speed {
            20_000_000
        } else {
            (dt * CLOCK_HZ as f64) as u64
        };
        self.m.run(cycles);
        let out = self.m.take_output();
        if out.is_empty() {
            self.quiet += 1;
        } else {
            self.quiet = 0;
            self.term.put(&out);
        }
        if self.quiet > 10
            && self.m.keys_waiting() == 0
            && let Some(l) = self.script.pop_front()
        {
            self.m.type_bytes(&l);
            self.quiet = 0;
        }
    }

    fn panel(&mut self, ui: &mut Ui) {
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 330.0), Sense::hover());
        let p = ui.painter_at(rect);
        p.rect_filled(rect, CornerRadius::same(6), PANEL);
        p.rect_filled(
            Rect::from_min_size(rect.min, vec2(rect.width(), 6.0)),
            CornerRadius::same(3),
            TRIM,
        );
        p.text(
            rect.min + vec2(18.0, 16.0),
            Align2::LEFT_TOP,
            "IMSAI 8080",
            FontId::proportional(22.0),
            LABEL,
        );
        let l = self.m.lamps();
        let left = rect.min.x + 30.0;
        let bits_left = left + 110.0;
        let width = rect.max.x - 30.0 - bits_left;
        // Programmed output (lit where the bit is 0), status, data.
        let y1 = rect.min.y + 82.0;
        let small = FontId::proportional(10.0);
        p.text(
            pos2(left, y1 - 20.0),
            Align2::LEFT_CENTER,
            "PROGRAMMED OUTPUT",
            small.clone(),
            LABEL,
        );
        for bit in 0..8u32 {
            lamp(
                &p,
                pos2(left + 6.0 + (7 - bit) as f32 * 18.0, y1),
                self.m.leds >> bit & 1 == 0,
                "",
            );
        }
        for bit in 0..8u32 {
            lamp(
                &p,
                pos2(bit_x(bits_left, width, bit), y1),
                l.data >> bit & 1 == 1,
                &format!("D{bit}"),
            );
        }
        let status = [
            ("INTE", l.inte),
            ("MEMR", l.status & 0x80 != 0),
            ("INP", l.status & 0x40 != 0),
            ("M1", l.status & 0x20 != 0),
            ("OUT", l.status & 0x10 != 0),
            ("HLTA", l.status & 0x08 != 0),
            ("STACK", l.status & 0x04 != 0),
            ("WO", l.status & 0x02 == 0),
            ("INT", l.status & 0x01 != 0),
            ("RUN", !l.wait),
        ];
        let y2 = rect.min.y + 132.0;
        for (i, (name, on)) in status.iter().enumerate() {
            lamp(&p, pos2(bits_left + i as f32 * (width * 0.42 / 9.0), y2), *on, name);
        }
        let y3 = rect.min.y + 180.0;
        for bit in 0..16u32 {
            lamp(
                &p,
                pos2(bit_x(bits_left, width, bit), y3),
                l.address >> bit & 1 == 1,
                &format!("A{bit}"),
            );
        }
        // Address/data paddles; A15-A8 are the programmed input.
        let y4 = rect.min.y + 240.0;
        p.text(
            pos2(left, y4 - 10.0),
            Align2::LEFT_CENTER,
            "ADDRESS / DATA",
            small.clone(),
            LABEL,
        );
        p.text(pos2(left, y4 + 8.0), Align2::LEFT_CENTER, "IN FF: A15-A8", small, LABEL);
        for bit in 0..16u32 {
            let x = bit_x(bits_left, width, bit);
            if paddle(
                ui,
                &p,
                pos2(x, y4),
                self.m.switches >> bit & 1 == 1,
                paddle_colour(bit),
                &format!("ims{bit}"),
            ) {
                self.m.switches ^= 1 << bit;
            }
        }
        // Control paddles, below.
        let y5 = rect.max.y - 24.0;
        let controls = [
            ("EXAMINE", Switch::Examine, RED),
            ("EXAM NEXT", Switch::ExamineNext, RED),
            ("DEPOSIT", Switch::Deposit, BLUE),
            ("DEP NEXT", Switch::DepositNext, BLUE),
            ("RESET", Switch::Reset, RED),
            ("RUN", Switch::Run, BLUE),
            ("STOP", Switch::Stop, BLUE),
            ("SINGLE STEP", Switch::SingleStep, RED),
        ];
        for (i, (name, s, c)) in controls.into_iter().enumerate() {
            let x = bits_left + i as f32 * width / 8.0 + width / 16.0;
            let r = Rect::from_center_size(pos2(x, y5), vec2(64.0, 22.0));
            let resp = ui.interact(r, ui.scope_id().with(name), Sense::click());
            p.rect_filled(
                r,
                CornerRadius::same(3),
                if resp.hovered() { c.linear_multiply(1.3) } else { c },
            );
            p.text(
                r.center(),
                Align2::CENTER_CENTER,
                name,
                FontId::proportional(8.5),
                LABEL,
            );
            if resp.clicked() {
                self.m.press(s);
            }
        }
    }

    fn terminal(&mut self, ui: &mut Ui) {
        let font = FontId::monospace(14.0);
        let glyph = ui.fonts_mut(|f| f.glyph_width(&font, 'M'));
        let line_h = 18.0;
        let size = vec2(glyph * COLS as f32 + 16.0, line_h * ROWS as f32 + 12.0);
        let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
        if resp.clicked() {
            self.focus = true;
        } else if ui.input(|i| i.pointer.any_click()) && !resp.hovered() {
            self.focus = false;
        }
        let p = ui.painter_at(rect);
        p.rect_filled(rect, CornerRadius::same(4), Color32::from_rgb(10, 8, 4));
        let amber = Color32::from_rgb(255, 176, 60);
        for (row, line) in self.term.text().lines().enumerate() {
            p.text(
                rect.min + vec2(8.0, 6.0 + row as f32 * line_h),
                Align2::LEFT_TOP,
                line,
                font.clone(),
                amber,
            );
        }
        if !self.focus {
            p.text(
                rect.right_bottom() - vec2(8.0, 6.0),
                Align2::RIGHT_BOTTOM,
                "click to type",
                FontId::proportional(11.0),
                Color32::from_gray(110),
            );
            return;
        }
        let (cx, cy) = self.term.cursor();
        if ((ui.input(|i| i.time) * 2.0) as u64).is_multiple_of(2) {
            let c = rect.min + vec2(8.0 + cx as f32 * glyph, 6.0 + cy as f32 * line_h);
            p.rect_filled(
                Rect::from_min_size(c, vec2(glyph, line_h - 3.0)),
                CornerRadius::ZERO,
                amber,
            );
        }
        let mut keys = Vec::new();
        ui.input(|i| {
            for e in &i.events {
                match e {
                    egui::Event::Text(t) => keys.extend(t.chars().filter(char::is_ascii).map(|c| c as u8)),
                    egui::Event::Key {
                        key,
                        pressed: true,
                        modifiers,
                        ..
                    } => match key {
                        egui::Key::Enter => keys.push(b'\r'),
                        egui::Key::Backspace => keys.push(0x08),
                        egui::Key::Escape => keys.push(0x1B),
                        egui::Key::C if modifiers.ctrl => keys.push(0x03),
                        _ => {}
                    },
                    _ => {}
                }
            }
        });
        if !keys.is_empty() {
            self.m.type_bytes(&keys);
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
                ui.label(RichText::new("IMSAI 8080").strong());
                ui.separator();
                for (name, file) in DISKS {
                    if ui.button(format!("Boot {name}")).clicked() {
                        self.power_up(Some(file));
                    }
                }
                if ui.button("Power cycle").clicked() {
                    self.power_up(None);
                }
                ui.checkbox(&mut self.full_speed, "Full speed");
                let c = &self.m.cpu;
                ui.label(
                    RichText::new(format!(
                        "PC {:04X}  A {:02X}  SP {:04X}  FIF sectors {}",
                        c.pc, c.a, c.sp, self.m.fif.sectors
                    ))
                    .monospace()
                    .weak(),
                );
            });
            ui.label(RichText::new(&self.message).weak());
            ui.add_space(4.0);
            self.panel(ui);
            ui.add_space(8.0);
            self.terminal(ui);
        });
        ui.ctx().request_repaint();
    }
}
