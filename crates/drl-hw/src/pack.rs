//! From one-bit primitives to a board: gates packed into ICs, resistors,
//! oscillators, a decoupling capacitor per IC and a connector for the
//! design's own pins.

use std::collections::{BTreeMap, HashMap};

use drl_core::builtins::GateKind;

use crate::catalog::{Catalog, Outputs, Part, Slot};
use crate::flat::{Bit, Flat, GND, Prim, VCC};

/// A logic family.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Family {
    /// Low-power Schottky TTL.
    Ls,
    /// High-speed CMOS.
    Hc,
    /// High-speed CMOS with TTL input levels.
    Hct,
}

impl Family {
    /// The letters in a part number.
    pub fn code(self) -> &'static str {
        match self {
            Family::Ls => "LS",
            Family::Hc => "HC",
            Family::Hct => "HCT",
        }
    }

    /// Parses `LS`, `HC` or `HCT`.
    pub fn parse(s: &str) -> Option<Family> {
        match s.to_ascii_uppercase().as_str() {
            "LS" => Some(Family::Ls),
            "HC" => Some(Family::Hc),
            "HCT" => Some(Family::Hct),
            _ => None,
        }
    }
}

/// What a component is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CompKind {
    /// An IC of the catalog, in a family.
    Ic {
        /// The catalog part number (`74xx00`).
        part: String,
        /// Its family.
        family: Family,
    },
    /// A resistor.
    Resistor,
    /// A capacitor.
    Capacitor,
    /// A clock oscillator.
    Oscillator,
    /// A pin header.
    Connector,
}

/// A component of the board.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Comp {
    /// Reference designator (`U1`, `R2`).
    pub reference: String,
    /// Value (`74LS00`, `4.7k`, `100nF`).
    pub value: String,
    /// KiCad footprint.
    pub footprint: String,
    /// One line about it.
    pub description: String,
    /// What it is.
    pub kind: CompKind,
    /// Pins: number, name, the wire on it (`None`: not connected).
    pub pins: Vec<(u32, String, Option<Bit>)>,
    /// Where the IC is in the design, for ICs placed as such.
    pub path: Option<String>,
}

/// A board: components and the wires between them.
#[derive(Clone, Debug)]
pub struct Board {
    /// Components, ICs first.
    pub comps: Vec<Comp>,
    /// The design at bit level (for wire names).
    pub flat: Flat,
    /// Built-ins with no physical part, with how many.
    pub unsupported: BTreeMap<String, usize>,
    /// Gates packed into ICs, by slot kind.
    pub packed: BTreeMap<String, usize>,
}

/// Choices for building a board.
#[derive(Clone, Debug)]
pub struct Options {
    /// The family of every IC, unless named in `per_part`.
    pub family: Family,
    /// Families of particular parts (`74xx245` → HCT).
    pub per_part: BTreeMap<String, Family>,
    /// Add a 100 nF capacitor per IC.
    pub decoupling: bool,
    /// Add a header with the design's pins, supply and ground.
    pub connector: bool,
    /// Value of pull-up and pull-down resistors.
    pub pull: String,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            family: Family::Ls,
            per_part: BTreeMap::new(),
            decoupling: true,
            connector: true,
            pull: "4.7k".into(),
        }
    }
}

/// KiCad footprint of a package.
pub fn footprint(package: &str) -> String {
    match package.strip_prefix("DIP") {
        Some(n) => {
            let wide = n.parse::<u32>().is_ok_and(|n| n >= 24);
            format!("Package_DIP:DIP-{n}_W{}mm", if wide { "15.24" } else { "7.62" })
        }
        None => package.to_string(),
    }
}

/// A gate to place in a slot.
#[derive(Clone, Debug)]
struct Request {
    ins: Vec<Bit>,
    outs: Vec<Option<Bit>>,
    shared: Vec<Bit>,
}

