//! Bars, menus and dialogs. (After DigitalBinaryLogic's menus, from
//! Digital Logic Sim: see LICENSE-DLS.)

use egui::{Align, Align2, Color32, Context, Layout, RichText, Ui};

use super::boxes::{Key, display_name};
use super::canvas::{Hit, Mode, Placing};
use super::editor::{self, Editor, Element};
use super::model::{ChipType, Colour, OutputPinColourInfo, PinColour, PinValueDisplayMode, StarredItem};
use super::session::Session;
use super::text::{identifier, to_drl};
use super::theme;

/// Open menus and dialogs.
#[derive(Default)]
pub struct Menus {
    /// Text typed in the bottom bar's chip search.
    search: String,
    pause: bool,
    save: Option<SaveDialog>,
    library: Option<LibraryDialog>,
    prefs: bool,
    text: Option<String>,
    confirm_new: bool,
    confirm_quit: bool,
    /// Options being typed in a context menu (subchip id, text).
    options: Option<(i32, String)>,
}

struct SaveDialog {
    name: String,
    colour: [f32; 3],
    error: Option<String>,
}

#[derive(Default)]
struct LibraryDialog {
    selected: Option<String>,
    confirm_delete: bool,
    error: Option<String>,
}

impl Menus {
    /// Pre-fills the chip search (development self-check).
    pub fn set_search(&mut self, text: &str) {
        self.search = text.to_string();
    }

    /// Opens the pause (Esc) menu.
    pub fn open_pause(&mut self) {
        self.pause = !self.pause;
    }

    /// Opens the save dialog for the chip being edited.
    pub fn open_save(&mut self, editor: &Editor) {
        let c = editor.chip.colour;
        let colour = if editor.saved_name.is_some() {
            [c.r, c.g, c.b]
        } else {
            random_colour(editor)
        };
        self.save = Some(SaveDialog {
            name: editor.saved_name.clone().unwrap_or_default(),
            colour,
            error: None,
        });
        self.pause = false;
    }
}

fn random_colour(editor: &Editor) -> [f32; 3] {
    // Deterministic but varied: hash the number of parts.
    let h = (editor.chip.sub_chips.len() as f32 * 0.618_034 + 0.3).fract();
    let c = egui::ecolor::Hsva::new(h, 0.55, 0.75, 1.0).to_rgb();
    [c[0], c[1], c[2]]
}

fn start_placing(s: &mut Session, name: &str) {
    if s.project.library.ensure(name).is_none() {
        s.notify(format!("Unknown chip {name}"));
        return;
    }
    s.editor.selection.clear();
    s.canvas.mode = Mode::Placing(Placing {
        name: name.to_string(),
        rotation: 0,
    });
}

// ------------------------------------------------------------------------
// Bars
// ------------------------------------------------------------------------

/// Circuit time per second, as text.
fn speed_text(ps: f64) -> String {
    if ps >= 1e12 {
        format!("{:.2} s/s", ps / 1e12)
    } else if ps >= 1e9 {
        format!("{:.1} ms/s", ps / 1e9)
    } else if ps >= 1e6 {
        format!("{:.1} \u{b5}s/s", ps / 1e6)
    } else {
        format!("{:.0} ns/s", ps / 1e3)
    }
}

/// Simulated time, as text.
fn time_text(ps: u64) -> String {
    let t = ps as f64;
    if t >= 1e12 {
        format!("{:.3} s", t / 1e12)
    } else if t >= 1e9 {
        format!("{:.3} ms", t / 1e9)
    } else if t >= 1e6 {
        format!("{:.3} \u{b5}s", t / 1e6)
    } else {
        format!("{:.1} ns", t / 1e3)
    }
}

