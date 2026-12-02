//! A design, walked down to single bits: the ICs of the catalog it places
//! (kept whole), and its loose built-ins split into one-bit primitives.

use std::collections::{BTreeMap, HashMap};

use drl_core::builtins::{GateKind, Kind};
use drl_core::{ChipDef, ChipRef, Library, Sig};

use crate::catalog::Catalog;

/// A wire of one bit.
pub type Bit = usize;
/// Ground.
pub const GND: Bit = 0;
/// The supply.
pub const VCC: Bit = 1;

/// A one-bit primitive, or a whole IC.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Prim {
    /// A gate.
    Gate {
        /// Its function.
        kind: GateKind,
        /// Inputs.
        ins: Vec<Bit>,
        /// Output.
        out: Bit,
    },
    /// A D flip-flop with active-low preset and clear.
    Dff {
        /// Data.
        d: Bit,
        /// Clock (rising edge).
        clk: Bit,
        /// Preset, active low.
        pre_n: Bit,
        /// Clear, active low.
        clr_n: Bit,
        /// Output.
        q: Bit,
        /// Inverted output, if used.
        qn: Option<Bit>,
    },
    /// `y = sel ? b : a`.
    Mux {
        /// Select.
        sel: Bit,
        /// Taken when `sel` is 0.
        a: Bit,
        /// Taken when `sel` is 1.
        b: Bit,
        /// Output.
        y: Bit,
    },
    /// A transparent latch.
    Latch {
        /// Data.
        d: Bit,
        /// Enable (high: transparent).
        en: Bit,
        /// Output.
        q: Bit,
    },
    /// A three-state buffer, enable high.
    Tri {
        /// Input.
        a: Bit,
        /// Enable.
        en: Bit,
        /// Output.
        y: Bit,
    },
    /// An open-collector buffer.
    Oc {
        /// Input.
        a: Bit,
        /// Output.
        y: Bit,
    },
    /// A resistor to the supply (or to ground).
    Pull {
        /// Pull-up (else pull-down).
        up: bool,
        /// The wire.
        y: Bit,
    },
    /// A clock oscillator.
    Clock {
        /// Period, picoseconds.
        period_ps: u64,
        /// Output.
        y: Bit,
    },
    /// A whole IC of the catalog.
    Ic {
        /// The catalog part (`74xx00`).
        part: String,
        /// Where it is in the design.
        path: String,
        /// Its logic pins (`A1`, `D[3]`) and their wires.
        pins: HashMap<String, Bit>,
    },
}

/// A design at bit level.
#[derive(Clone, Debug, Default)]
pub struct Flat {
    parent: Vec<Bit>,
    names: Vec<Option<String>>,
    /// The primitives and ICs.
    pub prims: Vec<Prim>,
    /// The top chip's inputs, bit by bit (name, wire).
    pub inputs: Vec<(String, Bit)>,
    /// The top chip's outputs, bit by bit.
    pub outputs: Vec<(String, Bit)>,
    /// Built-ins that have no physical part here, with how many.
    pub unsupported: BTreeMap<String, usize>,
    /// Wires that come from an unconnected input (`_`).
    pub open: Vec<Bit>,
    /// Wires driven by built-ins with no physical part (a RAM's data out).
    pub off_board: Vec<Bit>,
}

impl Flat {
    fn new_bit(&mut self, name: Option<String>) -> Bit {
        self.parent.push(self.parent.len());
        self.names.push(name);
        self.parent.len() - 1
    }

    /// The wire a bit is joined to (its representative).
    pub fn find(&self, mut b: Bit) -> Bit {
        while self.parent[b] != b {
            b = self.parent[b];
        }
        b
    }

    /// Joins two wires (ground and supply stay their own representatives).
    pub fn join(&mut self, a: Bit, b: Bit) {
        let (mut ra, mut rb) = (self.find(a), self.find(b));
        if ra == rb {
            return;
        }
        if rb < 2 {
            std::mem::swap(&mut ra, &mut rb);
        }
        self.parent[rb] = ra;
        if self.names[ra].is_none() {
            self.names[ra] = self.names[rb].take();
        }
    }