/// Breaks wide or missing gates into ones the catalog has.
fn gate_requests(f: &mut Flat, kind: GateKind, ins: Vec<Bit>, out: Bit, out_reqs: &mut Vec<(String, Request)>) {
    use GateKind::*;
    let mut push = |k: &str, ins: Vec<Bit>, out: Bit| {
        out_reqs.push((
            k.to_string(),
            Request {
                ins,
                outs: vec![Some(out)],
                shared: Vec::new(),
            },
        ));
    };
    let n = ins.len();
    // Reduces `ins` to at most `max` wires with 2-input gates of `kind2`.
    let reduce = |f: &mut Flat, ins: Vec<Bit>, max: usize, kind2: &str, push: &mut dyn FnMut(&str, Vec<Bit>, Bit)| {
        let mut v = ins;
        while v.len() > max {
            let (a, b) = (v.remove(0), v.remove(0));
            let w = f.new_wire();
            push(kind2, vec![a, b], w);
            v.push(w);
        }
        v
    };
    match (kind, n) {
        (Buf, _) | (And | Or | Xor, 1) => push("BUF", vec![ins[0]], out),
        (Not, _) | (Nand | Nor, 1) => push("NOT", vec![ins[0]], out),
        (Xnor, 1) => push("NOT", vec![ins[0]], out),
        (And, _) => {
            let v = reduce(f, ins, 4, "AND2", &mut push);
            let k = match v.len() {
                2 => "AND2",
                3 => "AND3",
                _ => "AND4",
            };
            push(k, v, out);
        }
        (Nand, _) => {
            // NAND8 takes up to 8 (unused inputs high); beyond, AND first.
            let v = if n > 8 {
                reduce(f, ins, 8, "AND2", &mut push)
            } else {
                ins
            };
            match v.len() {
                2 => push("NAND2", v, out),
                3 => push("NAND3", v, out),
                4 => push("NAND4", v, out),
                _ => {
                    let mut v = v;
                    v.resize(8, VCC);
                    push("NAND8", v, out);
                }
            }
        }
        (Or, _) => {
            let v = reduce(f, ins, 2, "OR2", &mut push);
            push("OR2", v, out);
        }
        (Nor, _) => {
            let v = reduce(f, ins, 3, "OR2", &mut push);
            push(if v.len() == 2 { "NOR2" } else { "NOR3" }, v, out);
        }
        (Xor, _) => {
            let v = reduce(f, ins, 2, "XOR2", &mut push);
            push("XOR2", v, out);
        }
        (Xnor, _) => {
            let v = reduce(f, ins, 2, "XOR2", &mut push);
            let w = f.new_wire();
            push("XOR2", v, w);
            push("NOT", vec![w], out);
        }
    }
}

