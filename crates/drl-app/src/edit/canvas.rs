//! The circuit canvas: drawing and mouse/keyboard interaction.
//! (After DigitalBinaryLogic's canvas, from Digital Logic Sim: see LICENSE-DLS.)

use drl_core::Logic;

use super::boxes::ChipLibrary;
use super::model::{
    ChipDescription, ChipType, GRID, NameDisplayLocation, PIN_RADIUS, PinAddress, PinColour, PinValueDisplayMode,
    WireConnectionType, pin_height,
};
use super::sim::Simulator;
use egui::{
    Align2, Color32, CornerRadius, FontId, Key, Painter, PointerButton, Pos2, Rect, Sense, Shape, Stroke, StrokeKind,
    Ui, Vec2, pos2, vec2,
};

use super::editor::{self, DevPinGeom, Element, PinGeom, body_rect, dev_pin_geom, snap, v};
use super::session::Session;
use super::theme;

/// Maps world coordinates (y up) to screen pixels.
#[derive(Clone, Copy, Debug)]
pub struct Camera {
    /// World point at the centre of the view.
    pub centre: Vec2,
    /// Pixels per world unit.
    pub zoom: f32,
    /// Screen area of the canvas.
    pub screen: Rect,
}

impl Default for Camera {
    fn default() -> Self {
        Camera {
            centre: Vec2::ZERO,
            zoom: 90.0,
            screen: Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0)),
        }
    }
}

impl Camera {
    /// World → screen.
    pub fn to_screen(self, w: Vec2) -> Pos2 {
        let c = self.screen.center();
        pos2(
            c.x + (w.x - self.centre.x) * self.zoom,
            c.y - (w.y - self.centre.y) * self.zoom,
        )
    }

    /// Screen → world.
    pub fn to_world(self, p: Pos2) -> Vec2 {
        let c = self.screen.center();
        vec2(
            (p.x - c.x) / self.zoom + self.centre.x,
            -(p.y - c.y) / self.zoom + self.centre.y,
        )
    }

    /// World rect → screen rect.
    pub fn rect(&self, r: Rect) -> Rect {
        Rect::from_two_pos(
            self.to_screen(vec2(r.min.x, r.min.y)),
            self.to_screen(vec2(r.max.x, r.max.y)),
        )
    }

    /// World length → pixels.
    pub fn len(&self, l: f32) -> f32 {
        l * self.zoom
    }
}

/// What the player is doing on the canvas.
#[derive(Clone, Debug, Default)]
pub enum Mode {
    /// Nothing in progress.
    #[default]
    Idle,
    /// A chip follows the mouse, waiting to be placed.
    Placing(Placing),
    /// A wire is being drawn.
    Wiring(Wiring),
    /// Selected elements follow the mouse.
    Moving {
        /// Elements being moved.
        elements: Vec<Element>,
        /// Anchor element's position minus the mouse at grab time.
        grab: Vec2,
        /// Element whose position is snapped.
        anchor: Element,
        /// Description before the move, for undo.
        before: Box<ChipDescription>,
        /// Whether anything moved.
        moved: bool,
    },
    /// Rubber-band selection.
    BoxSelect {
        /// Corner where the drag started.
        start: Vec2,
    },
}

/// A chip waiting to be placed.
#[derive(Clone, Debug)]
pub struct Placing {
    /// Library key.
    pub name: String,
    /// Quarter turns clockwise.
    pub rotation: u8,
}

/// A wire being drawn.
#[derive(Clone, Debug)]
pub struct Wiring {
    /// The pin the wire started from.
    pub start: PinGeom,
    /// Points so far (the first is the start).
    pub points: Vec<Vec2>,
    /// Started from a point on another wire.
    pub branch: bool,
}

/// What is under the mouse.
#[derive(Clone, Debug)]
pub enum Hit {
    /// A pin.
    Pin(PinGeom),
    /// The state display of an input dev pin, and which bit.
    DevToggle(i32, u32),
    /// A dev pin (handle or output display).
    DevPin(i32),
    /// A subchip body.
    SubChip(i32),
    /// A wire, with the nearest point on it.
    Wire(usize, Vec2),
}

/// Canvas state kept between frames.
#[derive(Default)]
pub struct Canvas {
    /// View.
    pub cam: Camera,
    /// Current interaction.
    pub mode: Mode,
    /// Target of the open context menu.
    pub context: Option<Hit>,
    /// Mouse position in the world (last known).
    pub mouse: Vec2,
    /// True if the next frame should centre the view on the chip.
    pub fit_pending: bool,
    /// Terminal screens drawn last frame (world rect, subchip id), for clicking.
    pub terminals: Vec<(Rect, i32)>,
    /// The terminal that receives typed keys, after a click on its screen.
    pub typing: Option<i32>,
}

/// Faces drawn in one frame that react to the mouse.
#[derive(Default)]
pub struct Faces {
    /// Terminal screens.
    pub terminals: Vec<(Rect, i32)>,
}