    /// A new wire made during packing (between gates of a split gate).
    pub fn new_wire(&mut self) -> Bit {
        self.new_bit(None)
    }

    /// A name for a wire: a port's, else a design net's, else `N<n>`.
    pub fn name(&self, b: Bit) -> String {
        let r = self.find(b);
        match r {
            GND => "GND".into(),
            VCC => "VCC".into(),
            _ => {
                for (n, w) in self.inputs.iter().chain(&self.outputs) {
                    if self.find(*w) == r {
                        return n.clone();
                    }
                }
                self.names[r].clone().unwrap_or_else(|| format!("N{r}"))
            }
        }
    }

    /// Number of wires made so far.
    pub fn wires(&self) -> usize {
        self.parent.len()
    }
}

fn bit_names(name: &str, w: u32) -> Vec<String> {
    if w == 1 {
        vec![name.to_string()]
    } else {
        (0..w).map(|i| format!("{name}[{i}]")).collect()
    }
}

struct Walker<'a> {
    lib: &'a Library,
    catalog: &'a Catalog,
    f: Flat,
}

impl Walker<'_> {
    fn sig(&mut self, s: &Sig, local: &[Vec<Bit>]) -> Vec<Bit> {
        match s {
            Sig::Net(n) => local.get(*n as usize).cloned().unwrap_or_default(),
            Sig::Const(v, w) => (0..*w)
                .map(|i| {
                    let m = 1u64 << i;
                    if v.z_mask() & m != 0 {
                        let b = self.f.new_bit(None);
                        self.f.open.push(b);
                        b
                    } else if v.val() & m != 0 && v.unk() & m == 0 {
                        VCC
                    } else {
                        GND
                    }
                })
                .collect(),
            Sig::Slice { net, lo, width } => {
                let bits = local.get(*net as usize).cloned().unwrap_or_default();
                bits.into_iter().skip(*lo as usize).take(*width as usize).collect()
            }
            Sig::Concat(parts) => {
                // The first part holds the most significant bits.
                let mut out = Vec::new();
                for p in parts.iter().rev() {
                    out.extend(self.sig(p, local));
                }
                out
            }
        }
    }

    fn walk(&mut self, def: &ChipDef, path: &str, ports: &[Vec<Bit>], depth: usize) -> Result<(), String> {
        if depth > 64 {
            return Err(format!("{} is nested too deep (or contains itself)", def.name));
        }
        let mut local: Vec<Vec<Bit>> = Vec::with_capacity(def.nets.len());
        for (i, n) in def.nets.iter().enumerate() {
            if let Some(p) = ports.get(i) {
                local.push(p.clone());
            } else {
                let base = if n.name.is_empty() || n.name.starts_with('_') {
                    None
                } else {
                    Some(format!("{path}{}", n.name))
                };
                let bits = (0..n.width)
                    .map(|b| {
                        let nm = base
                            .as_ref()
                            .map(|s| if n.width == 1 { s.clone() } else { format!("{s}[{b}]") });
                        self.f.new_bit(nm)
                    })
                    .collect();
                local.push(bits);
            }
        }
        for (n, s) in &def.connections {
            let bits = self.sig(s, &local);
            let target = local.get(*n as usize).cloned().unwrap_or_default();
            for (a, b) in target.into_iter().zip(bits) {
                self.f.join(a, b);
            }
        }
        for inst in &def.instances {
            let ins: Vec<Vec<Bit>> = inst.inputs.iter().map(|s| self.sig(s, &local)).collect();
            let outs: Vec<Vec<Bit>> = inst
                .outputs
                .iter()
                .map(|n| local.get(*n as usize).cloned().unwrap_or_default())
                .collect();
            let here = format!("{path}{}", inst.name);
            match &inst.chip {
                ChipRef::Custom(name) => {
                    let sub = self.lib.get(name).ok_or_else(|| format!("unknown chip {name}"))?;
                    if let Some(part) = self.catalog.by_logic(name) {
                        let mut pins = HashMap::new();
                        for (p, bits) in sub.inputs.iter().zip(&ins).chain(sub.outputs.iter().zip(&outs)) {
                            for (n, b) in bit_names(&p.name, p.width).into_iter().zip(bits) {
                                pins.insert(n, *b);
                            }
                        }
                        self.f.prims.push(Prim::Ic {
                            part: part.number.clone(),
                            path: here,
                            pins,
                        });
                    } else {
                        let ports: Vec<Vec<Bit>> = ins.iter().chain(&outs).cloned().collect();
                        let sub = sub.clone();
                        self.walk(&sub, &format!("{here}."), &ports, depth + 1)?;
                    }
                }
                ChipRef::Builtin(b) => self.builtin(b, &ins, &outs),
            }
        }
        Ok(())
    }

    fn builtin(&mut self, b: &drl_core::builtins::Builtin, ins: &[Vec<Bit>], outs: &[Vec<Bit>]) {
        let w = b.width as usize;
        let i = |k: usize, bit: usize| ins.get(k).and_then(|v| v.get(bit)).copied().unwrap_or(GND);
        let o = |k: usize, bit: usize| outs.get(k).and_then(|v| v.get(bit)).copied();
        let prims = &mut self.f.prims;
        match b.spec.kind {
            Kind::Gate(kind) => {
                for bit in 0..w {
                    if let Some(out) = o(0, bit) {
                        let ins = (0..b.n_inputs).map(|k| i(k, bit)).collect();
                        prims.push(Prim::Gate { kind, ins, out });
                    }
                }
            }
            Kind::Mux => {
                for bit in 0..w {
                    if let Some(y) = o(0, bit) {
                        prims.push(Prim::Mux {
                            sel: i(0, 0),
                            a: i(1, bit),
                            b: i(2, bit),
                            y,
                        });
                    }
                }
            }
            Kind::Tristate => {
                for bit in 0..w {
                    if let Some(y) = o(0, bit) {
                        prims.push(Prim::Tri {
                            a: i(0, bit),
                            en: i(1, 0),
                            y,
                        });
                    }
                }
            }
            Kind::OpenCollector => {
                for bit in 0..w {
                    if let Some(y) = o(0, bit) {
                        prims.push(Prim::Oc { a: i(0, bit), y });
                    }
                }
            }
            Kind::PullUp | Kind::PullDown => {
                for bit in 0..w {
                    if let Some(y) = o(0, bit) {
                        prims.push(Prim::Pull {
                            up: b.spec.kind == Kind::PullUp,
                            y,
                        });
                    }
                }
            }
            Kind::Dff | Kind::DffSr => {
                let sr = b.spec.kind == Kind::DffSr;
                for bit in 0..w {
                    if let Some(q) = o(0, bit) {
                        prims.push(Prim::Dff {
                            d: i(0, bit),
                            clk: i(1, 0),
                            pre_n: if sr { i(2, 0) } else { VCC },
                            clr_n: if sr { i(3, 0) } else { VCC },
                            q,
                            qn: if sr { o(1, bit) } else { None },
                        });
                    }
                }
            }
            Kind::Reg => {
                // Q <= RESET ? 0 : LOAD ? D : Q, on a rising CLK.
                let (load, reset, clk) = (i(1, 0), i(2, 0), i(3, 0));
                let not_reset = self.f.new_bit(None);
                self.f.prims.push(Prim::Gate {
                    kind: GateKind::Not,
                    ins: vec![reset],
                    out: not_reset,
                });
                for bit in 0..w {
                    let Some(q) = o(0, bit) else { continue };
                    let (m, d) = (self.f.new_bit(None), self.f.new_bit(None));
                    self.f.prims.push(Prim::Mux {
                        sel: load,
                        a: q,
                        b: i(0, bit),
                        y: m,
                    });
                    self.f.prims.push(Prim::Gate {
                        kind: GateKind::And,
                        ins: vec![m, not_reset],
                        out: d,
                    });
                    self.f.prims.push(Prim::Dff {
                        d,
                        clk,
                        pre_n: VCC,
                        clr_n: VCC,
                        q,
                        qn: None,
                    });
                }
            }
            Kind::Latch => {
                for bit in 0..w {
                    if let Some(q) = o(0, bit) {
                        prims.push(Prim::Latch {
                            d: i(0, bit),
                            en: i(1, 0),
                            q,
                        });
                    }
                }
            }
            Kind::Clock => {
                if let Some(y) = o(0, 0) {
                    prims.push(Prim::Clock {
                        period_ps: b.options.period_ps.unwrap_or(1_000_000),
                        y,
                    });
                }
            }
            Kind::Split => {
                // The input's bits go to the outputs, the first output highest.
                let src = ins.first().cloned().unwrap_or_default();
                let mut k = src.len();
                for out in outs {
                    k = k.saturating_sub(out.len());
                    for (j, &b) in out.iter().enumerate() {
                        if let Some(&s) = src.get(k + j) {
                            self.f.join(b, s);
                        }
                    }
                }
            }
            Kind::Merge => {
                let mut all = Vec::new();
                for v in ins.iter().rev() {
                    all.extend(v.iter().copied());
                }
                if let Some(out) = outs.first() {
                    for (&b, s) in out.iter().zip(all) {
                        self.f.join(b, s);
                    }
                }
            }
            Kind::Zero => {
                for out in outs {
                    for &b in out {
                        self.f.join(b, GND);
                    }
                }
            }
            Kind::Sink => {}
            Kind::Ram | Kind::Rom | Kind::Terminal | Kind::Model(_) => {
                *self.f.unsupported.entry(b.spec.name.to_string()).or_default() += 1;
                self.f.off_board.extend(outs.iter().flatten());
            }
        }
    }
}

