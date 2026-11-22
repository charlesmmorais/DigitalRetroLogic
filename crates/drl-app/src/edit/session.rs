//! The editing session that ties the editor to the simulator, and the
//! editor's main menu. (After DigitalBinaryLogic's app, from Digital Logic
//! Sim: see LICENSE-DLS.)

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use drl_core::Logic;
use egui::{Align, Color32, Layout, RichText, Vec2, vec2};

use super::canvas::{self, Canvas};
use super::editor::{self, Editor, Element};
use super::menus::{self, Menus};
use super::model::{ChipDescription, PinAddress, PinColour};
use super::sim::{SimRunner, Simulator};
use super::store::Project;
use super::theme;

/// Where projects are stored.
pub fn projects_dir() -> PathBuf {
    drl_format::project::default_projects_dir()
}

/// An open project with a chip being edited.
pub struct Session {
    /// Project and library.
    pub project: Project,
    /// Chip being edited.
    pub editor: Editor,
    /// Canvas view and interaction.
    pub canvas: Canvas,
    /// Simulation thread.
    pub runner: SimRunner,
    /// Values set on the input pins.
    pub inputs: HashMap<i32, Logic>,
    /// Open menus and dialogs.
    pub menus: Menus,
    /// Message shown briefly at the top of the canvas.
    pub toast: Option<(String, Instant)>,
    /// Request to leave to the main menu.
    pub quit_to_menu: bool,
    /// Watcher of the project's Circuits folder.
    pub circuits: super::circuits::Watcher,
    /// Errors in the project's sources.
    pub circuit_errors: Vec<String>,
}

impl Session {
    /// Opens a project with an empty chip.
    pub fn new(project: Project) -> Session {
        let chip = editor::new_chip();
        let sim = Simulator::build(&chip, &project.library, project.description.prefs_power_up_unknown);
        let d = &project.description;
        let runner = SimRunner::start(sim, d.prefs_sim_ps_per_second, d.prefs_sim_paused);
        let circuits = super::circuits::Watcher::new(project.dir());
        Session {
            project,
            editor: Editor::new(chip, None),
            canvas: Canvas::default(),
            runner,
            inputs: HashMap::new(),
            menus: Menus::default(),
            toast: None,
            quit_to_menu: false,
            circuits,
            circuit_errors: Vec::new(),
        }
    }

    /// Shows a short message.
    pub fn notify(&mut self, msg: impl Into<String>) {
        self.toast = Some((msg.into(), Instant::now()));
    }

    /// Rebuilds the simulation from the edited chip (after every change).
    pub fn rebuild_sim(&mut self) {
        let mut sim = Simulator::build(
            &self.editor.chip,
            &self.project.library,
            self.project.description.prefs_power_up_unknown,
        );
        self.inputs
            .retain(|id, _| self.editor.chip.input_pins.iter().any(|p| p.id == *id));
        sim.keep_inputs(&self.inputs);
        if let Some(e) = &sim.error {
            let msg = format!("Cannot simulate: {e}");
            self.notify(msg);
        }
        self.runner.lock().sim = sim;
        self.canvas.typing = None;
    }

    /// Starts editing `chip` (`saved` is its name in the project).
    pub fn open_chip(&mut self, chip: ChipDescription, saved: Option<String>) {
        self.editor = Editor::new(chip, saved);
        self.canvas.mode = canvas::Mode::Idle;
        self.inputs.clear();
        self.rebuild_sim();
        self.canvas.fit_pending = true;
    }

    /// Opens a project chip by name.
    pub fn open_named(&mut self, name: &str) {
        match self.project.open_chip(name) {
            Ok(c) => {
                let n = c.name.clone();
                self.open_chip(c, Some(n));
            }
            Err(e) => self.notify(e),
        }
    }

    /// Places a box from the library. Returns the new id.
    pub fn place(&mut self, name: &str, pos: Vec2) -> Option<i32> {
        let key = self.project.library.ensure(name)?;
        let desc = self.project.library.get(&key)?.clone();
        if let Some((is_input, width)) = desc.chip_type.dev_pin(&desc) {
            self.editor.checkpoint();
            let id = self.editor.add_dev_pin(is_input, width, pos);
            if is_input {
                self.inputs.insert(id, Logic::known(0, width));
            }
            self.rebuild_sim();
            return Some(id);
        }
        if let Some(editing) = &self.editor.saved_name
            && self.project.library.uses(&key, editing)
        {
            self.notify("A chip cannot contain itself");
            return None;
        }
        self.editor.checkpoint();
        let options = if desc.chip_type == super::model::ChipType::Const {
            "0".to_string()
        } else {
            String::new()
        };
        let id = self.editor.add_subchip(&key, pos, options);
        self.rebuild_sim();
        Some(id)
    }

    /// Adds a wire.
    pub fn connect(&mut self, source: PinAddress, target: PinAddress, points: Vec<Vec2>, branch: bool) {
        self.editor.checkpoint();
        self.editor.add_wire(source, target, points, branch);
        self.rebuild_sim();
    }

