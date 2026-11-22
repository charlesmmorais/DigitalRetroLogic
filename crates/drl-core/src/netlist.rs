//! The netlist IR every engine runs, and the flattener that builds it.
//!
//! Flattening (from DBL's compiler, generalised):
//!
//! - Every pin and net of every chip, at any depth, becomes a *slot*. Slots
//!   joined by a connection, or a pin and the signal fed to it, are the same
//!   electrical node (a union-find over slots): chip boundaries and plain
//!   wires vanish.
//! - Each node becomes one [`Net`]. A node with one producer (a gate output,
//!   a part output, a constant, a top-level input) is written by it
//!   directly. A node with several producers gets a [`Op::Resolve`] that
//!   combines them by strength; each producer writes a private net.
//! - A node nobody drives is a constant `Z`.
//!
//! What is left is a list of operations over one array of nets, plus the
//! stateful parts (flip-flops, memories, clocks, terminals).

use std::fmt;

use crate::builtins::{Builtin, DEFAULT_PERIOD_PS, Delay, GateKind, Kind};
use crate::design::{ChipDef, ChipRef, Library, Pin, Sig};
use crate::logic::{Logic, Strength, mask};
use crate::model::ModelSpec;

/// Deepest chip nesting accepted.
pub const MAX_NESTING: usize = 128;
/// Most slots (pins and nets at every depth) in one design.
pub const MAX_SLOTS: usize = 1 << 24;

/// Index of a net in a [`Netlist`].
pub type NetId = u32;

/// A range of [`Netlist::args`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Span {
    /// First argument.
    pub start: u32,
    /// Number of arguments.
    pub len: u32,
}

/// One net.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Net {
    /// Width in bits.
    pub width: u32,
    /// Strength of whatever writes it (matters to a [`Op::Resolve`] reading it).
    pub strength: Strength,
    /// Fixed value, for constants and undriven nets.
    pub konst: Option<Logic>,
}

/// A combinational operation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    /// A gate over its arguments.
    Gate {
        /// Function.
        kind: GateKind,
        /// Inputs.
        args: Span,
        /// Output.
        out: NetId,
    },
    /// `out = sel ? b : a`.
    Mux {
        /// Select (1 bit).
        sel: NetId,
        /// Chosen when `sel` is 0.
        a: NetId,
        /// Chosen when `sel` is 1.
        b: NetId,
        /// Output.
        out: NetId,
    },
    /// `out = en ? a : Z`.
    Tristate {
        /// Input.
        a: NetId,
        /// Enable (1 bit).
        en: NetId,
        /// Output.
        out: NetId,
    },
    /// 0 where `a` is 0, `Z` where it is 1.
    OpenCollector {
        /// Input.
        a: NetId,
        /// Output.
        out: NetId,
    },
    /// Bits of `src` from `lo`, as wide as `out`.
    Slice {
        /// Source.
        src: NetId,
        /// Lowest bit taken.
        lo: u32,
        /// Output.
        out: NetId,
    },
    /// Arguments side by side, the first in the most significant bits.
    Concat {
        /// Parts.
        args: Span,
        /// Output.
        out: NetId,
    },
    /// Several drivers of one node, combined by strength.
    Resolve {
        /// The drivers' private nets.
        args: Span,
        /// The node.
        out: NetId,
    },
    /// The combinational side of part `n` (memory read, latch).
    Part(u32),
}

/// What a stateful part is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PartKind {
    /// `[D, CLK] -> [Q]`.
    Dff,
    /// `[D, CLK, PRE_N, CLR_N] -> [Q, QN]`.
    DffSr,
    /// `[D, LOAD, RESET, CLK] -> [Q]`.
    Reg,
    /// `[D, EN] -> [Q]`.
    Latch,
    /// `[ADDRESS, DATA, WRITE, RESET, CLOCK] -> [OUT]`.
    Ram,
    /// `[ADDRESS] -> [OUT]`.
    Rom,
    /// `[] -> [CLK]`.
    Clock,
    /// `[DATA, WRITE, READ, RESET, CLOCK] -> [KEY, READY]`.
    Terminal,
    /// A behavioral part written in Rust.
    Model(&'static ModelSpec),
}