fn dist_to_segment(p: Vec2, a: Vec2, b: Vec2) -> (f32, Vec2) {
    let ab = b - a;
    let t = if ab.length_sq() > 0.0 {
        ((p - a).dot(ab) / ab.length_sq()).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let q = a + ab * t;
    ((p - q).length(), q)
}

fn wire_thickness(width: u32) -> f32 {
    match width {
        0 | 1 => 0.025,
        2..=4 => 0.035,
        5..=8 => 0.045,
        9..=12 => 0.05,
        13..=16 => 0.055,
        _ => 0.065,
    }
}

/// Level of bit `i`: `None` when it is `z` or `x`.
fn level(s: Logic, i: u32) -> Option<bool> {
    let m = 1u64 << i.min(63);
    if (s.z_mask() | s.unk()) & m != 0 {
        None
    } else {
        Some(s.val() & m != 0)
    }
}

/// Colour of bit `i` of a pin display.
fn bit_colour(colour: PinColour, s: Logic, i: u32) -> Color32 {
    let m = 1u64 << i.min(63);
    if s.unk() & m != 0 && s.z_mask() & m == 0 {
        theme::UNKNOWN
    } else {
        theme::bit(colour, level(s, i))
    }
}

fn pin_hit(p: &PinGeom, m: Vec2) -> bool {
    let h = (pin_height(p.width) / 2.0).max(PIN_RADIUS * 1.3);
    let r = PIN_RADIUS * 1.3;
    // Pins on left/right edges are tall; on top/bottom edges, wide.
    let (hx, hy) = if p.dir.x.abs() > 0.5 { (r, h) } else { (h, r) };
    (m.x - p.pos.x).abs() <= hx && (m.y - p.pos.y).abs() <= hy
}

/// How a label next to a pin facing `dir` is anchored.
fn label_anchor(dir: Vec2) -> Align2 {
    if dir.x > 0.5 {
        Align2::LEFT_CENTER
    } else if dir.x < -0.5 {
        Align2::RIGHT_CENTER
    } else if dir.y > 0.5 {
        Align2::CENTER_BOTTOM
    } else {
        Align2::CENTER_TOP
    }
}

/// Which bit of a dev pin display is under `m` (index 0 = least significant).
fn toggle_bit(g: &DevPinGeom, width: u32, m: Vec2) -> Option<u32> {
    let w = width;
    if w == 1 {
        return ((m - g.centre).length() <= editor::DEV_STATE_RADIUS).then_some(0);
    }
    if !g.display.contains(pos2(m.x, m.y)) {
        return None;
    }
    let cols = editor::DEV_COLS;
    let col = ((m.x - g.display.min.x) / editor::DEV_SQUARE)
        .floor()
        .clamp(0.0, (cols - 1) as f32) as u32;
    let row = ((g.display.max.y - m.y) / editor::DEV_SQUARE).floor().max(0.0) as u32;
    let k = row * cols + col;
    (k < w).then(|| w - 1 - k)
}

/// Finds what is under `m`, topmost first.
pub fn hit_test(s: &Session, m: Vec2, pins: &[PinGeom], paths: &[Vec<Vec2>]) -> Option<Hit> {
    let ed = &s.editor;
    // Dev pins: toggles and handles.
    for (p, is_input) in ed
        .chip
        .input_pins
        .iter()
        .map(|p| (p, true))
        .chain(ed.chip.output_pins.iter().map(|p| (p, false)))
    {
        let g = dev_pin_geom(v(p.position), is_input, p.width);
        if is_input && let Some(t) = toggle_bit(&g, p.width, m) {
            return Some(Hit::DevToggle(p.id, t));
        }
        if g.handle.expand(0.03).contains(pos2(m.x, m.y)) || (!is_input && g.display.contains(pos2(m.x, m.y))) {
            return Some(Hit::DevPin(p.id));
        }
    }
    if let Some(p) = pins.iter().find(|p| pin_hit(p, m)) {
        return Some(Hit::Pin(p.clone()));
    }
    for sub in ed.chip.sub_chips.iter().rev() {
        if let Some(desc) = s.project.library.get(&sub.name)
            && body_rect(desc, v(sub.position), sub.rotation).contains(pos2(m.x, m.y))
        {
            return Some(Hit::SubChip(sub.id));
        }
    }
    let tolerance = (6.0 / s.canvas.cam.zoom).max(0.04);
    let mut best: Option<(f32, usize, Vec2)> = None;
    for (i, path) in paths.iter().enumerate() {
        for seg in path.windows(2) {
            let (d, q) = dist_to_segment(m, seg[0], seg[1]);
            if d <= tolerance && best.is_none_or(|b| d < b.0) {
                best = Some((d, i, q));
            }
        }
    }
    best.map(|(_, i, q)| Hit::Wire(i, q))
}

fn straighten(prev: Vec2, p: Vec2) -> Vec2 {
    let d = p - prev;
    if d.x.abs() >= d.y.abs() {
        vec2(p.x, prev.y)
    } else {
        vec2(prev.x, p.y)
    }
}

/// Shows the canvas and handles its input.
pub fn show(s: &mut Session, ui: &mut Ui) {
    let (response, painter) = ui.allocate_painter(ui.available_size(), Sense::click_and_drag());
    s.canvas.cam.screen = response.rect;
    if s.canvas.fit_pending {
        s.canvas.fit_pending = false;
        fit_view(s);
    }
    painter.rect_filled(response.rect, CornerRadius::ZERO, theme::BACKGROUND);

    // ---- Camera: zoom with the wheel, pan with middle or right drag ----
    let hover = response.hover_pos();
    if let Some(hp) = hover {
        let (scroll, pinch) = ui.input(|i| (i.smooth_scroll_delta().y, i.zoom_delta()));
        let factor = (scroll * 0.0018).exp() * pinch;
        if (factor - 1.0).abs() > 1e-4 {
            let before = s.canvas.cam.to_world(hp);
            s.canvas.cam.zoom = (s.canvas.cam.zoom * factor).clamp(8.0, 1200.0);
            let after = s.canvas.cam.to_world(hp);
            s.canvas.cam.centre += before - after;
        }
    }
    if response.dragged_by(PointerButton::Middle) || response.dragged_by(PointerButton::Secondary) {
        let d = response.drag_delta();
        s.canvas.cam.centre -= vec2(d.x, -d.y) / s.canvas.cam.zoom;
    }

    let lib = s.project.library.clone();
    let pins = s.editor.pins(&lib);
    let paths: Vec<Vec<Vec2>> = s
        .editor
        .chip
        .wires
        .iter()
        .map(|w| s.editor.wire_path(w, &pins))
        .collect();
    if let Some(hp) = hover {
        s.canvas.mouse = s.canvas.cam.to_world(hp);
    }
    let m = s.canvas.mouse;
    let hit = hover.and_then(|_| hit_test(s, m, &pins, &paths));
    let (shift, command) = ui.input(|i| (i.modifiers.shift, i.modifiers.command));
    let snapping = s.project.description.prefs_snapping == 1 || command;
    let straight = s.project.description.prefs_straight_wires == 1 || shift;

    // ---- Mouse ----
    let (pressed, released) = ui.input(|i| (i.pointer.primary_pressed(), i.pointer.primary_released()));
    let terminal = s
        .canvas
        .terminals
        .iter()
        .find(|(r, _)| r.contains(pos2(m.x, m.y)))
        .map(|(_, c)| *c);
    let mut on_terminal = false;
    if pressed && hover.is_some() {
        // Clicking a terminal's screen gives it the keyboard; clicking
        // anywhere else takes the keyboard back.
        s.canvas.typing = terminal.filter(|_| matches!(s.canvas.mode, Mode::Idle) && !shift);
        on_terminal = s.canvas.typing.is_some();
    }
    if pressed && hover.is_some() && !on_terminal {
        on_press(s, m, hit.clone(), shift, snapping, straight, &paths);
    }
    if let Mode::Moving {
        elements,
        grab,
        anchor,
        moved,
        ..
    } = &mut s.canvas.mode
        && ui.input(|i| i.pointer.primary_down())
    {
        let target = if snapping { snap(m + *grab) } else { m + *grab };
        if let Some(current) = s.editor.position(*anchor) {
            let delta = target - current;
            if delta.length_sq() > 1e-10 {
                let els = elements.clone();
                s.editor.move_elements(&els, delta);
                *moved = true;
            }
        }
    }
    if released {
        match std::mem::take(&mut s.canvas.mode) {
            Mode::Moving { before, moved, .. } => {
                if moved {
                    s.editor.checkpoint_from(*before);
                }
            }
            Mode::BoxSelect { start } => {
                let r = Rect::from_two_pos(pos2(start.x, start.y), pos2(m.x, m.y));
                let mut found: Vec<Element> = s
                    .editor
                    .chip
                    .sub_chips
                    .iter()
                    .map(|c| Element::SubChip(c.id))
                    .chain(
                        s.editor
                            .chip
                            .input_pins
                            .iter()
                            .chain(&s.editor.chip.output_pins)
                            .map(|p| Element::DevPin(p.id)),
                    )
                    .filter(|e| s.editor.bounds(*e, &lib).is_some_and(|b| b.intersects(r)))
                    .collect();
                if !shift {
                    s.editor.selection.clear();
                }
                found.retain(|e| !s.editor.selection.contains(e));
                s.editor.selection.extend(found);
            }
            other => s.canvas.mode = other,
        }
    }
    if response.secondary_clicked() {
        match s.canvas.mode {
            Mode::Placing(_) | Mode::Wiring(_) => {
                s.canvas.mode = Mode::Idle;
                s.canvas.context = None;
            }
            _ => s.canvas.context = hit.clone(),
        }
    }

    // ---- Keyboard ----
    if !ui.ctx().egui_wants_keyboard_input() {
        handle_keys(s, ui, &hit);
    }

    // ---- Drawing ----
    let sim_guard = s.runner.lock();
    let sim = &sim_guard.sim;
    draw_grid(
        &painter,
        &s.canvas.cam,
        s.project.description.prefs_grid_display_mode == 1,
    );
    let hovered_wire = match &hit {
        Some(Hit::Wire(i, _)) if matches!(s.canvas.mode, Mode::Idle) => Some(*i),
        _ => None,
    };
    draw_wires(&painter, s, sim, &pins, &paths, hovered_wire);
    let faces = draw_subchips(&painter, s, sim, &lib, &hit);
    draw_dev_pins(&painter, s, sim, &hit);
    drop(sim_guard);
    s.canvas.terminals = faces.terminals;
    draw_mode_overlay(&painter, s, &lib, &pins, m, snapping, straight);
    if let Some(Hit::Pin(p)) = &hit
        && s.project.description.prefs_chip_pin_names_display_mode != 2
    {
        draw_label(
            &painter,
            &s.canvas.cam,
            p.pos + p.dir * 0.15,
            &p.name,
            label_anchor(p.dir),
        );
    }

    // ---- Context menu ----
    let mut context = s.canvas.context.clone();
    response.context_menu(|ui| super::menus::context_menu(s, ui, &mut context));
    if !response.context_menu_opened() && !response.secondary_clicked() {
        context = None;
    }
    s.canvas.context = context;

    if !s.runner.lock().paused || !matches!(s.canvas.mode, Mode::Idle) {
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(16));
    }
}