    /// Deletes a wire by index.
    pub fn delete_wire(&mut self, index: usize) {
        if index >= self.editor.chip.wires.len() {
            return;
        }
        self.editor.checkpoint();
        self.editor.chip.wires.remove(index);
        self.rebuild_sim();
    }

    /// Deletes the selected elements.
    pub fn delete_selection(&mut self) {
        let sel = self.editor.selection.clone();
        if sel.is_empty() {
            return;
        }
        self.editor.checkpoint();
        self.editor.delete(&sel);
        for e in &sel {
            if let Element::DevPin(id) = e {
                self.inputs.remove(id);
            }
        }
        self.rebuild_sim();
    }

    /// Copies the selected subchips (and the wires between them).
    pub fn duplicate_selection(&mut self) {
        let ids: Vec<i32> = self
            .editor
            .selection
            .iter()
            .filter_map(|e| match e {
                Element::SubChip(id) => Some(*id),
                Element::DevPin(_) => None,
            })
            .collect();
        if ids.is_empty() {
            return;
        }
        let offset = vec2(0.5, -0.5);
        let mut map = HashMap::new();
        let originals: Vec<_> = ids.iter().filter_map(|id| self.editor.subchip(*id).cloned()).collect();
        self.editor.checkpoint();
        for o in &originals {
            let pos = editor::v(o.position) + offset;
            let id = self.editor.add_subchip(&o.name, pos, o.options.clone());
            if let Some(s) = self.editor.chip.sub_chips.iter_mut().find(|s| s.id == id) {
                s.rotation = o.rotation;
            }
            map.insert(o.id, id);
        }
        let wires: Vec<_> = self
            .editor
            .chip
            .wires
            .iter()
            .filter(|w| map.contains_key(&w.source_pin_address.owner) && map.contains_key(&w.target_pin_address.owner))
            .cloned()
            .collect();
        for w in wires {
            let (Some(&a), Some(&b)) = (
                map.get(&w.source_pin_address.owner),
                map.get(&w.target_pin_address.owner),
            ) else {
                continue;
            };
            let src = PinAddress::new(a, w.source_pin_address.pin);
            let dst = PinAddress::new(b, w.target_pin_address.pin);
            let pts = w.points.iter().map(|p| editor::v(*p) + offset).collect();
            self.editor.add_wire(src, dst, pts, false);
        }
        self.editor.selection = map.values().map(|id| Element::SubChip(*id)).collect();
        self.rebuild_sim();
    }

    /// Flips one bit of an input pin (a bit that is `z` or `x` becomes 1).
    pub fn toggle_input(&mut self, id: i32, bit: u32) {
        let width = self
            .editor
            .chip
            .input_pins
            .iter()
            .find(|p| p.id == id)
            .map_or(1, |p| p.width);
        let cur = *self.inputs.entry(id).or_insert(Logic::known(0, width));
        let v = cur.value(width).unwrap_or(0) ^ (1u64 << bit);
        let st = Logic::known(v & drl_core::mask(width), width);
        self.inputs.insert(id, st);
        self.runner.lock().sim.set_dev_input(id, st);
    }

    /// Sets an input pin to a value (or leaves it floating).
    pub fn set_input(&mut self, id: i32, v: Logic) {
        self.inputs.insert(id, v);
        self.runner.lock().sim.set_dev_input(id, v);
    }

    /// Undo.
    pub fn undo(&mut self) {
        if self.editor.undo() {
            self.rebuild_sim();
        }
    }

    /// Redo.
    pub fn redo(&mut self) {
        if self.editor.redo() {
            self.rebuild_sim();
        }
    }

    /// Saves the project settings, reporting failures.
    pub fn save_settings(&mut self) {
        if let Err(e) = self.project.save_description() {
            self.notify(format!("Could not save settings: {e}"));
        }
    }
}

/// Main menu state.
#[derive(Default)]
pub struct MainMenu {
    new_name: String,
    error: Option<String>,
    projects: Vec<String>,
    refreshed: bool,
    listed_at: Option<Instant>,
    show_about: bool,
}

/// What the main menu asks for.
pub enum MenuChoice {
    /// Open this session.
    Open(Box<Session>),
    /// Show the Altair 8800.
    Altair,
    /// Show the Apple I.
    Apple1,
    /// Show the IMSAI 8080.
    Imsai,
    /// Show the PDP-8/E.
    Pdp8,
}