/// Walks chip `top` of `lib` down to bits.
///
/// # Errors
/// An unknown chip, or one that contains itself.
pub fn flatten(lib: &Library, catalog: &Catalog, top: &ChipDef) -> Result<Flat, String> {
    let mut w = Walker {
        lib,
        catalog,
        f: Flat::default(),
    };
    w.f.new_bit(Some("GND".into()));
    w.f.new_bit(Some("VCC".into()));
    let mut ports = Vec::new();
    for p in &top.inputs {
        let bits: Vec<Bit> = bit_names(&p.name, p.width)
            .into_iter()
            .map(|n| {
                let b = w.f.new_bit(Some(n.clone()));
                w.f.inputs.push((n, b));
                b
            })
            .collect();
        ports.push(bits);
    }
    for p in &top.outputs {
        let bits: Vec<Bit> = bit_names(&p.name, p.width)
            .into_iter()
            .map(|n| {
                let b = w.f.new_bit(Some(n.clone()));
                w.f.outputs.push((n, b));
                b
            })
            .collect();
        ports.push(bits);
    }
    if let Some(part) = catalog.by_logic(&top.name) {
        // The top chip is itself an IC: one of it.
        let mut pins = HashMap::new();
        for (p, bits) in top.inputs.iter().chain(&top.outputs).zip(&ports) {
            for (n, b) in bit_names(&p.name, p.width).into_iter().zip(bits) {
                pins.insert(n, *b);
            }
        }
        w.f.prims.push(Prim::Ic {
            part: part.number.clone(),
            path: top.name.clone(),
            pins,
        });
        return Ok(w.f);
    }
    w.walk(top, "", &ports, 0)?;
    Ok(w.f)
}