#[allow(clippy::too_many_arguments)]
fn on_press(
    s: &mut Session,
    m: Vec2,
    hit: Option<Hit>,
    shift: bool,
    snapping: bool,
    straight: bool,
    paths: &[Vec<Vec2>],
) {
    s.canvas.context = None;
    let lib = s.project.library.clone();
    match std::mem::take(&mut s.canvas.mode) {
        Mode::Placing(p) => {
            let pos = if snapping { snap(m) } else { m };
            let placed = s.place(&p.name, pos);
            if let Some(id) = placed {
                s.editor.set_rotation(id, p.rotation);
            }
            let _ = &lib;
            match placed {
                Some(_) if shift => {
                    s.canvas.mode = Mode::Placing(Placing {
                        name: p.name,
                        rotation: p.rotation,
                    })
                }
                Some(_) => {}
                None => s.canvas.mode = Mode::Placing(p),
            }
        }
        Mode::Wiring(mut w) => {
            if let Some(Hit::Pin(target)) = &hit {
                if target.is_source != w.start.is_source
                    && target.width == w.start.width
                    && target.address != w.start.address
                {
                    let mut points = w.points.clone();
                    points.push(target.pos);
                    let (src, dst) = if w.start.is_source {
                        (&w.start, target)
                    } else {
                        points.reverse();
                        (target, &w.start)
                    };
                    let branch = w.branch && w.start.is_source;
                    s.connect(src.address, dst.address, points, branch);
                    return;
                }
                // Say why the wire cannot end here, instead of ignoring the click.
                if target.address != w.start.address {
                    let why = if target.is_source == w.start.is_source {
                        if target.is_source {
                            "both pins are outputs; connect an output to an input".to_string()
                        } else {
                            "both pins are inputs; connect an output to an input".to_string()
                        }
                    } else {
                        let (a, b) = (w.start.width, target.width);
                        format!(
                            "{} has {a} bit(s) but {} has {b}: change a width (right-click), or use SPLIT/JOIN boxes",
                            w.start.name, target.name
                        )
                    };
                    s.notify(format!("Cannot connect: {why}"));
                }
                s.canvas.mode = Mode::Wiring(w);
                return;
            }
            let last = w.points.last().copied().unwrap_or(m);
            let mut p = if snapping { snap(m) } else { m };
            if straight {
                p = straighten(last, p);
            }
            w.points.push(p);
            s.canvas.mode = Mode::Wiring(w);
        }
        _ => match hit {
            Some(Hit::DevToggle(id, t)) => s.toggle_input(id, t),
            Some(Hit::Pin(p)) => {
                let start = p.pos;
                s.canvas.mode = Mode::Wiring(Wiring {
                    start: p,
                    points: vec![start],
                    branch: false,
                });
            }
            Some(Hit::Wire(i, q)) => {
                // Branch a new wire off an existing one, from its source.
                let pins = s.editor.pins(&lib);
                let src = s.editor.chip.wires.get(i).map(|w| w.source_pin_address);
                if let Some(start) = src.and_then(|a| pins.into_iter().find(|p| p.address == a)) {
                    let _ = paths;
                    s.canvas.mode = Mode::Wiring(Wiring {
                        start,
                        points: vec![q],
                        branch: true,
                    });
                }
            }
            Some(Hit::DevPin(id)) => start_move(s, Element::DevPin(id), m, shift),
            Some(Hit::SubChip(id)) => start_move(s, Element::SubChip(id), m, shift),
            None => {
                if !shift {
                    s.editor.selection.clear();
                }
                s.canvas.mode = Mode::BoxSelect { start: m };
            }
        },
    }
}