impl PartKind {
    /// Index of the input whose rising edge the part acts on.
    pub fn clock_input(self) -> Option<usize> {
        match self {
            PartKind::Dff | PartKind::DffSr => Some(1),
            PartKind::Reg => Some(3),
            PartKind::Ram | PartKind::Terminal => Some(4),
            PartKind::Latch | PartKind::Rom | PartKind::Clock | PartKind::Model(_) => None,
        }
    }

    /// Indices of every input whose changes the part acts on (a model may
    /// have several clocks, and act on both edges).
    pub fn clock_inputs(self) -> &'static [usize] {
        match self {
            PartKind::Dff | PartKind::DffSr => &[1],
            PartKind::Reg => &[3],
            PartKind::Ram | PartKind::Terminal => &[4],
            PartKind::Model(m) => m.clocks,
            PartKind::Latch | PartKind::Rom | PartKind::Clock => &[],
        }
    }

    /// True if its outputs follow its inputs at once (an [`Op::Part`]).
    pub fn is_combinational(self) -> bool {
        match self {
            PartKind::Model(m) => m.combinational,
            k => matches!(k, PartKind::Latch | PartKind::Ram | PartKind::Rom | PartKind::DffSr),
        }
    }
}

/// A part with state or behaviour beyond a gate.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Part {
    /// What it is.
    pub kind: PartKind,
    /// Data width.
    pub width: u32,
    /// Address width (memories).
    pub addr: u32,
    /// Input nets, in pin order.
    pub inputs: Vec<NetId>,
    /// Output nets, in pin order.
    pub outputs: Vec<NetId>,
    /// Hierarchical name, e.g. `sys.mem`.
    pub path: String,
    /// ROM contents.
    pub data: Vec<u64>,
    /// CLOCK period in picoseconds.
    pub period_ps: u64,
    /// Clock to output (or access time of a memory).
    pub delay: Delay,
    /// Setup time before the clock edge, picoseconds (0: not checked).
    pub setup_ps: u32,
    /// Hold time after the clock edge, picoseconds (0: not checked).
    pub hold_ps: u32,
}

/// A flattened design.
#[derive(Clone, Debug, Default)]
pub struct Netlist {
    /// Name of the top chip.
    pub name: String,
    /// Every net.
    pub nets: Vec<Net>,
    /// Combinational operations, in no particular order.
    pub ops: Vec<Op>,
    /// Arguments of gates, concatenations and resolutions.
    pub args: Vec<NetId>,
    /// Output delay of each operation (same index as `ops`).
    pub delays: Vec<Delay>,
    /// Stateful parts.
    pub parts: Vec<Part>,
    /// Top-level input pins and the nets they write.
    pub inputs: Vec<(Pin, NetId)>,
    /// Top-level output pins and the nets they read.
    pub outputs: Vec<(Pin, NetId)>,
    /// Named nets at every depth (`core.PC`), for probes.
    pub names: Vec<(String, NetId)>,
}

/// Counts of what a netlist holds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stats {
    /// Nets.
    pub nets: usize,
    /// Gates.
    pub gates: usize,
    /// Resolved (multi-driver) nets.
    pub resolves: usize,
    /// Other combinational operations.
    pub other_ops: usize,
    /// Stateful parts.
    pub parts: usize,
}

impl Netlist {
    /// The arguments in `span`.
    pub fn span(&self, span: Span) -> &[NetId] {
        let s = span.start as usize;
        self.args.get(s..s + span.len as usize).unwrap_or_default()
    }

