//! The window: the Altair's front panel above its console terminal.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::time::Instant;

use egui::{Color32, CornerRadius, FontId, RichText, Sense, vec2};

use drl_machines::altair::{Altair, CLOCK_HZ, Switch, hex_image};

use crate::panel;
use crate::terminal::{COLS, ROWS, Terminal};
use crate::waveform::WaveView;

/// What the window shows.
#[derive(Clone, Copy, PartialEq, Eq)]
enum View {
    Altair,
    Analyzer,
}

/// Files for "Boot CP/M", looked up in the media folder: the 88-DBL disk
/// boot PROM and a CP/M 2.2 disk for the 88-DCDD.
pub const DISK_PROM: &str = "DBL.HEX";
/// The CP/M disk.
pub const CPM_DISK: &str = "cpm22b-cpm22b23-56k.dsk";

/// Files for "Boot 8K BASIC", looked up in the media folder.
pub const BASIC_TAPE: &str = "8K BASIC Ver 3-2.tap";
/// The bootloader keyed in for it.
pub const BASIC_LOADER: &str = "LDR8K32.HEX";

/// The app.
pub struct AltairApp {
    m: Altair,
    term: Terminal,
    upper_case: bool,
    full_speed: bool,
    terminal_focus: bool,
    last: Instant,
    message: String,
    media_dir: PathBuf,
    /// Lines a demo types, one at a time once the machine is quiet.
    script: VecDeque<Vec<u8>>,
    quiet_frames: u32,
    /// Asks to go back to the main menu.
    pub back: bool,
    view: View,
    wave: Option<WaveView>,
    wave_report: String,
}