fn start_move(s: &mut Session, e: Element, m: Vec2, shift: bool) {
    if !s.editor.selection.contains(&e) {
        if !shift {
            s.editor.selection.clear();
        }
        s.editor.selection.push(e);
    } else if shift {
        s.editor.selection.retain(|x| *x != e);
        return;
    }
    let anchor_pos = s.editor.position(e).unwrap_or(m);
    s.canvas.mode = Mode::Moving {
        elements: s.editor.selection.clone(),
        grab: anchor_pos - m,
        anchor: e,
        before: Box::new(s.editor.chip.clone()),
        moved: false,
    };
}

/// Sends typed keys to a terminal: text as ASCII, Enter as CR, Backspace as
/// 8. Esc gives the keyboard back to the editor.
fn type_into(s: &mut Session, ui: &Ui, term: i32) {
    let events = ui.input(|i| i.events.clone());
    let mut bytes = Vec::new();
    for e in &events {
        match e {
            egui::Event::Text(t) => {
                bytes.extend(t.chars().filter(|c| c.is_ascii_graphic() || *c == ' ').map(|c| c as u8))
            }
            egui::Event::Key { key, pressed: true, .. } => match key {
                Key::Enter => bytes.push(b'\r'),
                Key::Backspace => bytes.push(8),
                Key::Escape => s.canvas.typing = None,
                _ => {}
            },
            _ => {}
        }
    }
    if !bytes.is_empty() {
        let mut shared = s.runner.lock();
        for b in bytes {
            shared.sim.type_into_terminal(term, b);
        }
    }
}