/// Top bar: chip name and simulation controls.
pub fn top_bar(s: &mut Session, ui: &mut Ui) {
    egui::Panel::top("top_bar").exact_size(30.0).show(ui, |ui| {
        ui.horizontal_centered(|ui| {
            let chip = s.editor.saved_name.clone().unwrap_or_else(|| "UNTITLED CHIP".into());
            let dirty = if s.editor.dirty { " *" } else { "" };
            ui.label(RichText::new(format!("{}  \u{203a}  {chip}{dirty}", s.project.name())).strong());
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let mut shared = s.runner.lock();
                let label = if shared.paused {
                    "\u{25b6} Run"
                } else {
                    "\u{23f8} Pause"
                };
                if ui.button(label).clicked() {
                    shared.paused = !shared.paused;
                    s.project.description.prefs_sim_paused = shared.paused;
                }
                if shared.paused && ui.button("Step").clicked() {
                    shared.step_once = true;
                }
                // Circuit time per real second, in microseconds.
                let mut us = shared.ps_per_second as f64 / 1e6;
                ui.add(
                    egui::DragValue::new(&mut us)
                        .range(0.001..=1_000_000.0)
                        .speed(1.0)
                        .max_decimals(3)
                        .suffix(" \u{b5}s/s"),
                );
                let ps = (us * 1e6) as u64;
                if ps != shared.ps_per_second {
                    shared.ps_per_second = ps.max(1);
                    s.project.description.prefs_sim_ps_per_second = shared.ps_per_second;
                }
                ui.label(RichText::new(speed_text(shared.measured_ps_per_second)).weak());
                ui.label(RichText::new(format!("t = {}", time_text(shared.sim.time_ps()))).weak());
                let conflicts = shared.sim.conflicts();
                if conflicts > 0 {
                    ui.label(
                        RichText::new(format!("{conflicts} bus conflict(s)")).color(Color32::from_rgb(240, 150, 110)),
                    );
                }
                if let Some(e) = shared.sim.error.clone() {
                    ui.label(RichText::new("\u{26a0} not simulated").color(Color32::from_rgb(240, 110, 100)))
                        .on_hover_text(e);
                }
            });
        });
    });
}

/// Bottom bar: menu button and starred chips and collections.
pub fn bottom_bar(s: &mut Session, ui: &mut Ui) {
    egui::Panel::bottom("bottom_bar")
        .exact_size(40.0)
        .frame(egui::Frame::NONE.fill(theme::PANEL).inner_margin(6))
        .show(ui, |ui| {
            ui.horizontal_centered(|ui| {
                ui.menu_button(RichText::new("MENU").strong(), |ui| {
                    menu_items(s, ui);
                });
                let field = ui.add(
                    egui::TextEdit::singleline(&mut s.menus.search)
                        .hint_text("find chip\u{2026}")
                        .desired_width(130.0),
                );
                chip_search(s, ui, &field);
                ui.separator();
                // The mouse wheel over the bar scrolls it sideways.
                if ui.rect_contains_pointer(ui.max_rect()) {
                    ui.input_mut(|i| {
                        if i.smooth_scroll_delta.x == 0.0 {
                            i.smooth_scroll_delta = egui::vec2(i.smooth_scroll_delta.y, 0.0);
                        }
                    });
                }
                egui::ScrollArea::horizontal().id_salt("starred").show(ui, |ui| {
                    ui.horizontal(|ui| starred_items(s, ui));
                });
            });
        });
}

fn starred_items(s: &mut Session, ui: &mut Ui) {
    let starred = s.project.description.starred_list.clone();
    for item in starred {
        if item.is_collection {
            let chips = s
                .project
                .description
                .chip_collections
                .iter()
                .find(|c| c.name == item.name)
                .map(|c| c.chips.clone())
                .unwrap_or_default();
            ui.menu_button(format!("\u{25b4} {}", item.name), |ui| {
                if chips.is_empty() {
                    ui.label(RichText::new("(empty)").weak());
                }
                for c in chips {
                    if ui.button(display_name(&s.project.library, &c)).clicked() {
                        start_placing(s, &c);
                        ui.close();
                    }
                }
            });
        } else if ui.button(display_name(&s.project.library, &item.name)).clicked() {
            start_placing(s, &item.name);
        }
    }
}