/// Builds the board of a flattened design.
///
/// # Errors
/// A slot kind the catalog has no part for.
pub fn pack(mut flat: Flat, catalog: &Catalog, opts: &Options) -> Result<Board, String> {
    let family_of = |part: &str| opts.per_part.get(part).copied().unwrap_or(opts.family);
    let mut comps: Vec<Comp> = Vec::new();
    let mut packed: BTreeMap<String, usize> = BTreeMap::new();
    let mut reqs: Vec<(String, Request)> = Vec::new();
    let mut others: Vec<Prim> = Vec::new();
    let prims = std::mem::take(&mut flat.prims);
    for p in prims {
        match p {
            Prim::Ic { part, path, pins } => {
                let pt = catalog.by_number(&part).ok_or_else(|| format!("no part {part}"))?;
                let mut cp = Vec::new();
                for (n, names) in &pt.pins {
                    let bits: Vec<Bit> = names
                        .iter()
                        .filter_map(|nm| match nm.as_str() {
                            "GND" => Some(GND),
                            "VCC" => Some(VCC),
                            _ => pins.get(nm).copied(),
                        })
                        .collect();
                    // A pin that is both an input and an output joins them.
                    for w in bits.windows(2) {
                        flat.join(w[0], w[1]);
                    }
                    cp.push((*n, names.join("+"), bits.first().copied()));
                }
                let fam = family_of(&pt.number);
                comps.push(Comp {
                    reference: String::new(),
                    value: pt.number_in(fam.code()),
                    footprint: footprint(&pt.package),
                    description: pt.description.clone(),
                    kind: CompKind::Ic {
                        part: pt.number.clone(),
                        family: fam,
                    },
                    pins: cp,
                    path: Some(path),
                });
            }
            Prim::Gate { kind, ins, out } => gate_requests(&mut flat, kind, ins, out, &mut reqs),
            Prim::Dff {
                d,
                clk,
                pre_n,
                clr_n,
                q,
                qn,
            } => {
                if pre_n == VCC && clr_n == VCC && qn.is_none() {
                    reqs.push((
                        "DFF".into(),
                        Request {
                            ins: vec![d],
                            outs: vec![Some(q)],
                            shared: vec![clk],
                        },
                    ));
                } else {
                    reqs.push((
                        "DFFSR".into(),
                        Request {
                            ins: vec![d, clk, pre_n, clr_n],
                            outs: vec![Some(q), qn],
                            shared: Vec::new(),
                        },
                    ));
                }
            }
            Prim::Mux { sel, a, b, y } => reqs.push((
                "MUX".into(),
                Request {
                    ins: vec![a, b],
                    outs: vec![Some(y)],
                    shared: vec![sel],
                },
            )),
            Prim::Latch { d, en, q } => reqs.push((
                "LATCH".into(),
                Request {
                    ins: vec![d],
                    outs: vec![Some(q)],
                    shared: vec![en],
                },
            )),
            Prim::Tri { a, en, y } => reqs.push((
                "TRI".into(),
                Request {
                    ins: vec![a, en],
                    outs: vec![Some(y)],
                    shared: Vec::new(),
                },
            )),
            Prim::Oc { a, y } => reqs.push((
                "OC".into(),
                Request {
                    ins: vec![a],
                    outs: vec![Some(y)],
                    shared: Vec::new(),
                },
            )),
            other => others.push(other),
        }
    }
    // Flip-flops sharing a clock: eight to a 74x273; a remainder of one or
    // two goes to the 74x74 pool.
    let mut by_clock: BTreeMap<Bit, Vec<Request>> = BTreeMap::new();
    let mut rest = Vec::new();
    for (k, r) in reqs {
        if k == "DFF" {
            by_clock.entry(flat.find(r.shared[0])).or_default().push(r);
        } else {
            rest.push((k, r));
        }
    }
    for (clk, group) in by_clock {
        let n = group.len();
        let full = if n % 8 <= 2 { n - n % 8 } else { n };
        for (i, r) in group.into_iter().enumerate() {
            if i < full {
                rest.push(("DFF".into(), r));
            } else {
                rest.push((
                    "DFFSR".into(),
                    Request {
                        ins: vec![r.ins[0], clk, VCC, VCC],
                        outs: vec![r.outs[0], None],
                        shared: Vec::new(),
                    },
                ));
            }
        }
    }
    // Group by slot kind and shared wires, then fill packages.
    let mut groups: BTreeMap<(String, Vec<Bit>), Vec<Request>> = BTreeMap::new();
    for (k, r) in rest {
        let key: Vec<Bit> = r.shared.iter().map(|&b| flat.find(b)).collect();
        groups.entry((k, key)).or_default().push(r);
    }
    for ((kind, shared), list) in groups {
        let (part, slot) = catalog
            .with_slot(&kind)
            .ok_or_else(|| format!("the catalog has no part for {kind} gates"))?;
        *packed.entry(kind.clone()).or_default() += list.len();
        for chunk in list.chunks(slot.units.len().max(1)) {
            comps.push(package(part, slot, chunk, &shared, family_of(&part.number)));
        }
    }
    // Resistors and oscillators.
    for p in others {
        match p {
            Prim::Pull { up, y } => comps.push(Comp {
                reference: String::new(),
                value: opts.pull.clone(),
                footprint: "Resistor_THT:R_Axial_DIN0207_L6.3mm_D2.5mm_P10.16mm_Horizontal".into(),
                description: if up { "Pull-up" } else { "Pull-down" }.into(),
                kind: CompKind::Resistor,
                pins: vec![
                    (1, "1".into(), Some(y)),
                    (2, "2".into(), Some(if up { VCC } else { GND })),
                ],
                path: None,
            }),
            Prim::Clock { period_ps, y } => {
                let hz = 1e12 / period_ps.max(1) as f64;
                let value = if hz >= 1e6 {
                    format!("{} MHz", (hz / 1e6 * 1000.0).round() / 1000.0)
                } else {
                    format!("{} kHz", (hz / 1e3 * 1000.0).round() / 1000.0)
                };
                comps.push(Comp {
                    reference: String::new(),
                    value,
                    footprint: "Oscillator:Oscillator_DIP-14".into(),
                    description: "Crystal clock oscillator, full can".into(),
                    kind: CompKind::Oscillator,
                    pins: vec![
                        (1, "NC".into(), None),
                        (7, "GND".into(), Some(GND)),
                        (8, "OUT".into(), Some(y)),
                        (14, "VCC".into(), Some(VCC)),
                    ],
                    path: None,
                });
            }
            _ => {}
        }
    }
    // Decoupling: one 100 nF per IC.
    if opts.decoupling {
        let ics = comps.iter().filter(|c| matches!(c.kind, CompKind::Ic { .. })).count();
        for _ in 0..ics {
            comps.push(Comp {
                reference: String::new(),
                value: "100nF".into(),
                footprint: "Capacitor_THT:C_Disc_D3.0mm_W1.6mm_P2.50mm".into(),
                description: "Decoupling capacitor".into(),
                kind: CompKind::Capacitor,
                pins: vec![(1, "1".into(), Some(VCC)), (2, "2".into(), Some(GND))],
                path: None,
            });
        }
    }
    if opts.connector {
        let mut pins = vec![(1, "VCC".into(), Some(VCC)), (2, "GND".into(), Some(GND))];
        for (n, b) in flat.inputs.iter().chain(&flat.outputs) {
            pins.push((pins.len() as u32 + 1, n.clone(), Some(*b)));
        }
        let n = pins.len();
        comps.push(Comp {
            reference: String::new(),
            value: format!("Conn_01x{n:02}"),
            footprint: format!("Connector_PinHeader_2.54mm:PinHeader_1x{n:02}_P2.54mm_Vertical"),
            description: "The design's pins, supply and ground".into(),
            kind: CompKind::Connector,
            pins,
            path: None,
        });
    }
    // Reference designators by kind.
    let mut count: HashMap<&str, u32> = HashMap::new();
    for c in &mut comps {
        let prefix = match c.kind {
            CompKind::Ic { .. } => "U",
            CompKind::Resistor => "R",
            CompKind::Capacitor => "C",
            CompKind::Oscillator => "X",
            CompKind::Connector => "J",
        };
        let n = count.entry(prefix).or_default();
        *n += 1;
        c.reference = format!("{prefix}{n}");
    }
    // Wires as their representatives.
    for c in &mut comps {
        for p in &mut c.pins {
            p.2 = p.2.map(|b| flat.find(b));
        }
    }
    let unsupported = flat.unsupported.clone();
    Ok(Board {
        comps,
        flat,
        unsupported,
        packed,
    })
}