fn handle_keys(s: &mut Session, ui: &Ui, hit: &Option<Hit>) {
    if let Some(term) = s.canvas.typing {
        type_into(s, ui, term);
        return;
    }
    let (esc, del, undo, redo, save, dup, events) = ui.input(|i| {
        let cmd = i.modifiers.command;
        (
            i.key_pressed(Key::Escape),
            i.key_pressed(Key::Delete) || i.key_pressed(Key::Backspace),
            cmd && !i.modifiers.shift && i.key_pressed(Key::Z),
            cmd && (i.key_pressed(Key::Y) || (i.modifiers.shift && i.key_pressed(Key::Z))),
            cmd && i.key_pressed(Key::S),
            cmd && i.key_pressed(Key::D),
            i.events.clone(),
        )
    });
    let _ = events;
    // R turns the chip being placed, or the selected chips, a quarter turn
    // clockwise; Shift+R turns them back.
    let (rotate, back) = ui.input(|i| (i.key_pressed(Key::R) && !i.modifiers.command, i.modifiers.shift));
    if rotate {
        if let Mode::Placing(p) = &mut s.canvas.mode {
            p.rotation = (p.rotation + if back { 3 } else { 1 }) % 4;
        } else {
            s.editor.rotate_selection(!back);
        }
    }
    if esc {
        match s.canvas.mode {
            Mode::Idle if s.editor.selection.is_empty() => s.menus.open_pause(),
            Mode::Idle => s.editor.selection.clear(),
            _ => s.canvas.mode = Mode::Idle,
        }
    }
    if del {
        if let Mode::Wiring(w) = &mut s.canvas.mode {
            if w.points.len() > 1 {
                w.points.pop();
            } else {
                s.canvas.mode = Mode::Idle;
            }
        } else if !s.editor.selection.is_empty() {
            s.delete_selection();
        } else if let Some(Hit::Wire(i, _)) = hit {
            s.delete_wire(*i);
        }
    }
    if undo {
        s.undo();
    }
    if redo {
        s.redo();
    }
    if save {
        s.menus.open_save(&s.editor);
    }
    if dup {
        s.duplicate_selection();
    }
}

/// Centres the view on the chip's contents.
pub fn fit_view(s: &mut Session) {
    let lib = &s.project.library;
    let mut bounds: Option<Rect> = None;
    let elements: Vec<Element> = s
        .editor
        .chip
        .sub_chips
        .iter()
        .map(|c| Element::SubChip(c.id))
        .chain(
            s.editor
                .chip
                .input_pins
                .iter()
                .chain(&s.editor.chip.output_pins)
                .map(|p| Element::DevPin(p.id)),
        )
        .collect();
    for e in elements {
        if let Some(b) = s.editor.bounds(e, lib) {
            bounds = Some(bounds.map_or(b, |x| x.union(b)));
        }
    }
    let cam = &mut s.canvas.cam;
    match bounds {
        Some(b) => {
            cam.centre = vec2(b.center().x, b.center().y);
            let zx = cam.screen.width() / (b.width() + 2.0);
            let zy = cam.screen.height() / (b.height() + 2.0);
            cam.zoom = zx.min(zy).clamp(20.0, 150.0);
        }
        None => {
            cam.centre = Vec2::ZERO;
            cam.zoom = 90.0;
        }
    }
}

// ------------------------------------------------------------------------
// Drawing
// ------------------------------------------------------------------------

fn draw_grid(p: &Painter, cam: &Camera, enabled: bool) {
    if !enabled {
        return;
    }
    let mut step = GRID;
    while cam.len(step) < 7.0 {
        step *= 2.0;
    }
    let min = cam.to_world(cam.screen.left_bottom());
    let max = cam.to_world(cam.screen.right_top());
    let stroke = Stroke::new(1.0, theme::GRID);
    let mut x = (min.x / step).floor() * step;
    while x <= max.x {
        let sx = cam.to_screen(vec2(x, 0.0)).x;
        p.vline(sx, cam.screen.y_range(), stroke);
        x += step;
    }
    let mut y = (min.y / step).floor() * step;
    while y <= max.y {
        let sy = cam.to_screen(vec2(0.0, y)).y;
        p.hline(cam.screen.x_range(), sy, stroke);
        y += step;
    }
}

fn text(p: &Painter, cam: &Camera, pos: Vec2, anchor: Align2, s: &str, size: f32, colour: Color32) {
    let px = cam.len(size);
    if px >= 4.0 {
        p.text(cam.to_screen(pos), anchor, s, FontId::monospace(px), colour);
    }
}

fn draw_label(p: &Painter, cam: &Camera, pos: Vec2, s: &str, anchor: Align2) {
    let px = cam.len(0.2).clamp(9.0, 22.0);
    let galley = p.layout_no_wrap(s.to_string(), FontId::monospace(px), Color32::WHITE);
    let r = anchor
        .anchor_size(cam.to_screen(pos), galley.size())
        .expand2(vec2(4.0, 2.0));
    p.rect_filled(r, CornerRadius::same(2), Color32::from_black_alpha(200));
    p.galley(r.min + vec2(4.0, 2.0), galley, Color32::WHITE);
}

fn source_state(sim: &Simulator, a: PinAddress) -> Logic {
    sim.pin_state(a).unwrap_or(Logic::z(1))
}