    /// Calls `f` with every net `op` reads.
    pub fn reads(&self, op: &Op, mut f: impl FnMut(NetId)) {
        match *op {
            Op::Gate { args, .. } | Op::Concat { args, .. } | Op::Resolve { args, .. } => {
                self.span(args).iter().copied().for_each(f);
            }
            Op::Mux { sel, a, b, .. } => {
                f(sel);
                f(a);
                f(b);
            }
            Op::Tristate { a, en, .. } => {
                f(a);
                f(en);
            }
            Op::OpenCollector { a, .. } => f(a),
            Op::Slice { src, .. } => f(src),
            Op::Part(p) => {
                if let Some(p) = self.parts.get(p as usize) {
                    // Only what the combinational side reads: a RAM's address.
                    match p.kind {
                        PartKind::Ram | PartKind::Rom => p.inputs.first().copied().into_iter().for_each(f),
                        _ => p.inputs.iter().copied().for_each(f),
                    }
                }
            }
        }
    }

    /// Calls `f` with every net `op` writes.
    pub fn writes(&self, op: &Op, mut f: impl FnMut(NetId)) {
        match *op {
            Op::Gate { out, .. }
            | Op::Mux { out, .. }
            | Op::Tristate { out, .. }
            | Op::OpenCollector { out, .. }
            | Op::Slice { out, .. }
            | Op::Concat { out, .. }
            | Op::Resolve { out, .. } => f(out),
            Op::Part(p) => {
                if let Some(p) = self.parts.get(p as usize) {
                    p.outputs.iter().copied().for_each(f);
                }
            }
        }
    }

    /// A named net (`PC`, `core.PC`), case-insensitive.
    pub fn find(&self, name: &str) -> Option<NetId> {
        self.names
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|&(_, id)| id)
    }

    /// Width of a net.
    pub fn width(&self, net: NetId) -> u32 {
        self.nets.get(net as usize).map_or(0, |n| n.width)
    }

    /// What the netlist holds.
    pub fn stats(&self) -> Stats {
        let mut s = Stats {
            nets: self.nets.len(),
            parts: self.parts.len(),
            ..Stats::default()
        };
        for op in &self.ops {
            match op {
                Op::Gate { .. } => s.gates += 1,
                Op::Resolve { .. } => s.resolves += 1,
                _ => s.other_ops += 1,
            }
        }
        s
    }
}

/// Why a design could not be flattened.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FlattenError(pub String);

impl fmt::Display for FlattenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for FlattenError {}

fn err<T>(msg: impl Into<String>) -> Result<T, FlattenError> {
    Err(FlattenError(msg.into()))
}

/// What writes a slot.
#[derive(Clone, Copy, Debug)]
enum Prod {
    /// Output of op `n`.
    Op(u32),
    /// Output `k` of part `p`.
    PartOut(u32, u32),
    /// A constant.
    Const(Logic, Strength),
    /// Top-level input `n`.
    Input(u32),
}

#[derive(Default)]
struct Flat {
    width: Vec<u32>,
    parent: Vec<u32>,
    prods: Vec<(u32, Prod)>,
    ops: Vec<Op>,
    args: Vec<u32>,
    parts: Vec<Part>,
    names: Vec<(String, u32)>,
    delays: Vec<Delay>,
    /// Delay given to the operations being emitted.
    delay_now: Delay,
}

impl Flat {
    fn slot(&mut self, width: u32) -> Result<u32, FlattenError> {
        if self.width.len() >= MAX_SLOTS {
            return err(format!("the design is too large (more than {MAX_SLOTS} nets)"));
        }
        let id = self.width.len() as u32;
        self.width.push(width);
        self.parent.push(id);
        Ok(id)
    }

    fn root(&mut self, mut s: u32) -> u32 {
        while let Some(&p) = self.parent.get(s as usize) {
            if p == s {
                break;
            }
            // Path halving.
            let gp = self.parent.get(p as usize).copied().unwrap_or(p);
            if let Some(slot) = self.parent.get_mut(s as usize) {
                *slot = gp;
            }
            s = gp;
        }
        s
    }

    fn join(&mut self, a: u32, b: u32, what: &dyn Fn() -> String) -> Result<(), FlattenError> {
        let (ra, rb) = (self.root(a), self.root(b));
        if ra == rb {
            return Ok(());
        }
        let (wa, wb) = (self.w(ra), self.w(rb));
        if wa != wb {
            return err(format!("{}: joins a {wa}-bit net to a {wb}-bit one", what()));
        }
        if let Some(p) = self.parent.get_mut(rb as usize) {
            *p = ra;
        }
        Ok(())
    }