/// Lists boxes whose name contains the search text, above the field.
/// Clicking one (or Enter for the first) starts placing it. A key such as
/// `AND:16x4` or `RAM:8@12` places that box.
fn chip_search(s: &mut Session, ui: &Ui, field: &egui::Response) {
    if field.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
        s.menus.search.clear();
    }
    let query = s.menus.search.trim().to_uppercase();
    if query.is_empty() {
        return;
    }
    let mut matches: Vec<String> = Vec::new();
    if let Some(k) = s.project.library.key(&query) {
        matches.push(k.text());
    }
    let mut names: Vec<String> = s
        .project
        .library
        .iter()
        .filter(|c| {
            !matches!(c.chip_type, ChipType::Split | ChipType::Join)
                || query.contains("SPLIT")
                || query.contains("JOIN")
        })
        .map(|c| c.name.clone())
        .filter(|n| n.to_uppercase().contains(&query) && !matches.contains(n))
        .collect();
    for spec in drl_format::Dialect::Drl.builtins() {
        let n = spec.name.to_string();
        if n.contains(&query) && !names.contains(&n) && !matches.contains(&n) {
            names.push(n);
        }
    }
    // Names that start with the text first, then alphabetical.
    names.sort_by_key(|n| (!n.to_uppercase().starts_with(&query), n.clone()));
    matches.extend(names);
    let total = matches.len();
    matches.truncate(15);
    if field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
        if let Some(first) = matches.first().cloned() {
            start_placing(s, &first);
        }
        s.menus.search.clear();
        return;
    }
    let mut chosen = None;
    egui::Area::new(egui::Id::unique("chip_search_results"))
        .order(egui::Order::Foreground)
        .fixed_pos(field.rect.left_top())
        .pivot(Align2::LEFT_BOTTOM)
        .show(ui.ctx(), |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.set_min_width(220.0);
                if matches.is_empty() {
                    ui.label(RichText::new("no chip matches").weak());
                }
                for n in &matches {
                    if ui
                        .button(display_name(&s.project.library, n))
                        .on_hover_text(n)
                        .clicked()
                    {
                        chosen = Some(n.clone());
                    }
                }
                if total > matches.len() {
                    ui.label(
                        RichText::new(format!("\u{2026} {} more; type more letters", total - matches.len())).weak(),
                    );
                }
            });
        });
    if let Some(n) = chosen {
        start_placing(s, &n);
        s.menus.search.clear();
    }
}

fn menu_items(s: &mut Session, ui: &mut Ui) {
    if ui.button("New Chip").clicked() {
        if s.editor.dirty {
            s.menus.confirm_new = true;
        } else {
            new_chip(s);
        }
        ui.close();
    }
    if ui.button("Save Chip  (Ctrl+S)").clicked() {
        s.menus.open_save(&s.editor);
        ui.close();
    }
    if ui.button("Library").clicked() {
        s.menus.library = Some(LibraryDialog::default());
        ui.close();
    }
    if ui.button("Show .drl Text").clicked() {
        let name = s.editor.saved_name.clone().unwrap_or_else(|| "UNTITLED".into());
        s.menus.text = Some(to_drl(&s.editor.chip, &s.project.library, &name));
        ui.close();
    }
    if ui.button("Open Circuits Folder").clicked() {
        super::circuits::open_folder(s);
        ui.close();
    }
    if ui.button("Preferences").clicked() {
        s.menus.prefs = true;
        ui.close();
    }
    ui.separator();
    if ui.button("Main Menu").clicked() {
        if s.editor.dirty {
            s.menus.confirm_quit = true;
        } else {
            quit(s);
        }
        ui.close();
    }
}

fn new_chip(s: &mut Session) {
    s.open_chip(editor::new_chip(), None);
}

fn quit(s: &mut Session) {
    s.save_settings();
    s.quit_to_menu = true;
}

// ------------------------------------------------------------------------
// Dialogs
// ------------------------------------------------------------------------

fn window(title: &str) -> egui::Window<'_> {
    egui::Window::new(title)
        .collapsible(false)
        .resizable(false)
        .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
}

/// Shows whichever dialogs are open.
pub fn dialogs(s: &mut Session, ctx: &Context) {
    if s.menus.pause {
        let mut open = true;
        window("MENU").open(&mut open).show(ctx, |ui| {
            ui.set_min_width(220.0);
            ui.vertical_centered_justified(|ui| {
                if ui.button("Resume").clicked() {
                    s.menus.pause = false;
                }
                menu_items(s, ui);
            });
        });
        if !open || s.menus.save.is_some() || s.menus.library.is_some() || s.menus.prefs {
            s.menus.pause = false;
        }
    }
    confirm(s, ctx);
    save_dialog(s, ctx);
    library_dialog(s, ctx);
    prefs_dialog(s, ctx);
    text_dialog(s, ctx);
    circuit_errors_dialog(s, ctx);
}