fn draw_wires(
    p: &Painter,
    s: &Session,
    sim: &Simulator,
    pins: &[PinGeom],
    paths: &[Vec<Vec2>],
    hovered: Option<usize>,
) {
    let cam = &s.canvas.cam;
    for (i, (w, path)) in s.editor.chip.wires.iter().zip(paths).enumerate() {
        let src = pins.iter().find(|p| p.address == w.source_pin_address);
        let (colour, width) = src.map_or((PinColour::Red, 1), |p| (p.colour, p.width));
        let mut thick = wire_thickness(width);
        if hovered == Some(i) {
            thick += 0.012;
        }
        let state = source_state(sim, w.source_pin_address);
        let pts: Vec<Pos2> = path.iter().map(|q| cam.to_screen(*q)).collect();
        let stroke = Stroke::new(cam.len(thick).max(1.2), theme::state(colour, state));
        p.add(Shape::line(pts, stroke));
        if w.connection_type == WireConnectionType::ToWireSource
            && let Some(first) = path.first()
        {
            p.circle_filled(cam.to_screen(*first), cam.len(thick * 1.6), theme::state(colour, state));
        }
    }
}

/// Draws a pin; `dir` is the way it faces (multi-bit pins run along the edge).
fn draw_pin(p: &Painter, cam: &Camera, pos: Vec2, width: u32, dir: Vec2, highlight: bool) {
    let col = if highlight { theme::PIN_HIGHLIGHT } else { theme::PIN };
    if width <= 1 {
        p.circle_filled(cam.to_screen(pos), cam.len(PIN_RADIUS), col);
    } else {
        let h = pin_height(width);
        let size = if dir.x.abs() > 0.5 {
            vec2(PIN_RADIUS * 2.0, h)
        } else {
            vec2(h, PIN_RADIUS * 2.0)
        };
        let r = Rect::from_center_size(pos2(pos.x, pos.y), size);
        p.rect_filled(
            cam.rect(r),
            CornerRadius::same(cam.len(PIN_RADIUS).min(120.0) as u8),
            col,
        );
    }
}

/// Draws the subchips. Returns the terminals drawn, for clicking.
fn draw_subchips(p: &Painter, s: &Session, sim: &Simulator, lib: &ChipLibrary, hit: &Option<Hit>) -> Faces {
    let cam = &s.canvas.cam;
    let mut faces = Faces::default();
    for sub in &s.editor.chip.sub_chips {
        let Some(desc) = lib.get(&sub.name) else { continue };
        let centre = v(sub.position);
        let rect = body_rect(desc, centre, sub.rotation);
        let srect = cam.rect(rect);
        let selected = s.editor.selection.contains(&Element::SubChip(sub.id));
        if selected {
            p.rect_filled(
                cam.rect(rect.expand(0.08)),
                CornerRadius::same(3),
                Color32::from_white_alpha(40),
            );
        }
        let fill = theme::from_desc(desc.colour);
        let outline = theme::darken(fill, 0.7);
        let thin = matches!(desc.chip_type, ChipType::Split | ChipType::Join);
        if thin {
            p.rect_filled(srect, CornerRadius::same(2), Color32::from_gray(25));
        } else {
            p.rect_filled(srect, CornerRadius::ZERO, outline);
            let inner = srect.shrink(cam.len(0.05 / 2.0).max(1.0));
            p.rect_filled(inner, CornerRadius::ZERO, fill);
        }
        let mut shown = desc_label(desc, lib);
        match desc.chip_type {
            ChipType::Terminal => {
                draw_terminal(p, cam, sim, sub.id, rect, s.canvas.typing == Some(sub.id), &mut faces);
                shown.clear();
            }
            ChipType::Const => {
                let w = desc.output_pins.first().map_or(1, |p| p.width);
                let v = super::text::parse_number(&sub.options).unwrap_or(0) & drl_core::mask(w);
                shown = if w <= 4 { v.to_string() } else { format!("{v:X}h") };
            }
            _ => {}
        }
        if !sub.options.is_empty() && desc.chip_type == ChipType::Builtin {
            // The options (a clock's period, a ROM's data...) under the box.
            let o: String = sub.options.chars().take(28).collect();
            text(
                p,
                cam,
                vec2(centre.x, rect.min.y - 0.05),
                Align2::CENTER_TOP,
                &o,
                0.13,
                Color32::from_gray(200),
            );
        }
        let name_loc = desc.name_location;
        if name_loc != NameDisplayLocation::Hidden && !shown.is_empty() {
            let mut name = shown;
            let est = name.chars().count() as f32 * 0.155;
            if est > rect.width() * 0.92
                && let Some(i) = name.find(' ')
            {
                name.replace_range(i..i + 1, "\n");
            }
            let pos = if name_loc == NameDisplayLocation::Top {
                vec2(centre.x, rect.max.y - 0.2)
            } else {
                centre
            };
            // Shrink the font so the longest line fits the body.
            let longest = name.lines().map(|l| l.chars().count()).max().unwrap_or(1).max(1) as f32;
            let size = (rect.width() * 0.88 / (longest * 0.6)).min(0.25);
            text(p, cam, pos, Align2::CENTER_CENTER, &name, size, theme::text_on(fill));
        }
        if !sub.label.is_empty() {
            text(
                p,
                cam,
                vec2(centre.x, rect.max.y + 0.05),
                Align2::CENTER_BOTTOM,
                &sub.label,
                0.18,
                Color32::from_gray(220),
            );
        }
        for (pin, pos, _is_input, dir) in editor::subchip_pin_positions(desc, centre, sub.rotation) {
            let highlight = matches!(hit, Some(Hit::Pin(h)) if h.address == PinAddress::new(sub.id, pin.id));
            draw_pin(p, cam, pos, pin.width, dir, highlight);
            if s.project.description.prefs_chip_pin_names_display_mode == 0 && !thin {
                text(
                    p,
                    cam,
                    pos + dir * 0.15,
                    label_anchor(dir),
                    &pin.name,
                    0.16,
                    Color32::from_gray(230),
                );
            }
        }
    }
    faces
}