    fn w(&self, s: u32) -> u32 {
        self.width.get(s as usize).copied().unwrap_or(0)
    }

    fn push_args(&mut self, a: &[u32]) -> Span {
        let start = self.args.len() as u32;
        self.args.extend_from_slice(a);
        Span {
            start,
            len: a.len() as u32,
        }
    }

    fn op(&mut self, op: Op, out: u32) {
        let i = self.ops.len() as u32;
        self.ops.push(op);
        self.delays.push(self.delay_now);
        self.prods.push((out, Prod::Op(i)));
    }

    fn constant(&mut self, v: Logic, width: u32, s: Strength) -> Result<u32, FlattenError> {
        let slot = self.slot(width)?;
        self.prods.push((slot, Prod::Const(v.masked(width), s)));
        Ok(slot)
    }

    /// A slot carrying `sig`.
    fn sig(&mut self, sig: &Sig, local: &[u32], chip: &ChipDef) -> Result<u32, FlattenError> {
        let net = |n: u32| {
            local
                .get(n as usize)
                .copied()
                .ok_or_else(|| FlattenError(format!("{}: net {n} out of range", chip.name)))
        };
        match sig {
            Sig::Net(n) => net(*n),
            Sig::Const(v, w) => self.constant(*v, *w, Strength::Strong),
            Sig::Slice { net: n, lo, width } => {
                let src = net(*n)?;
                let out = self.slot(*width)?;
                self.op(Op::Slice { src, lo: *lo, out }, out);
                Ok(out)
            }
            Sig::Concat(parts) => {
                let mut slots = Vec::with_capacity(parts.len());
                for p in parts {
                    slots.push(self.sig(p, local, chip)?);
                }
                let w = slots.iter().map(|&s| self.w(s)).sum();
                let out = self.slot(w)?;
                let args = self.push_args(&slots);
                self.op(Op::Concat { args, out }, out);
                Ok(out)
            }
        }
    }

    fn chip(
        &mut self,
        lib: &Library,
        def: &ChipDef,
        path: &str,
        pins: &[u32],
        depth: usize,
    ) -> Result<(), FlattenError> {
        if depth > MAX_NESTING {
            return err(format!(
                "chip '{}' is nested more than {MAX_NESTING} deep (or contains itself)",
                def.name
            ));
        }
        def.validate().map_err(FlattenError)?;
        let mut local = Vec::with_capacity(def.nets.len());
        for (i, n) in def.nets.iter().enumerate() {
            let s = match pins.get(i) {
                Some(&s) => s,
                None => self.slot(n.width)?,
            };
            if !n.name.is_empty() && !n.name.starts_with('_') {
                let name = if path.is_empty() {
                    n.name.clone()
                } else {
                    format!("{path}.{}", n.name)
                };
                self.names.push((name, s));
            }
            local.push(s);
        }
        let at = |what: &str| {
            if path.is_empty() {
                format!("{} {what}", def.name)
            } else {
                format!("{path} ({}) {what}", def.name)
            }
        };
        for (net, sig) in &def.connections {
            let s = self.sig(sig, &local, def)?;
            let target = local.get(*net as usize).copied().unwrap_or(s);
            let name = def.nets.get(*net as usize).map_or("?", |n| n.name.as_str());
            self.join(target, s, &|| at(&format!("net '{name}'")))?;
        }
        for inst in &def.instances {
            let ipath = if path.is_empty() {
                inst.name.clone()
            } else {
                format!("{path}.{}", inst.name)
            };
            let mut ins = Vec::with_capacity(inst.inputs.len());
            for s in &inst.inputs {
                ins.push(self.sig(s, &local, def)?);
            }
            let mut outs = Vec::with_capacity(inst.outputs.len());
            for &o in &inst.outputs {
                outs.push(
                    local
                        .get(o as usize)
                        .copied()
                        .ok_or_else(|| FlattenError(format!("{}: bad output net", def.name)))?,
                );
            }
            match &inst.chip {
                ChipRef::Builtin(b) => {
                    self.delay_now = b.options.delay.or(def.delay).unwrap_or_default();
                    let r = self.builtin(b, &ins, &outs, &ipath);
                    self.delay_now = Delay::default();
                    r?;
                }
                ChipRef::Custom(name) => {
                    let Some(child) = lib.get(name) else {
                        return err(format!("{}: chip '{name}' is not in the library", at(&inst.name)));
                    };
                    if child.inputs.len() != ins.len() || child.outputs.len() != outs.len() {
                        return err(format!(
                            "{}: '{name}' has {} inputs and {} outputs, the instance gives {} and {}",
                            at(&inst.name),
                            child.inputs.len(),
                            child.outputs.len(),
                            ins.len(),
                            outs.len()
                        ));
                    }
                    let mut pins = ins;
                    pins.extend(outs);
                    for (i, (p, &s)) in child.inputs.iter().chain(&child.outputs).zip(&pins).enumerate() {
                        if p.width != self.w(s) {
                            return err(format!(
                                "{}: pin {} of '{name}' is {} bits, the signal {} (pin {i})",
                                at(&inst.name),
                                p.name,
                                p.width,
                                self.w(s)
                            ));
                        }
                    }
                    self.chip(lib, child, &ipath, &pins, depth + 1)?;
                }
            }
        }
        Ok(())
    }