impl MainMenu {
    /// Draws the main menu.
    pub fn show(&mut self, ui: &mut egui::Ui) -> Option<MenuChoice> {
        let mut choice = None;
        let dir = projects_dir();
        // Re-read the folder now and then: projects may be created outside
        // the app (by the `drl` command line or the MCP server).
        let stale = self.listed_at.is_none_or(|t| t.elapsed() >= Duration::from_secs(2));
        if !self.refreshed || stale {
            self.projects = Project::list(&dir);
            self.refreshed = true;
            self.listed_at = Some(Instant::now());
        }
        ui.ctx().request_repaint_after(Duration::from_secs(2));
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(theme::BACKGROUND))
            .show(ui, |ui| {
                ui.with_layout(Layout::top_down(Align::Center), |ui| {
                    ui.add_space(ui.available_height() * 0.1);
                    ui.label(
                        RichText::new("DIGITAL RETRO LOGIC")
                            .size(46.0)
                            .strong()
                            .color(Color32::WHITE),
                    );
                    ui.label(
                        RichText::new("vintage computers, gate by gate")
                            .size(18.0)
                            .color(theme::bit(PinColour::Red, Some(true))),
                    );
                    ui.add_space(30.0);
                    ui.label(RichText::new("NEW PROJECT").size(18.0));
                    ui.horizontal(|ui| {
                        ui.add_space((ui.available_width() - 360.0).max(0.0) / 2.0);
                        let r = ui.add(
                            egui::TextEdit::singleline(&mut self.new_name)
                                .desired_width(260.0)
                                .hint_text("Project name"),
                        );
                        let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                        if (ui.button("Create").clicked() || enter) && !self.new_name.trim().is_empty() {
                            match Project::create(&dir, self.new_name.trim()) {
                                Ok(p) => choice = Some(MenuChoice::Open(Box::new(Session::new(p)))),
                                Err(e) => self.error = Some(e.to_string()),
                            }
                            self.refreshed = false;
                        }
                    });
                    if let Some(e) = &self.error {
                        ui.colored_label(Color32::from_rgb(240, 110, 100), e);
                    }
                    ui.add_space(24.0);
                    ui.label(RichText::new("OPEN PROJECT").size(18.0));
                    if self.projects.is_empty() {
                        ui.label(RichText::new("No projects yet").italics());
                    }
                    egui::ScrollArea::vertical().max_height(240.0).show(ui, |ui| {
                        for name in self.projects.clone() {
                            if ui
                                .add_sized([260.0, 26.0], egui::Button::new(RichText::new(&name).size(16.0)))
                                .clicked()
                            {
                                match Project::load(&dir.join(&name)) {
                                    Ok((p, problems)) => {
                                        let mut s = Session::new(p);
                                        if !problems.is_empty() {
                                            s.notify(format!("{} error(s) in the project's sources", problems.len()));
                                            s.circuit_errors = problems;
                                        }
                                        choice = Some(MenuChoice::Open(Box::new(s)));
                                    }
                                    Err(e) => self.error = Some(e.to_string()),
                                }
                            }
                        }
                    });
                    ui.add_space(24.0);
                    ui.label(RichText::new("MACHINES").size(18.0));
                    if ui
                        .add_sized(
                            [260.0, 26.0],
                            egui::Button::new(RichText::new("Altair 8800").size(16.0)),
                        )
                        .clicked()
                    {
                        choice = Some(MenuChoice::Altair);
                    }
                    if ui
                        .add_sized([260.0, 26.0], egui::Button::new(RichText::new("IMSAI 8080").size(16.0)))
                        .clicked()
                    {
                        choice = Some(MenuChoice::Imsai);
                    }
                    if ui
                        .add_sized([260.0, 26.0], egui::Button::new(RichText::new("PDP-8/E").size(16.0)))
                        .clicked()
                    {
                        choice = Some(MenuChoice::Pdp8);
                    }
                    if ui
                        .add_sized([260.0, 26.0], egui::Button::new(RichText::new("Apple I").size(16.0)))
                        .clicked()
                    {
                        choice = Some(MenuChoice::Apple1);
                    }
                    ui.add_space(24.0);
                    ui.horizontal(|ui| {
                        ui.add_space((ui.available_width() - 180.0).max(0.0) / 2.0);
                        if ui.button("About").clicked() {
                            self.show_about = !self.show_about;
                        }
                        if ui.button("Quit").clicked() {
                            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                    });
                    if self.show_about {
                        ui.add_space(10.0);
                        ui.label(
                            "DigitalRetroLogic: rebuild vintage CPUs and computers, gate by gate.\n\
                             The editor follows DigitalBinaryLogic, after Sebastian Lague's\n\
                             Digital Logic Sim (MIT).",
                        );
                    }
                    ui.with_layout(Layout::bottom_up(Align::Center), |ui| {
                        ui.label(RichText::new(dir.display().to_string()).small().weak());
                    });
                });
            });
        if choice.is_some() {
            self.refreshed = false;
        }
        choice
    }
}

/// Draws an open session; returns true when it asks to go back to the menu.
pub fn show(session: &mut Session, ui: &mut egui::Ui) -> bool {
    menus::top_bar(session, ui);
    menus::bottom_bar(session, ui);
    egui::CentralPanel::default().frame(egui::Frame::NONE).show(ui, |ui| {
        canvas::show(session, ui);
        if let Some((msg, at)) = &session.toast {
            if at.elapsed() < Duration::from_secs(4) {
                let rect = ui.max_rect();
                ui.painter().text(
                    rect.center_top() + vec2(0.0, 16.0),
                    egui::Align2::CENTER_TOP,
                    msg,
                    egui::FontId::proportional(16.0),
                    Color32::from_rgb(255, 210, 120),
                );
                ui.ctx().request_repaint_after(Duration::from_millis(200));
            } else {
                session.toast = None;
            }
        }
    });
    super::circuits::poll(session);
    menus::dialogs(session, ui.ctx());
    session.quit_to_menu
}
