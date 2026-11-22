//! Self-check modes for development.
//!
//! - `DRL_DEMO=editor` opens a throwaway project with a small sample
//!   circuit (a half adder and a counter that a clock drives).
//! - `DRL_OPEN=<project folder>` opens a project; `DRL_CHIP=<name>` one of
//!   its chips; `DRL_SEARCH=<text>` fills the bottom bar's search.
//!
//! With `DRL_SCREENSHOT=<file.bmp>` the window is saved and closed after a
//! few frames, so the editor can be checked without a person.

use std::path::Path;

use drl_core::Logic;
use egui::vec2;

use super::editor::{Element, PinGeom};
use super::session::Session;
use super::store::Project;

fn pin(s: &Session, owner: i32, source: bool, index: usize) -> Option<PinGeom> {
    let id_owner = |p: &PinGeom| matches!(p.owner, Element::SubChip(i) | Element::DevPin(i) if i == owner);
    s.editor
        .pins(&s.project.library)
        .into_iter()
        .filter(|p| id_owner(p) && p.is_source == source)
        .nth(index)
}

fn wire(s: &mut Session, from: (i32, usize), to: (i32, usize)) {
    if let (Some(a), Some(b)) = (pin(s, from.0, true, from.1), pin(s, to.0, false, to.1)) {
        let mid = (a.pos.x + b.pos.x) / 2.0;
        let pts = vec![a.pos, vec2(mid, a.pos.y), vec2(mid, b.pos.y), b.pos];
        s.connect(a.address, b.address, pts, false);
    }
}

/// Opens `DRL_OPEN` (a project folder) and, if set, the chip `DRL_CHIP`.
pub fn open_from_env() -> Option<Session> {
    let dir = std::env::var_os("DRL_OPEN")?;
    let (project, problems) = Project::load(Path::new(&dir)).ok()?;
    let mut s = Session::new(project);
    s.circuit_errors = problems;
    if let Some(name) = std::env::var_os("DRL_CHIP").and_then(|n| n.into_string().ok()) {
        s.open_named(&name);
    }
    if let Ok(q) = std::env::var("DRL_SEARCH") {
        s.menus.set_search(&q);
    }
    s.canvas.fit_pending = true;
    Some(s)
}

/// A throwaway project with a sample circuit.
pub fn session() -> Option<Session> {
    let dir = std::env::temp_dir().join(format!("drl-editor-demo-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).ok()?;
    let project = Project::create(&dir, "Demo").ok()?;
    let mut s = Session::new(project);
    // A half adder.
    let a = s.place("IN", vec2(-4.0, 1.0))?;
    let b = s.place("IN", vec2(-4.0, 0.0))?;
    let x = s.place("XOR", vec2(-1.5, 1.2))?;
    let n = s.place("AND", vec2(-1.5, -0.2))?;
    let sum = s.place("OUT", vec2(1.5, 1.2))?;
    let carry = s.place("OUT", vec2(1.5, -0.2))?;
    wire(&mut s, (a, 0), (x, 0));
    wire(&mut s, (b, 0), (x, 1));
    wire(&mut s, (a, 0), (n, 0));
    wire(&mut s, (b, 0), (n, 1));
    wire(&mut s, (x, 0), (sum, 0));
    wire(&mut s, (n, 0), (carry, 0));
    // A clock divided by two: a D flip-flop that takes its own inverse.
    let clk = s.place("CLOCK", vec2(-4.0, -2.2))?;
    let ff = s.place("DFF", vec2(-1.0, -2.0))?;
    let inv = s.place("NOT", vec2(-1.0, -3.4))?;
    let half = s.place("OUT", vec2(2.0, -2.0))?;
    if let Some(c) = s.editor.chip.sub_chips.iter_mut().find(|c| c.id == clk) {
        c.options = "period=4us".into();
    }
    wire(&mut s, (clk, 0), (ff, 1));
    // Q down to the inverter, and the inverter back round to D.
    if let (Some(q), Some(a), Some(y), Some(d)) = (
        pin(&s, ff, true, 0),
        pin(&s, inv, false, 0),
        pin(&s, inv, true, 0),
        pin(&s, ff, false, 0),
    ) {
        let x = q.pos.x + 0.4;
        s.connect(
            q.address,
            a.address,
            vec![
                q.pos,
                vec2(x, q.pos.y),
                vec2(x, a.pos.y - 0.5),
                vec2(a.pos.x - 0.4, a.pos.y - 0.5),
                vec2(a.pos.x - 0.4, a.pos.y),
                a.pos,
            ],
            false,
        );
        let (x0, x1) = (y.pos.x + 0.3, d.pos.x - 0.6);
        s.connect(
            y.address,
            d.address,
            vec![
                y.pos,
                vec2(x0, y.pos.y),
                vec2(x0, y.pos.y + 0.6),
                vec2(x1, y.pos.y + 0.6),
                vec2(x1, d.pos.y),
                d.pos,
            ],
            false,
        );
    }
    wire(&mut s, (ff, 0), (half, 0));
    // A nibble, its bits taken apart and two of them swapped.
    let n = s.place("IN:4", vec2(-4.0, -5.0))?;
    let sp = s.place("SPLIT:4/1,1,1,1", vec2(-1.5, -5.0))?;
    let jn = s.place("JOIN:1,1,1,1", vec2(0.5, -5.0))?;
    let out = s.place("OUT:4", vec2(2.5, -5.0))?;
    wire(&mut s, (n, 0), (sp, 0));
    for (a, b) in [(0, 1), (1, 0), (2, 2), (3, 3)] {
        wire(&mut s, (sp, a), (jn, b));
    }
    wire(&mut s, (jn, 0), (out, 0));
    s.set_input(n, Logic::known(0b1001, 4));
    if let Some(p) = s.editor.chip.input_pins.iter_mut().find(|p| p.id == a) {
        p.name = "A".into();
    }
    if let Some(p) = s.editor.chip.input_pins.iter_mut().find(|p| p.id == b) {
        p.name = "B".into();
    }
    s.rebuild_sim();
    s.set_input(a, Logic::bit(true));
    s.editor.dirty = false;
    s.canvas.fit_pending = true;
    Some(s)
}