    fn builtin(&mut self, b: &Builtin, ins: &[u32], outs: &[u32], path: &str) -> Result<(), FlattenError> {
        b.validate().map_err(|e| FlattenError(format!("{path}: {e}")))?;
        let expected_in = b.inputs();
        let expected_out = b.outputs();
        if ins.len() != expected_in.len() || outs.len() != expected_out.len() {
            return err(format!(
                "{path}: {} needs {} inputs and {} outputs",
                b.spec.name,
                expected_in.len(),
                expected_out.len()
            ));
        }
        for (p, &s) in expected_in.iter().chain(&expected_out).zip(ins.iter().chain(outs)) {
            if p.width != self.w(s) {
                return err(format!(
                    "{path}: pin {} of {} is {} bits, the signal {}",
                    p.name,
                    b.spec.name,
                    p.width,
                    self.w(s)
                ));
            }
        }
        // Each output gets its own slot, joined to the net it drives.
        let mut fresh = Vec::with_capacity(outs.len());
        for &o in outs {
            let f = self.slot(self.w(o))?;
            let name = path.to_string();
            self.join(o, f, &|| name.clone())?;
            fresh.push(f);
        }
        let out0 = fresh.first().copied();
        let w = b.width;
        let in_at = |i: usize| ins.get(i).copied().unwrap_or(0);
        match b.spec.kind {
            Kind::Gate(kind) => {
                let args = self.push_args(ins);
                if let Some(out) = out0 {
                    self.op(Op::Gate { kind, args, out }, out);
                }
            }
            Kind::Mux => {
                if let Some(out) = out0 {
                    let (sel, a, bb) = (in_at(0), in_at(1), in_at(2));
                    self.op(Op::Mux { sel, a, b: bb, out }, out);
                }
            }
            Kind::Tristate => {
                if let Some(out) = out0 {
                    self.op(
                        Op::Tristate {
                            a: in_at(0),
                            en: in_at(1),
                            out,
                        },
                        out,
                    );
                }
            }
            Kind::OpenCollector => {
                if let Some(out) = out0 {
                    self.op(Op::OpenCollector { a: in_at(0), out }, out);
                }
            }
            Kind::PullUp | Kind::PullDown | Kind::Zero => {
                let (v, s) = match b.spec.kind {
                    Kind::PullUp => (Logic::known(mask(w), w), Strength::Weak),
                    Kind::PullDown => (Logic::ZERO, Strength::Weak),
                    _ => (Logic::ZERO, Strength::Strong),
                };
                for &f in &fresh {
                    let fw = self.w(f);
                    self.prods.push((f, Prod::Const(v.masked(fw), s)));
                }
            }
            Kind::Sink => {}
            Kind::Split => {
                let total = ins.first().map_or(0, |&s| self.w(s));
                let mut top = total;
                for &f in &fresh {
                    let fw = self.w(f);
                    top = top.saturating_sub(fw);
                    self.op(
                        Op::Slice {
                            src: in_at(0),
                            lo: top,
                            out: f,
                        },
                        f,
                    );
                }
            }
            Kind::Merge => {
                let args = self.push_args(ins);
                if let Some(out) = out0 {
                    self.op(Op::Concat { args, out }, out);
                }
            }
            Kind::Dff
            | Kind::Reg
            | Kind::DffSr
            | Kind::Latch
            | Kind::Ram
            | Kind::Rom
            | Kind::Clock
            | Kind::Terminal
            | Kind::Model(_) => {
                let kind = match b.spec.kind {
                    Kind::Dff => PartKind::Dff,
                    Kind::Reg => PartKind::Reg,
                    Kind::DffSr => PartKind::DffSr,
                    Kind::Latch => PartKind::Latch,
                    Kind::Ram => PartKind::Ram,
                    Kind::Rom => PartKind::Rom,
                    Kind::Clock => PartKind::Clock,
                    Kind::Model(m) => PartKind::Model(m),
                    _ => PartKind::Terminal,
                };
                let p = self.parts.len() as u32;
                self.parts.push(Part {
                    kind,
                    width: w,
                    addr: b.addr,
                    inputs: ins.to_vec(),
                    outputs: fresh.clone(),
                    path: path.to_string(),
                    data: b.options.data.clone(),
                    period_ps: b.options.period_ps.unwrap_or(DEFAULT_PERIOD_PS).max(2),
                    delay: self.delay_now,
                    setup_ps: b.options.setup_ps.unwrap_or(0),
                    hold_ps: b.options.hold_ps.unwrap_or(0),
                });
                for (k, &f) in fresh.iter().enumerate() {
                    self.prods.push((f, Prod::PartOut(p, k as u32)));
                }
                if kind.is_combinational() {
                    self.ops.push(Op::Part(p));
                    self.delays.push(self.delay_now);
                }
            }
        }
        Ok(())
    }
}