fn text_dialog(s: &mut Session, ctx: &Context) {
    let Some(mut text) = s.menus.text.take() else { return };
    let mut open = true;
    egui::Window::new(".DRL TEXT")
        .open(&mut open)
        .collapsible(false)
        .default_size([620.0, 480.0])
        .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
        .show(ctx, |ui| {
            ui.label("The chip as the project saves it (read only here; Save Chip writes it).");
            egui::ScrollArea::vertical().max_height(420.0).show(ui, |ui| {
                ui.add(
                    egui::TextEdit::multiline(&mut text)
                        .font(egui::TextStyle::Monospace)
                        .desired_width(f32::INFINITY)
                        .interactive(true),
                );
            });
        });
    if open {
        s.menus.text = Some(text);
    }
}

fn circuit_errors_dialog(s: &mut Session, ctx: &Context) {
    if s.circuit_errors.is_empty() {
        return;
    }
    let mut open = true;
    egui::Window::new("CIRCUIT FILE ERRORS")
        .open(&mut open)
        .collapsible(false)
        .default_width(560.0)
        .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
        .show(ctx, |ui| {
            ui.label("These errors are in the project's Circuits folder. Fix them and save; the files are read again automatically.");
            ui.add_space(6.0);
            egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                for e in &s.circuit_errors {
                    ui.label(RichText::new(e).monospace().color(Color32::from_rgb(240, 150, 130)));
                }
            });
        });
    if !open {
        s.circuit_errors.clear();
    }
}

fn confirm(s: &mut Session, ctx: &Context) {
    for which in [0, 1] {
        let flag = if which == 0 {
            s.menus.confirm_new
        } else {
            s.menus.confirm_quit
        };
        if !flag {
            continue;
        }
        window("Unsaved changes").show(ctx, |ui| {
            ui.label("The current chip has unsaved changes. Discard them?");
            ui.horizontal(|ui| {
                if ui.button("Discard").clicked() {
                    s.menus.confirm_new = false;
                    s.menus.confirm_quit = false;
                    if which == 0 { new_chip(s) } else { quit(s) }
                }
                if ui.button("Cancel").clicked() {
                    s.menus.confirm_new = false;
                    s.menus.confirm_quit = false;
                }
            });
        });
    }
}

fn save_dialog(s: &mut Session, ctx: &Context) {
    let Some(mut d) = s.menus.save.take() else { return };
    let mut keep = true;
    window("SAVE CHIP").show(ctx, |ui| {
        ui.horizontal(|ui| {
            ui.label("Name");
            let r = ui.add(egui::TextEdit::singleline(&mut d.name).desired_width(220.0));
            if r.changed() {
                d.name = d.name.to_uppercase();
            }
        });
        ui.horizontal(|ui| {
            ui.label("Colour");
            ui.color_edit_button_rgb(&mut d.colour);
        });
        ui.label(
            RichText::new("Saved as .drl text in the project's Circuits folder; the drawing goes to Layout.").weak(),
        );
        if let Some(e) = &d.error {
            ui.colored_label(Color32::from_rgb(240, 110, 100), e);
        }
        ui.horizontal(|ui| {
            if ui.button("Save").clicked() {
                match do_save(s, &d) {
                    Ok(()) => keep = false,
                    Err(e) => d.error = Some(e),
                }
            }
            if ui.button("Cancel").clicked() {
                keep = false;
            }
        });
    });
    if keep {
        s.menus.save = Some(d);
    }
}

/// Checks a chip name: a `.drl` identifier, not a built-in, not another chip.
fn validate_chip_name(s: &Session, name: &str) -> Result<(), String> {
    if name.is_empty() {
        return Err("Give the chip a name".into());
    }
    if identifier(name) != name {
        return Err("Use letters, digits and _ (not starting with a digit)".into());
    }
    if drl_format::Dialect::Drl.lookup(name).is_some()
        || ["IN", "OUT", "CONST", "SPLIT", "JOIN", "BITS"].contains(&name)
    {
        return Err(format!("{name} is a built-in chip"));
    }
    let editing = s.editor.saved_name.as_deref();
    if s.project.library.is_custom(name) && !editing.is_some_and(|e| e.eq_ignore_ascii_case(name)) {
        return Err(format!("There is already a chip named {name}"));
    }
    if s.editor
        .chip
        .sub_chips
        .iter()
        .any(|c| s.project.library.uses(&c.name, name))
    {
        return Err("A chip cannot contain itself".into());
    }
    Ok(())
}