/// One package filled with `chunk`'s gates.
fn package(part: &Part, slot: &Slot, chunk: &[Request], shared: &[Bit], family: Family) -> Comp {
    let mut wires: HashMap<String, Bit> = HashMap::new();
    for ((_, pin), b) in slot.shared.iter().zip(shared) {
        wires.insert(pin.clone(), *b);
    }
    for (pin, v) in &slot.ties {
        wires.insert(pin.clone(), if *v { VCC } else { GND });
    }
    for (k, unit) in slot.units.iter().enumerate() {
        match chunk.get(k) {
            Some(r) => {
                for (pin, b) in unit.ins.iter().zip(&r.ins) {
                    wires.insert(pin.clone(), *b);
                }
                for (pin, b) in unit.outs.iter().zip(&r.outs) {
                    if let Some(b) = b {
                        wires.insert(pin.clone(), *b);
                    }
                }
                for (pin, v) in &unit.ties {
                    wires.insert(pin.clone(), if *v { VCC } else { GND });
                }
            }
            None => {
                // An unused gate: inputs to ground, outputs left open.
                for pin in &unit.ins {
                    wires.insert(pin.clone(), GND);
                }
                for (pin, v) in &unit.ties {
                    wires.insert(pin.clone(), if *v { VCC } else { GND });
                }
            }
        }
    }
    let pins = part
        .pins
        .iter()
        .map(|(n, names)| {
            let b = names.iter().find_map(|nm| match nm.as_str() {
                "GND" => Some(GND),
                "VCC" => Some(VCC),
                _ => wires.get(nm).copied(),
            });
            (*n, names.join("+"), b)
        })
        .collect();
    Comp {
        reference: String::new(),
        value: part.number_in(family.code()),
        footprint: footprint(&part.package),
        description: part.description.clone(),
        kind: CompKind::Ic {
            part: part.number.clone(),
            family,
        },
        pins,
        path: None,
    }
}

/// The output kind of an IC component's part.
pub fn outputs_of(catalog: &Catalog, c: &Comp) -> Outputs {
    match &c.kind {
        CompKind::Ic { part, .. } => catalog.by_number(part).map_or(Outputs::Totem, |p| p.outputs),
        _ => Outputs::Totem,
    }
}