/// Flattens `top` (and every chip it uses from `lib`) into a netlist.
pub fn flatten(lib: &Library, top: &ChipDef) -> Result<Netlist, FlattenError> {
    let mut f = Flat::default();
    let mut pins = Vec::new();
    for (i, p) in top.inputs.iter().enumerate() {
        let s = f.slot(p.width)?;
        f.prods.push((s, Prod::Input(i as u32)));
        pins.push(s);
    }
    for p in &top.outputs {
        pins.push(f.slot(p.width)?);
    }
    f.chip(lib, top, "", &pins, 0)?;

    // Nodes: one net per union-find root.
    let n_slots = f.width.len();
    let mut node_of = vec![u32::MAX; n_slots];
    let mut nets: Vec<Net> = Vec::new();
    for s in 0..n_slots as u32 {
        let r = f.root(s);
        let id = match node_of.get(r as usize).copied() {
            Some(id) if id != u32::MAX => id,
            _ => {
                let id = nets.len() as u32;
                nets.push(Net {
                    width: f.w(r),
                    strength: Strength::Strong,
                    konst: None,
                });
                if let Some(slot) = node_of.get_mut(r as usize) {
                    *slot = id;
                }
                id
            }
        };
        if let Some(slot) = node_of.get_mut(s as usize) {
            *slot = id;
        }
    }
    let node = |s: u32| node_of.get(s as usize).copied().unwrap_or(0);

    let mut by_node: Vec<Vec<Prod>> = vec![Vec::new(); nets.len()];
    for &(slot, p) in &f.prods {
        if let Some(v) = by_node.get_mut(node(slot) as usize) {
            v.push(p);
        }
    }

    // Where each producer writes.
    let mut op_out = vec![0u32; f.ops.len()];
    let mut input_net = vec![0u32; top.inputs.len()];
    let mut part_out: Vec<Vec<u32>> = f.parts.iter().map(|p| vec![0; p.outputs.len()]).collect();
    let mut resolves: Vec<(Vec<u32>, u32)> = Vec::new();
    let mut assign = |p: Prod, net: u32, nets: &mut Vec<Net>| match p {
        Prod::Op(i) => {
            if let Some(o) = op_out.get_mut(i as usize) {
                *o = net;
            }
        }
        Prod::PartOut(pi, k) => {
            if let Some(o) = part_out.get_mut(pi as usize).and_then(|v| v.get_mut(k as usize)) {
                *o = net;
            }
        }
        Prod::Const(v, s) => {
            if let Some(n) = nets.get_mut(net as usize) {
                n.konst = Some(v);
                n.strength = s;
            }
        }
        Prod::Input(i) => {
            if let Some(o) = input_net.get_mut(i as usize) {
                *o = net;
            }
        }
    };
    for (id, prods) in by_node.iter().enumerate() {
        let id = id as u32;
        match prods.as_slice() {
            [] => {
                if let Some(n) = nets.get_mut(id as usize) {
                    n.konst = Some(Logic::z(n.width));
                }
            }
            [p] => assign(*p, id, &mut nets),
            many => {
                let width = nets.get(id as usize).map_or(1, |n| n.width);
                let mut privs = Vec::with_capacity(many.len());
                for &p in many {
                    let private = nets.len() as u32;
                    nets.push(Net {
                        width,
                        strength: Strength::Strong,
                        konst: None,
                    });
                    assign(p, private, &mut nets);
                    privs.push(private);
                }
                resolves.push((privs, id));
            }
        }
    }

    // Rewrite slots into nets.
    let args: Vec<u32> = f.args.iter().map(|&s| node(s)).collect();
    let mut ops = Vec::with_capacity(f.ops.len() + resolves.len());
    for (i, op) in f.ops.iter().enumerate() {
        let out = op_out.get(i).copied().unwrap_or(0);
        ops.push(match *op {
            Op::Gate { kind, args, .. } => Op::Gate { kind, args, out },
            Op::Mux { sel, a, b, .. } => Op::Mux {
                sel: node(sel),
                a: node(a),
                b: node(b),
                out,
            },
            Op::Tristate { a, en, .. } => Op::Tristate {
                a: node(a),
                en: node(en),
                out,
            },
            Op::OpenCollector { a, .. } => Op::OpenCollector { a: node(a), out },
            Op::Slice { src, lo, .. } => Op::Slice {
                src: node(src),
                lo,
                out,
            },
            Op::Concat { args, .. } => Op::Concat { args, out },
            Op::Resolve { args, .. } => Op::Resolve { args, out },
            Op::Part(p) => Op::Part(p),
        });
    }
    let mut delays = f.delays.clone();
    delays.resize(ops.len(), Delay::default());
    let mut netlist = Netlist {
        name: top.name.clone(),
        nets,
        ops,
        args,
        delays,
        parts: Vec::new(),
        inputs: top.inputs.iter().cloned().zip(input_net).collect(),
        outputs: Vec::new(),
        names: Vec::new(),
    };
    for (privs, out) in resolves {
        let start = netlist.args.len() as u32;
        netlist.args.extend_from_slice(&privs);
        netlist.delays.push(Delay::default());
        netlist.ops.push(Op::Resolve {
            args: Span {
                start,
                len: privs.len() as u32,
            },
            out,
        });
    }
    netlist.parts = f
        .parts
        .into_iter()
        .zip(part_out)
        .map(|(mut p, outs)| {
            p.inputs = p.inputs.iter().map(|&s| node(s)).collect();
            p.outputs = outs;
            p
        })
        .collect();
    netlist.outputs = top
        .outputs
        .iter()
        .cloned()
        .zip(pins.iter().skip(top.inputs.len()).map(|&s| node(s)))
        .collect();
    netlist.names = f.names.into_iter().map(|(n, s)| (n, node(s))).collect();
    Ok(netlist)
}