fn do_save(s: &mut Session, d: &SaveDialog) -> Result<(), String> {
    let name = d.name.trim().to_uppercase();
    validate_chip_name(s, &name)?;
    let colour = Colour::rgb(d.colour[0], d.colour[1], d.colour[2]);
    let desc = s.editor.finished_description(&name, colour);
    let file = s.project.save_chip(&desc)?;
    s.circuits.mark_seen();
    s.editor.chip = desc;
    s.editor.saved_name = Some(name.clone());
    s.editor.dirty = false;
    s.rebuild_sim();
    s.notify(format!("Saved {name} in {file}"));
    Ok(())
}

fn library_dialog(s: &mut Session, ctx: &Context) {
    let Some(mut d) = s.menus.library.take() else { return };
    let mut open = true;
    let mine = s.project.name().to_ascii_uppercase();
    egui::Window::new("LIBRARY")
        .open(&mut open)
        .collapsible(false)
        .default_size([560.0, 420.0])
        .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
        .show(ctx, |ui| {
            ui.columns(2, |cols| {
                egui::ScrollArea::vertical()
                    .id_salt("lib_list")
                    .max_height(380.0)
                    .show(&mut cols[0], |ui| {
                        let collections = s.project.description.chip_collections.clone();
                        for c in collections {
                            egui::CollapsingHeader::new(&c.name)
                                .default_open(c.name == mine)
                                .show(ui, |ui| {
                                    for chip in &c.chips {
                                        let selected = d.selected.as_deref() == Some(chip.as_str());
                                        if ui
                                            .selectable_label(selected, display_name(&s.project.library, chip))
                                            .clicked()
                                        {
                                            d.selected = Some(chip.clone());
                                            d.confirm_delete = false;
                                            d.error = None;
                                        }
                                    }
                                });
                        }
                    });
                let ui = &mut cols[1];
                let Some(sel) = d.selected.clone() else {
                    ui.label(RichText::new("Select a chip").weak());
                    return;
                };
                let Some(desc) = s.project.library.get(&sel).cloned() else {
                    return;
                };
                ui.heading(display_name(&s.project.library, &sel));
                let system = s.project.library.is_system(&sel);
                let builtin = desc.chip_type != ChipType::Custom || system;
                ui.label(if system {
                    "74LS logic chip (library/ttl74.drl), in every project"
                } else if builtin {
                    "Built-in"
                } else {
                    "Chip of the project"
                });
                ui.label(format!(
                    "{} inputs, {} outputs",
                    desc.input_pins.len(),
                    desc.output_pins.len()
                ));
                if let Some(Key::Builtin { spec, .. }) = s.project.library.key(&sel) {
                    ui.label(RichText::new(spec.doc).weak());
                }
                if desc.chip_type == ChipType::Custom {
                    let users = s.project.library.drl.users_of(&sel);
                    ui.label(format!("Used by {} chip(s)", users.len()));
                }
                ui.add_space(8.0);
                if ui.button("Place").clicked() {
                    start_placing(s, &sel);
                    d.selected = None;
                    s.menus.library = None;
                    return;
                }
                let starred = s
                    .project
                    .description
                    .starred_list
                    .iter()
                    .any(|i| !i.is_collection && i.name.eq_ignore_ascii_case(&sel));
                if ui
                    .button(if starred {
                        "Remove from bottom bar"
                    } else {
                        "Add to bottom bar"
                    })
                    .clicked()
                {
                    let list = &mut s.project.description.starred_list;
                    if starred {
                        list.retain(|i| i.is_collection || !i.name.eq_ignore_ascii_case(&sel));
                    } else {
                        list.push(StarredItem {
                            name: sel.clone(),
                            is_collection: false,
                        });
                    }
                    s.save_settings();
                }
                if builtin {
                    return;
                }
                if ui.button("Edit").clicked() {
                    if s.editor.dirty {
                        d.error = Some("Save or discard the current chip first".into());
                    } else {
                        s.open_named(&sel);
                        d.selected = None;
                        s.menus.library = None;
                        return;
                    }
                }
                if d.confirm_delete {
                    ui.label("Delete this chip from its .drl file?");
                    ui.horizontal(|ui| {
                        if ui.button("Delete").clicked() {
                            match s.project.delete_chip(&sel) {
                                Ok(()) => {
                                    s.circuits.mark_seen();
                                    if s.editor
                                        .saved_name
                                        .as_deref()
                                        .is_some_and(|n| n.eq_ignore_ascii_case(&sel))
                                    {
                                        s.open_chip(editor::new_chip(), None);
                                    }
                                    d.selected = None;
                                }
                                Err(e) => d.error = Some(e),
                            }
                            d.confirm_delete = false;
                        }
                        if ui.button("Cancel").clicked() {
                            d.confirm_delete = false;
                        }
                    });
                } else if ui.button("Delete").clicked() {
                    d.confirm_delete = true;
                }
                if let Some(e) = &d.error {
                    ui.colored_label(Color32::from_rgb(240, 110, 100), e);
                }
            });
        });
    if open && s.menus.library.is_none() && !matches!(s.canvas.mode, Mode::Placing(_)) {
        s.menus.library = Some(d);
    }
}

