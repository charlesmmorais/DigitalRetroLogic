//! A KiCad netlist (the `.net` S-expression format, version E) of a board:
//! components with their footprints, and every wire with the pins on it.
//! KiCad's PCB editor reads it with File > Import > Netlist.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use crate::flat::Bit;
use crate::pack::Board;

fn q(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

/// The netlist text. `source` names the design.
pub fn netlist(board: &Board, source: &str) -> String {
    let mut s = String::new();
    let _ = writeln!(s, "(export (version \"E\")");
    let _ = writeln!(
        s,
        "  (design (source {}) (tool \"DigitalRetroLogic drl hw\"))",
        q(source)
    );
    let _ = writeln!(s, "  (components");
    for c in &board.comps {
        let _ = writeln!(
            s,
            "    (comp (ref {}) (value {}) (footprint {}) (description {}))",
            q(&c.reference),
            q(&c.value),
            q(&c.footprint),
            q(&c.description)
        );
    }
    let _ = writeln!(s, "  )");
    // Wires, named; pins grouped by wire.
    let mut nets: BTreeMap<String, Vec<(String, u32, String)>> = BTreeMap::new();
    let mut seen: BTreeMap<Bit, String> = BTreeMap::new();
    for c in &board.comps {
        for (no, name, w) in &c.pins {
            let Some(w) = *w else { continue };
            let net = seen.entry(w).or_insert_with(|| board.flat.name(w)).clone();
            nets.entry(net)
                .or_default()
                .push((c.reference.clone(), *no, name.clone()));
        }
    }
    let _ = writeln!(s, "  (nets");
    for (code, (name, nodes)) in nets.iter().enumerate() {
        let _ = write!(s, "    (net (code \"{}\") (name {})", code + 1, q(name));
        for (r, no, pin) in nodes {
            let _ = write!(
                s,
                "\n      (node (ref {}) (pin \"{no}\") (pinfunction {}))",
                q(r),
                q(pin)
            );
        }
        let _ = writeln!(s, ")");
    }
    let _ = writeln!(s, "  )");
    let _ = writeln!(s, ")");
    s
}