/// What a box shows as its name.
fn desc_label(desc: &ChipDescription, lib: &ChipLibrary) -> String {
    use super::boxes::Key;
    match lib.key(&desc.name) {
        Some(Key::Builtin { spec, width, .. }) if !spec.fixed && spec.has_data_width() && width != 1 => {
            format!("{} {width}", spec.name)
        }
        Some(Key::Builtin { spec, .. }) => spec.name.to_string(),
        Some(Key::Bits { lo, n: 1, .. }) => format!("[{lo}]"),
        Some(Key::Bits { lo, n, .. }) => format!("[{}:{lo}]", lo + n - 1),
        Some(Key::Split(..) | Key::Join(_)) => String::new(),
        _ => desc.name.clone(),
    }
}

/// Columns and rows of a terminal's screen on the canvas.
const TERM_COLS: usize = 32;
const TERM_ROWS: usize = 12;

/// Draws what a terminal printed, on its box.
fn draw_terminal(p: &Painter, cam: &Camera, sim: &Simulator, id: i32, body: Rect, focused: bool, faces: &mut Faces) {
    let screen = body.shrink(0.12);
    p.rect_filled(cam.rect(screen), CornerRadius::same(2), Color32::from_rgb(8, 14, 10));
    if focused {
        p.rect_stroke(
            cam.rect(screen.expand(0.02)),
            CornerRadius::same(2),
            Stroke::new(2.0, theme::SEG_ON),
            egui::StrokeKind::Outside,
        );
    }
    let mut lines: Vec<String> = vec![String::new()];
    for b in sim.printed(id) {
        match b {
            b'\n' => lines.push(String::new()),
            8 => {
                if let Some(l) = lines.last_mut() {
                    l.pop();
                }
            }
            32..=126 => {
                if lines.last().is_some_and(|l| l.len() >= TERM_COLS) {
                    lines.push(String::new());
                }
                if let Some(l) = lines.last_mut() {
                    l.push(char::from(b));
                }
            }
            _ => {}
        }
    }
    let start = lines.len().saturating_sub(TERM_ROWS);
    let ch = screen.height() / TERM_ROWS as f32;
    let green = Color32::from_rgb(110, 255, 140);
    let top_left = vec2(screen.min.x + 0.04, screen.max.y);
    for (row, line) in lines[start..].iter().enumerate() {
        if !line.is_empty() {
            let at = top_left + vec2(0.0, -(row as f32 + 0.5) * ch);
            text(p, cam, at, Align2::LEFT_CENTER, line, ch * 0.85, green);
        }
    }
    faces.terminals.push((screen, id));
}

fn dev_value_text(state: Logic, width: u32, mode: PinValueDisplayMode) -> Option<String> {
    let w = width;
    let Some(v) = state.value(w) else {
        return match mode {
            PinValueDisplayMode::Off => None,
            PinValueDisplayMode::Binary => Some(state.to_bits(w)),
            _ if state.z_mask() & drl_core::mask(w) == drl_core::mask(w) => Some("z".into()),
            _ => Some("x".into()),
        };
    };
    match mode {
        PinValueDisplayMode::Off => None,
        PinValueDisplayMode::Unsigned => Some(v.to_string()),
        PinValueDisplayMode::Signed => {
            let sv = if w < 64 && (v >> (w - 1)) & 1 == 1 {
                v as i64 - (1i64 << w)
            } else {
                v as i64
            };
            Some(sv.to_string())
        }
        PinValueDisplayMode::Hex => Some(format!("{v:0d$X}", d = w.div_ceil(4) as usize)),
        PinValueDisplayMode::Binary => Some(state.to_bits(w)),
    }
}