/// Where media files are looked for: `DRL_MEDIA`, else `media/altair`.
fn media_dir() -> PathBuf {
    std::env::var_os("DRL_MEDIA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("media").join("altair"))
}

impl AltairApp {
    /// A powered-up Altair, stopped.
    pub fn new() -> AltairApp {
        let mut app = AltairApp {
            m: Altair::default(),
            term: Terminal::default(),
            upper_case: true,
            full_speed: false,
            terminal_focus: false,
            last: Instant::now(),
            message: "Key in a loader (or Boot 8K BASIC), set the sense switches, RUN, then load the tape.".into(),
            media_dir: media_dir(),
            script: VecDeque::new(),
            quiet_frames: 0,
            back: false,
            view: View::Altair,
            wave: None,
            wave_report: String::new(),
        };
        if std::env::var("DRL_DEMO").is_ok_and(|v| v == "analyzer") {
            app.view = View::Analyzer;
            app.capture_examine();
        }
        if std::env::var("DRL_DEMO").is_ok_and(|v| v == "cpm") {
            app.boot_cpm();
            app.full_speed = true;
            for line in ["DIR", "STAT"] {
                let mut l = line.as_bytes().to_vec();
                l.push(b'\r');
                app.script.push_back(l);
            }
        }
        if std::env::var("DRL_DEMO").is_ok_and(|v| v == "basic") {
            app.boot_basic();
            app.full_speed = true;
            for line in [
                "",
                "",
                "Y",
                "PRINT \"HELLO FROM 1975\", 2^10",
                "10 FOR I=1 TO 5: PRINT I*I;: NEXT",
                "RUN",
            ] {
                let mut l = line.as_bytes().to_vec();
                l.push(b'\r');
                app.script.push_back(l);
            }
        }
        app
    }

    fn key_in_hex(&mut self, path: &Path) {
        match std::fs::read_to_string(path)
            .map_err(|e| e.to_string())
            .and_then(|t| hex_image(&t))
        {
            Ok((start, bytes)) => {
                self.m.key_in(start, &bytes);
                self.message = format!(
                    "Keyed in {} bytes at {start:04X}h through the panel (EXAMINE, DEPOSIT, DEPOSIT NEXT...).",
                    bytes.len()
                );
            }
            Err(e) => self.message = format!("Cannot key in {}: {e}", path.display()),
        }
    }

    fn load_tape(&mut self, path: &Path) {
        match std::fs::read(path) {
            Ok(bytes) if bytes.len() <= 1 << 20 => {
                self.m.type_bytes(&bytes);
                self.message = format!("Tape in the reader: {} bytes.", bytes.len());
            }
            Ok(_) => self.message = "That tape is longer than 1 MiB.".into(),
            Err(e) => self.message = format!("Cannot read {}: {e}", path.display()),
        }
    }

    /// The 1975 procedure: loader keyed in, A11 and A10 up, RUN, tape.
    fn boot_basic(&mut self) {
        let loader = self.media_dir.join(BASIC_LOADER);
        let tape = self.media_dir.join(BASIC_TAPE);
        if !loader.is_file() || !tape.is_file() {
            self.message = format!(
                "Put {BASIC_LOADER} and {BASIC_TAPE} in {} (or set DRL_MEDIA).",
                self.media_dir.display()
            );
            return;
        }
        self.m = Altair::default();
        self.term = Terminal::default();
        self.key_in_hex(&loader);
        self.m.switches = 0x0C00;
        self.m.press(Switch::Run);
        self.load_tape(&tape);
        self.message = "Loader keyed in at 0000h, sense switches A11 and A10 up, RUN, tape in the reader.".into();
    }

    /// Fits the disk boot PROM at FF00h and the CP/M disk in drive 0,
    /// then EXAMINE FF00h and RUN, as on a disk Altair.
    pub fn boot_cpm(&mut self) {
        let prom = self.media_dir.join(DISK_PROM);
        let disk = self.media_dir.join(CPM_DISK);
        let (Ok(hex), Ok(image)) = (std::fs::read_to_string(&prom), std::fs::read(&disk)) else {
            self.message = format!(
                "Put {DISK_PROM} and {CPM_DISK} in {} (or set DRL_MEDIA).",
                self.media_dir.display()
            );
            return;
        };
        let rom = match hex_image(&hex) {
            Ok((0xFF00, rom)) => rom,
            Ok((a, _)) => {
                self.message = format!("{DISK_PROM} starts at {a:04X}h, not FF00h");
                return;
            }
            Err(e) => {
                self.message = format!("{DISK_PROM}: {e}");
                return;
            }
        };
        self.m = Altair::default();
        self.m.prom = Some(rom);
        self.m.disk.mount(0, image);
        self.term = Terminal::default();
        self.m.switches = 0xFF00;
        self.m.press(Switch::Examine);
        self.m.press(Switch::Run);
        self.message =
            "Disk boot PROM at FF00h, CP/M disk in drive A: EXAMINE FF00h, RUN. (Writes stay in memory.)".into();
    }

    fn top_bar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            if ui.button("Boot 8K BASIC").clicked() {
                self.boot_basic();
            }
            if ui.button("Boot CP/M (8\" disk)").clicked() {
                self.boot_cpm();
            }
            if ui.button("Key in loader (HEX)…").clicked()
                && let Some(p) = rfd::FileDialog::new()
                    .add_filter("Intel HEX", &["hex", "HEX"])
                    .set_directory(&self.media_dir)
                    .pick_file()
            {
                self.key_in_hex(&p);
            }
            if ui.button("Load paper tape…").clicked()
                && let Some(p) = rfd::FileDialog::new().set_directory(&self.media_dir).pick_file()
            {
                self.load_tape(&p);
            }
            if ui.button("Power cycle").clicked() {
                self.m = Altair::default();
                self.term = Terminal::default();
                self.message = "Power cycled: memory cleared, processor stopped.".into();
            }
            ui.separator();
            ui.checkbox(&mut self.full_speed, "Full speed");
            ui.checkbox(&mut self.upper_case, "Upper case keys");
        });
        ui.horizontal(|ui| {
            let c = &self.m.cpu;
            ui.label(
                RichText::new(format!(
                    "PC {:04X}  A {:02X}  BC {:04X}  DE {:04X}  HL {:04X}  SP {:04X}",
                    c.pc,
                    c.a,
                    c.bc(),
                    c.de(),
                    c.hl(),
                    c.sp
                ))
                .monospace(),
            );
            ui.separator();
            ui.label(RichText::new(&self.message).weak());
        });
    }

    fn terminal(&mut self, ui: &mut egui::Ui) {
        let font = FontId::monospace(14.0);
        let glyph = ui.fonts_mut(|f| f.glyph_width(&font, 'M'));
        let line_h = 18.0;
        let size = vec2(glyph * COLS as f32 + 16.0, line_h * ROWS as f32 + 12.0);
        let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
        if resp.clicked() {
            self.terminal_focus = true;
        } else if ui.input(|i| i.pointer.any_click()) && !resp.hovered() {
            self.terminal_focus = false;
        }
        let p = ui.painter_at(rect);
        p.rect_filled(rect, CornerRadius::same(4), Color32::from_rgb(6, 12, 8));
        let green = Color32::from_rgb(90, 255, 120);
        let text = self.term.text();
        for (row, line) in text.lines().enumerate() {
            p.text(
                rect.min + vec2(8.0, 6.0 + row as f32 * line_h),
                egui::Align2::LEFT_TOP,
                line,
                font.clone(),
                green,
            );
        }
        let (cx, cy) = self.term.cursor();
        let blink = ((ui.input(|i| i.time) * 2.0) as u64).is_multiple_of(2);
        if self.terminal_focus && blink {
            let c = rect.min + vec2(8.0 + cx as f32 * glyph, 6.0 + cy as f32 * line_h);
            p.rect_filled(
                egui::Rect::from_min_size(c, vec2(glyph, line_h - 3.0)),
                CornerRadius::ZERO,
                green,
            );
        }
        if !self.terminal_focus {
            p.text(
                rect.right_bottom() - vec2(8.0, 6.0),
                egui::Align2::RIGHT_BOTTOM,
                "click to type",
                FontId::proportional(11.0),
                Color32::from_gray(110),
            );
            return;
        }
        let mut keys = Vec::new();
        ui.input(|i| {
            for e in &i.events {
                match e {
                    egui::Event::Text(t) => {
                        for ch in t.chars().filter(char::is_ascii) {
                            let ch = if self.upper_case { ch.to_ascii_uppercase() } else { ch };
                            keys.push(ch as u8);
                        }
                    }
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

    fn run_machine(&mut self) {
        let now = Instant::now();
        let dt = now.duration_since(self.last).as_secs_f64().min(0.05);
        self.last = now;
        if !self.m.running() {
            return;
        }
        let cycles = if self.full_speed {
            40_000_000
        } else {
            (dt * CLOCK_HZ as f64) as u64
        };
        self.m.run(cycles);
        let out = self.m.take_output();
        if out.is_empty() {
            self.quiet_frames += 1;
        } else {
            self.quiet_frames = 0;
            self.term.put(&out);
        }
        if self.quiet_frames > 5
            && self.m.sio[0].rx_pending() == 0
            && let Some(line) = self.script.pop_front()
        {
            self.m.type_bytes(&line);
            self.quiet_frames = 0;
        }
    }
}

/// The TTL Altair (`examples/drl/altair.drl` on `library/ttl74.drl`).
const TTL_LIBRARY: &str = include_str!("../../../library/ttl74.drl");
const ALTAIR_DRL: &str = include_str!("../../../examples/drl/altair.drl");
/// One 8224 clock period, picoseconds.
const PERIOD: u64 = 499_995;

impl AltairApp {
    /// Powers up the pin-level Altair with its 74LS front panel on the
    /// event-driven engine and records an EXAMINE 0100h.
    fn capture_examine(&mut self) {
        use drl_core::trace::Recorder;
        use drl_core::{Library, Logic, flatten};
        use drl_engine_event::{EventSim, Options};
        use drl_format::{Dialect, Unit, compile_units};

        let units = [
            Unit {
                dialect: Dialect::Drl,
                text: TTL_LIBRARY,
            },
            Unit {
                dialect: Dialect::Drl,
                text: ALTAIR_DRL,
            },
        ];
        let mut lib = Library::new();
        for r in compile_units(&units, &Library::new()) {
            if let Some(e) = r.errors.first() {
                self.wave_report = format!("cannot compile the Altair: {e}");
                return;
            }
            for c in r.chips {
                lib.insert(c);
            }
        }
        let Some(top) = lib.get("ALTAIR_TTL").cloned() else {
            return;
        };
        let nl = match flatten(&lib, &top) {
            Ok(nl) => nl,
            Err(e) => {
                self.wave_report = e.to_string();
                return;
            }
        };
        let mut sim = EventSim::new(nl, Options::default());
        // RAM powers up unknown; show it cleared.
        sim.load_memory("mem.m", 0, &vec![0; 56 * 1024]);
        let set = |sim: &mut EventSim, name: &str, v: u64, w: u32| {
            if let Some(i) = sim.input_index(name) {
                sim.set_input(i, Logic::known(v, w));
            }
        };
        set(&mut sim, "POC_N", 0, 1);
        for n in [
            "RUN_SW", "STOP_SW", "STEP_SW", "EXAM_SW", "EXNX_SW", "DEP_SW", "DPNX_SW", "RESET_SW",
        ] {
            set(&mut sim, n, 0, 1);
        }
        set(&mut sim, "SW", 0, 16);
        let skew = sim.time_ps() % PERIOD;
        sim.run_for(PERIOD - skew);
        sim.run_for(4 * PERIOD);
        set(&mut sim, "POC_N", 1, 1);
        sim.run_for(40 * PERIOD);
        let probes = [
            "cpu.PHI2",
            "cpu.PSYNC",
            "A",
            "DI",
            "cpu.PDBIN",
            "cpu.PWAIT",
            "cpu.SM1",
            "panel.PRDY",
            "panel.PHANTOM_N",
            "panel.ff_st.Q1",
            "panel.ff_st.Q2",
            "panel.ff_go.Q1",
        ];
        let rec = match Recorder::new(sim.netlist(), &probes, 200_000) {
            Ok(r) => r,
            Err(e) => {
                self.wave_report = e;
                return;
            }
        };
        sim.attach_trace(rec);
        set(&mut sim, "SW", 0x0100, 16);
        set(&mut sim, "EXAM_SW", 1, 1);
        sim.run_for(4 * PERIOD);
        set(&mut sim, "EXAM_SW", 0, 1);
        sim.run_for(16 * PERIOD);
        let end = sim.time_ps();
        self.wave_report = format!(
            "EXAMINE 0100h on the 74LS front panel, event engine with datasheet delays: {} events, {} setup/hold violations, {} bus conflicts. \
             ff_st.Q1/Q2 is the jam state (01 opcode C3h, 10 low byte, 11 high byte). Wheel: zoom, drag: pan, double-click: all.",
            sim.events(),
            sim.violation_count(),
            sim.conflict_count()
        );
        if let Some(rec) = sim.take_trace() {
            self.wave = Some(WaveView::new(rec, end));
        }
    }

    fn analyzer(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            if ui.button("Capture EXAMINE on the TTL panel").clicked() {
                self.capture_examine();
            }
            if let Some(w) = &self.wave
                && ui.button("Save VCD…").clicked()
                && let Some(path) = rfd::FileDialog::new()
                    .add_filter("VCD", &["vcd"])
                    .set_file_name("altair.vcd")
                    .save_file()
            {
                self.wave_report = match std::fs::write(&path, w.recorder().to_vcd()) {
                    Ok(()) => format!("saved {}", path.display()),
                    Err(e) => format!("cannot save: {e}"),
                };
            }
        });
        ui.label(RichText::new(&self.wave_report).weak());
        ui.add_space(6.0);
        match self.wave.as_mut() {
            Some(w) => w.show(ui),
            None => {
                ui.label("No capture yet.");
            }
        }
    }
}

impl eframe::App for AltairApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.run_machine();
        egui::CentralPanel::default().show(ui, |ui| {
            ui.horizontal(|ui| {
                if ui.button("\u{25c2} Main menu").clicked() {
                    self.back = true;
                }
                ui.separator();
                ui.selectable_value(&mut self.view, View::Altair, "Altair 8800");
                ui.selectable_value(&mut self.view, View::Analyzer, "Logic analyzer");
            });
            ui.separator();
            match self.view {
                View::Altair => {
                    self.top_bar(ui);
                    ui.add_space(6.0);
                    panel::show(ui, &mut self.m);
                    ui.add_space(8.0);
                    self.terminal(ui);
                }
                View::Analyzer => self.analyzer(ui),
            }
        });
        ui.ctx().request_repaint();
    }
}