fn prefs_dialog(s: &mut Session, ctx: &Context) {
    if !s.menus.prefs {
        return;
    }
    let mut open = true;
    let mut changed = false;
    let mut power = false;
    window("PREFERENCES").open(&mut open).show(ctx, |ui| {
        let d = &mut s.project.description;
        let modes = ["Always", "On hover", "Never"];
        egui::Grid::new("prefs")
            .num_columns(2)
            .spacing([16.0, 8.0])
            .show(ui, |ui| {
                for (label, value) in [
                    ("Main pin names", &mut d.prefs_main_pin_names_display_mode),
                    ("Chip pin names", &mut d.prefs_chip_pin_names_display_mode),
                ] {
                    ui.label(label);
                    egui::ComboBox::from_id_salt(label)
                        .selected_text(modes[(*value as usize).min(2)])
                        .show_ui(ui, |ui| {
                            for (i, m) in modes.iter().enumerate() {
                                changed |= ui.selectable_value(value, i as u8, *m).changed();
                            }
                        });
                    ui.end_row();
                }
                let toggles = [
                    ("Grid", &mut d.prefs_grid_display_mode, ["Off", "On"]),
                    ("Snap to grid", &mut d.prefs_snapping, ["While holding Ctrl", "Always"]),
                    (
                        "Straight wires",
                        &mut d.prefs_straight_wires,
                        ["While holding Shift", "Always"],
                    ),
                ];
                for (label, value, names) in toggles {
                    ui.label(label);
                    egui::ComboBox::from_id_salt(label)
                        .selected_text(names[(*value as usize).min(1)])
                        .show_ui(ui, |ui| {
                            for (i, m) in names.iter().enumerate() {
                                changed |= ui.selectable_value(value, i as u8, *m).changed();
                            }
                        });
                    ui.end_row();
                }
                ui.label("Power up at");
                egui::ComboBox::from_id_salt("power up")
                    .selected_text(if d.prefs_power_up_unknown { "x (unknown)" } else { "0" })
                    .show_ui(ui, |ui| {
                        power |= ui.selectable_value(&mut d.prefs_power_up_unknown, false, "0").changed();
                        power |= ui
                            .selectable_value(&mut d.prefs_power_up_unknown, true, "x (unknown)")
                            .changed();
                    });
                ui.end_row();
            });
    });
    if power {
        s.rebuild_sim();
        changed = true;
    }
    if changed {
        s.save_settings();
    }
    if !open {
        s.menus.prefs = false;
        s.save_settings();
    }
}

// ------------------------------------------------------------------------
// Context menu
// ------------------------------------------------------------------------

/// Context menu for whatever was right-clicked.
pub fn context_menu(s: &mut Session, ui: &mut Ui, target: &mut Option<Hit>) {
    let element = match target {
        Some(Hit::SubChip(id)) => Some(Element::SubChip(*id)),
        Some(Hit::DevPin(id) | Hit::DevToggle(id, _)) => Some(Element::DevPin(*id)),
        Some(Hit::Pin(p)) => Some(p.owner),
        Some(Hit::Wire(i, _)) => {
            let i = *i;
            if ui.button("Delete wire").clicked() {
                s.delete_wire(i);
                *target = None;
                ui.close();
            }
            None
        }
        None => {
            ui.label(RichText::new("Nothing here").weak());
            None
        }
    };
    match element {
        Some(Element::SubChip(id)) => subchip_menu(s, ui, id, target),
        Some(Element::DevPin(id)) => dev_pin_menu(s, ui, id, target),
        None => {}
    }
}