fn draw_dev_pins(p: &Painter, s: &Session, sim: &Simulator, hit: &Option<Hit>) {
    let cam = &s.canvas.cam;
    let names = s.project.description.prefs_main_pin_names_display_mode;
    for (pin, is_input) in s
        .editor
        .chip
        .input_pins
        .iter()
        .map(|p| (p, true))
        .chain(s.editor.chip.output_pins.iter().map(|p| (p, false)))
    {
        let g = dev_pin_geom(v(pin.position), is_input, pin.width);
        let state = sim
            .pin_state(PinAddress::dev_pin(pin.id))
            .unwrap_or(Logic::z(pin.width));
        let selected = s.editor.selection.contains(&Element::DevPin(pin.id));
        let hovered_handle = matches!(hit, Some(Hit::DevPin(id)) if *id == pin.id);
        if selected && let Some(b) = s.editor.bounds(Element::DevPin(pin.id), &s.project.library) {
            p.rect_filled(
                cam.rect(b.expand(0.06)),
                CornerRadius::same(3),
                Color32::from_white_alpha(40),
            );
        }
        // Stub from the display to the connection point.
        p.line_segment(
            [cam.to_screen(g.centre), cam.to_screen(g.pin)],
            Stroke::new(
                cam.len(wire_thickness(pin.width)).max(1.2),
                theme::state(pin.colour, state),
            ),
        );
        p.rect_filled(
            cam.rect(g.handle),
            CornerRadius::same(cam.len(0.03) as u8),
            if hovered_handle || selected {
                theme::HANDLE_HIGHLIGHT
            } else {
                theme::HANDLE
            },
        );
        let w = pin.width;
        if w == 1 {
            let hovered = matches!(hit, Some(Hit::DevToggle(id, _)) if *id == pin.id);
            let mut c = theme::state(pin.colour, state);
            if hovered && level(state, 0) == Some(false) {
                c = theme::hover(pin.colour);
            }
            p.circle_filled(
                cam.to_screen(g.centre),
                cam.len(editor::DEV_STATE_RADIUS),
                Color32::BLACK,
            );
            p.circle_filled(cam.to_screen(g.centre), cam.len(editor::DEV_STATE_RADIUS - 0.0175), c);
        } else {
            // Squares, most significant bit top left, DEV_COLS to a row.
            p.rect_filled(cam.rect(g.display.expand(0.0175)), CornerRadius::ZERO, Color32::BLACK);
            for k in 0..w {
                let (row, col) = (k / editor::DEV_COLS, k % editor::DEV_COLS);
                let idx = w - 1 - k;
                let min = vec2(
                    g.display.min.x + col as f32 * editor::DEV_SQUARE,
                    g.display.max.y - (row + 1) as f32 * editor::DEV_SQUARE,
                );
                let r = Rect::from_min_size(pos2(min.x, min.y), Vec2::splat(editor::DEV_SQUARE)).shrink(0.012);
                let c = bit_colour(pin.colour, state, idx);
                p.rect_filled(cam.rect(r), CornerRadius::ZERO, c);
            }
        }
        let highlight = matches!(hit, Some(Hit::Pin(h)) if h.address == PinAddress::dev_pin(pin.id));
        let facing = vec2(if is_input { 1.0 } else { -1.0 }, 0.0);
        draw_pin(p, cam, g.pin, pin.width, facing, highlight);
        if let Some(t) = dev_value_text(state, pin.width, pin.value_display_mode) {
            text(
                p,
                cam,
                vec2(g.centre.x, g.display.min.y - 0.06),
                Align2::CENTER_TOP,
                &t,
                0.17,
                Color32::from_gray(225),
            );
        }
        let show_name = names == 0
            || (names == 1 && (hovered_handle || matches!(hit, Some(Hit::DevToggle(id, _)) if *id == pin.id)));
        if show_name {
            let (pos, anchor) = if is_input {
                (vec2(g.handle.min.x - 0.08, g.centre.y), Align2::RIGHT_CENTER)
            } else {
                (vec2(g.handle.max.x + 0.08, g.centre.y), Align2::LEFT_CENTER)
            };
            draw_label(p, cam, pos, &pin.name, anchor);
        }
    }
}

fn draw_mode_overlay(
    p: &Painter,
    s: &Session,
    lib: &ChipLibrary,
    pins: &[PinGeom],
    m: Vec2,
    snapping: bool,
    straight: bool,
) {
    let cam = &s.canvas.cam;
    match &s.canvas.mode {
        Mode::Placing(pl) => {
            let pos = if snapping { snap(m) } else { m };
            if let Some(desc) = lib.get(&pl.name) {
                if let Some((is_input, width)) = desc.chip_type.dev_pin(desc) {
                    let g = dev_pin_geom(pos, is_input, width);
                    p.rect_filled(
                        cam.rect(g.display),
                        CornerRadius::same(4),
                        Color32::from_white_alpha(60),
                    );
                    p.rect_filled(cam.rect(g.handle), CornerRadius::same(2), theme::HANDLE_HIGHLIGHT);
                } else {
                    let r = body_rect(desc, pos, pl.rotation);
                    let mut fill = theme::from_desc(desc.colour);
                    fill = Color32::from_rgba_unmultiplied(fill.r(), fill.g(), fill.b(), 170);
                    p.rect_filled(cam.rect(r), CornerRadius::ZERO, fill);
                    text(
                        p,
                        cam,
                        pos,
                        Align2::CENTER_CENTER,
                        &desc_label(desc, lib),
                        0.25,
                        Color32::WHITE,
                    );
                    for (pin, pp, _, dir) in editor::subchip_pin_positions(desc, pos, pl.rotation) {
                        draw_pin(p, cam, pp, pin.width, dir, false);
                    }
                }
            }
        }
        Mode::Wiring(w) => {
            let mut pts: Vec<Pos2> = w.points.iter().map(|q| cam.to_screen(*q)).collect();
            let last = w.points.last().copied().unwrap_or(m);
            let target = pins.iter().find(|p| pin_hit(p, m)).map(|p| p.pos);
            let end = target.unwrap_or_else(|| {
                let q = if snapping { snap(m) } else { m };
                if straight { straighten(last, q) } else { q }
            });
            pts.push(cam.to_screen(end));
            let c = theme::bit(w.start.colour, Some(false));
            p.add(Shape::line(
                pts,
                Stroke::new(
                    cam.len(wire_thickness(w.start.width)).max(1.5),
                    theme::darken(Color32::WHITE, 0.75),
                ),
            ));
            let _ = c;
        }
        Mode::BoxSelect { start } => {
            let r = cam.rect(Rect::from_two_pos(pos2(start.x, start.y), pos2(m.x, m.y)));
            p.rect_filled(r, CornerRadius::ZERO, Color32::from_white_alpha(25));
            p.rect_stroke(
                r,
                CornerRadius::ZERO,
                Stroke::new(1.0, Color32::from_white_alpha(70)),
                StrokeKind::Inside,
            );
        }
        _ => {}
    }
}