/// Gives subchip `id` another box (another width, more inputs).
fn rekey(s: &mut Session, id: i32, key: &Key) {
    let Some(k) = s.project.library.ensure(&key.text()) else {
        return;
    };
    s.editor.checkpoint();
    if let Some(c) = s.editor.chip.sub_chips.iter_mut().find(|c| c.id == id) {
        c.name = k;
    }
    s.rebuild_sim();
}

#[allow(clippy::too_many_lines)]
fn subchip_menu(s: &mut Session, ui: &mut Ui, id: i32, target: &mut Option<Hit>) {
    let Some(sub) = s.editor.subchip(id).cloned() else {
        return;
    };
    let Some(desc) = s.project.library.get(&sub.name).cloned() else {
        return;
    };
    let key = s.project.library.key(&sub.name);
    ui.label(RichText::new(display_name(&s.project.library, &sub.name)).strong());
    ui.horizontal(|ui| {
        ui.label("Name");
        let mut label = sub.label.clone();
        let r = ui.add(egui::TextEdit::singleline(&mut label).desired_width(120.0));
        if r.changed()
            && let Some(c) = s.editor.chip.sub_chips.iter_mut().find(|c| c.id == id)
        {
            c.label = label;
            s.editor.dirty = true;
        }
        if r.lost_focus() {
            s.rebuild_sim();
        }
    });
    match &key {
        Some(Key::Builtin {
            spec, width, inputs, ..
        }) => {
            if !spec.fixed && spec.has_data_width() {
                let mut w = *width;
                ui.horizontal(|ui| {
                    ui.label("Width");
                    if ui.add(egui::DragValue::new(&mut w).range(1..=64)).changed()
                        && let Some(k) = key.as_ref().and_then(|k| k.with_width(w))
                    {
                        rekey(s, id, &k);
                    }
                });
            }
            if spec.variadic {
                let mut n = *inputs;
                ui.horizontal(|ui| {
                    ui.label("Inputs");
                    if ui.add(egui::DragValue::new(&mut n).range(2..=26)).changed() {
                        let k = Key::Builtin {
                            spec,
                            width: *width,
                            addr: 0,
                            inputs: n,
                        };
                        rekey(s, id, &k);
                    }
                });
            }
            if let Some(Key::Builtin {
                spec,
                width,
                addr,
                inputs,
            }) = &key
                && !spec.fixed
                && spec.has_addr_width()
            {
                let mut a = *addr;
                ui.horizontal(|ui| {
                    ui.label("Address bits");
                    if ui.add(egui::DragValue::new(&mut a).range(1..=20)).changed() {
                        let k = Key::Builtin {
                            spec,
                            width: *width,
                            addr: a,
                            inputs: *inputs,
                        };
                        rekey(s, id, &k);
                    }
                });
            }
            options_field(
                s,
                ui,
                id,
                &sub.options,
                "options, e.g. period=1us, delay=10ns, data=[1, 2]",
            );
        }
        Some(Key::Const(w)) => {
            let w = *w;
            ui.horizontal(|ui| {
                ui.label("Width");
                let mut nw = w;
                if ui.add(egui::DragValue::new(&mut nw).range(1..=64)).changed() {
                    rekey(s, id, &Key::Const(nw));
                }
            });
            options_field(s, ui, id, &sub.options, "value: 42, 0x2A or 0b101010");
        }
        Some(Key::Custom(name)) if !s.project.library.is_system(name) && ui.button("Edit this chip").clicked() => {
            if s.editor.dirty {
                s.notify("Save or discard the current chip first");
            } else {
                let n = name.clone();
                s.open_named(&n);
            }
            ui.close();
        }
        _ => {}
    }
    if !desc.output_pins.is_empty() {
        ui.menu_button("Output colour", |ui| {
            for c in PinColour::ALL {
                if colour_button(ui, c).clicked() {
                    if let Some(sc) = s.editor.chip.sub_chips.iter_mut().find(|x| x.id == id) {
                        sc.output_pin_colour_info = desc
                            .output_pins
                            .iter()
                            .map(|p| OutputPinColourInfo {
                                pin_colour: c,
                                pin_id: p.id,
                            })
                            .collect();
                    }
                    s.editor.dirty = true;
                    ui.close();
                }
            }
        });
    }
    ui.horizontal(|ui| {
        ui.label("Rotate");
        for (label, clockwise) in [("\u{21bb} R", true), ("\u{21ba} Shift+R", false)] {
            if ui.button(label).clicked() {
                s.editor.selection = vec![Element::SubChip(id)];
                s.editor.rotate_selection(clockwise);
            }
        }
    });
    ui.separator();
    if ui.button("Delete").clicked() {
        s.editor.selection = vec![Element::SubChip(id)];
        s.delete_selection();
        *target = None;
        ui.close();
    }
}

/// A text field for a subchip's options, applied on Enter or when it loses focus.
fn options_field(s: &mut Session, ui: &mut Ui, id: i32, current: &str, hint: &str) {
    if s.menus.options.as_ref().is_none_or(|(i, _)| *i != id) {
        s.menus.options = Some((id, current.to_string()));
    }
    let Some((_, text)) = s.menus.options.as_mut() else {
        return;
    };
    let r = ui.add(egui::TextEdit::singleline(text).desired_width(240.0).hint_text(hint));
    if r.lost_focus() && *text != current {
        let t = text.clone();
        s.editor.checkpoint();
        if let Some(c) = s.editor.chip.sub_chips.iter_mut().find(|c| c.id == id) {
            c.options = t;
        }
        s.rebuild_sim();
    }
}

fn colour_button(ui: &mut Ui, c: PinColour) -> egui::Response {
    let font = egui::TextStyle::Button.resolve(ui.style());
    let mut job = egui::text::LayoutJob::default();
    // One swatch per value: 1, then 0.
    for on in [true, false] {
        job.append(
            "\u{25a0}",
            0.0,
            egui::TextFormat::simple(font.clone(), theme::bit(c, Some(on))),
        );
    }
    job.append(
        &format!(" {c:?}"),
        0.0,
        egui::TextFormat::simple(font, ui.visuals().text_color()),
    );
    ui.add(egui::Button::new(job))
}

fn dev_pin_menu(s: &mut Session, ui: &mut Ui, id: i32, target: &mut Option<Hit>) {
    let Some((pin, is_input)) = s.editor.dev_pin(id).map(|(p, i)| (p.clone(), i)) else {
        return;
    };
    ui.label(RichText::new(if is_input { "INPUT PIN" } else { "OUTPUT PIN" }).strong());
    ui.horizontal(|ui| {
        ui.label("Name");
        let mut name = pin.name.clone();
        let r = ui.add(egui::TextEdit::singleline(&mut name).desired_width(120.0));
        if r.changed()
            && let Some(p) = s.editor.dev_pin_mut(id)
        {
            p.name = identifier(&name.to_uppercase());
            s.editor.dirty = true;
        }
        if r.lost_focus() {
            s.rebuild_sim();
        }
    });
    ui.horizontal(|ui| {
        ui.label("Width");
        let mut w = pin.width;
        if ui.add(egui::DragValue::new(&mut w).range(1..=64)).changed() {
            s.editor.checkpoint();
            if let Some(p) = s.editor.dev_pin_mut(id) {
                p.width = w;
            }
            s.inputs.remove(&id);
            s.rebuild_sim();
        }
    });
    if is_input
        && ui
            .button("Float (z)")
            .on_hover_text("Leave the input undriven")
            .clicked()
    {
        s.set_input(id, drl_core::Logic::z(pin.width));
        ui.close();
    }
    ui.menu_button("Colour", |ui| {
        for c in PinColour::ALL {
            if colour_button(ui, c).clicked() {
                if let Some(p) = s.editor.dev_pin_mut(id) {
                    p.colour = c;
                }
                s.editor.dirty = true;
                ui.close();
            }
        }
    });
    ui.menu_button("Value display", |ui| {
        for m in PinValueDisplayMode::ALL {
            let label = match m {
                PinValueDisplayMode::Off => "Off",
                PinValueDisplayMode::Unsigned => "Unsigned",
                PinValueDisplayMode::Signed => "Signed",
                PinValueDisplayMode::Hex => "Hex",
                PinValueDisplayMode::Binary => "Binary",
            };
            if ui.selectable_label(pin.value_display_mode == m, label).clicked() {
                if let Some(p) = s.editor.dev_pin_mut(id) {
                    p.value_display_mode = m;
                }
                s.editor.dirty = true;
                ui.close();
            }
        }
    });
    ui.separator();
    if ui.button("Delete").clicked() {
        s.editor.selection = vec![Element::DevPin(id)];
        s.delete_selection();
        *target = None;
        ui.close();
    }
}
