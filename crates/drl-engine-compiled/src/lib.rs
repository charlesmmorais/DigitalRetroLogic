//! Compiled zero-delay engine.
//!
//! The netlist runs as a flat list of operations in dependency order (as in
//! DBL): combinational logic settles in one pass, and only feedback loops
//! (strongly connected groups of operations, such as latches built from
//! gates) are repeated until they stop changing.
//!
//! Time advances from clock edge to clock edge. After every change the
//! engine settles the logic, then finds every clocked part whose clock rose
//! and updates them **together**, from values sampled before any of them
//! changed; then it settles again, for clocks derived from those parts. So
//! registers and memories on the same edge never race, and a RAM no longer
//! needs `NOT(CLK)` as it did in DBL.
#![forbid(unsafe_code)]

use std::collections::VecDeque;

use drl_core::builtins::GateKind;
use drl_core::logic::resolve;
use drl_core::rng::Rng;
use drl_core::{Logic, Model, NetId, Netlist, Op, PartKind, Strength, mask};

/// Most passes over one feedback loop before it counts as oscillating.
pub const MAX_LOOP_PASSES: u32 = 256;
/// Most rounds of clock edges caused by one change.
pub const MAX_EDGE_ROUNDS: u32 = 64;
/// Most bytes a terminal keeps of what it printed.
pub const MAX_TRANSCRIPT: usize = 1 << 16;
/// Most keys a terminal queues.
pub const MAX_KEYS: usize = 256;
/// Conflicts kept for reporting (the count goes on).
pub const MAX_CONFLICTS_KEPT: usize = 32;

/// What nets, registers and memories hold before anything drives them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Init {
    /// Unknown: shows registers that are never reset.
    #[default]
    X,
    /// Zero, as DBL circuits expect.
    Zero,
}

/// Engine options.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Options {
    /// Power-up values.
    pub init: Init,
    /// Seed for anything random.
    pub seed: u64,
}

/// A bus conflict: strong drivers disagreed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Conflict {
    /// Simulated time, picoseconds.
    pub time_ps: u64,
    /// The net.
    pub net: NetId,
    /// Bits in conflict.
    pub bits: u64,
}

#[derive(Clone, Copy, Debug)]
enum Step {
    One(u32),
    Loop { start: u32, len: u32 },
}

#[derive(Clone, Debug)]
enum State {
    Reg {
        q: Logic,
        last: Logic,
    },
    Latch {
        q: Logic,
    },
    Ram {
        mem: Vec<Logic>,
        last: Logic,
    },
    Rom,
    Clock {
        high: bool,
        next_edge: u64,
    },
    Terminal {
        keys: VecDeque<u8>,
        printed: Vec<u8>,
        last: Logic,
    },
    Model {
        m: Box<dyn Model>,
        /// Last value of each clock input.
        last: Vec<Logic>,
    },
}

/// A running simulation of one netlist.
#[derive(Clone, Debug)]
pub struct Sim {
    nl: Netlist,
    nets: Vec<Logic>,
    order: Vec<u32>,
    plan: Vec<Step>,
    states: Vec<State>,
    clocked: Vec<u32>,
    clocks: Vec<u32>,
    time_ps: u64,
    conflicts: Vec<Conflict>,
    conflict_count: u64,
    settled: bool,
}

fn get(nets: &[Logic], n: NetId) -> Logic {
    nets.get(n as usize).copied().unwrap_or_default()
}

impl Sim {
    /// A simulation of `nl`, powered up as `opts` says, and settled.
    pub fn new(nl: Netlist, opts: Options) -> Sim {
        let mut rng = Rng::new(opts.seed);
        let start = |w: u32| match opts.init {
            Init::X => Logic::x(w),
            Init::Zero => Logic::ZERO,
        };
        let nets: Vec<Logic> = nl
            .nets
            .iter()
            .map(|n| n.konst.unwrap_or_else(|| start(n.width)))
            .collect();
        let _ = rng.next_u32();
        let mut states = Vec::with_capacity(nl.parts.len());
        let (mut clocked, mut clocks) = (Vec::new(), Vec::new());
        for (i, p) in nl.parts.iter().enumerate() {
            let w = p.width;
            states.push(match p.kind {
                PartKind::Dff | PartKind::Reg => State::Reg {
                    q: start(w),
                    last: Logic::x(1),
                },
                PartKind::Latch => State::Latch { q: start(w) },
                PartKind::Ram => State::Ram {
                    mem: vec![start(w); 1usize << p.addr.min(drl_core::builtins::MAX_ADDR_BITS)],
                    last: Logic::x(1),
                },
                PartKind::Rom => State::Rom,
                PartKind::Clock => State::Clock {
                    high: false,
                    next_edge: p.period_ps / 2,
                },
                PartKind::Terminal => State::Terminal {
                    keys: VecDeque::new(),
                    printed: Vec::new(),
                    last: Logic::x(1),
                },
                PartKind::Model(spec) => State::Model {
                    m: (spec.make)(),
                    last: vec![Logic::x(1); spec.clocks.len()],
                },
            });
            if !p.kind.clock_inputs().is_empty() {
                clocked.push(i as u32);
            }
            if p.kind == PartKind::Clock || matches!(p.kind, PartKind::Model(_)) {
                clocks.push(i as u32);
            }
        }
        let (order, plan) = schedule(&nl);
        let mut sim = Sim {
            nl,
            nets,
            order,
            plan,
            states,
            clocked,
            clocks,
            time_ps: 0,
            conflicts: Vec::new(),
            conflict_count: 0,
            settled: true,
        };
        sim.write_state_outputs();
        sim.settle();
        sim
    }

    /// The netlist.
    pub fn netlist(&self) -> &Netlist {
        &self.nl
    }

    /// Simulated time in picoseconds.
    pub fn time_ps(&self) -> u64 {
        self.time_ps
    }

    /// False if the last settle hit an oscillating loop or endless edges.
    pub fn settled(&self) -> bool {
        self.settled
    }

    /// Bus conflicts seen so far.
    pub fn conflict_count(&self) -> u64 {
        self.conflict_count
    }

    /// The first conflicts seen (up to [`MAX_CONFLICTS_KEPT`]).
    pub fn conflicts(&self) -> &[Conflict] {
        &self.conflicts
    }

    /// Value of a net.
    pub fn net(&self, n: NetId) -> Logic {
        get(&self.nets, n).masked(self.nl.width(n))
    }

    /// Value of a named net (`PC`, `core.PC`).
    pub fn probe(&self, name: &str) -> Option<Logic> {
        self.nl.find(name).map(|n| self.net(n))
    }

    /// Index of a top-level input, by name (case-insensitive).
    pub fn input_index(&self, name: &str) -> Option<usize> {
        self.nl
            .inputs
            .iter()
            .position(|(p, _)| p.name.eq_ignore_ascii_case(name))
    }

    /// Index of a top-level output, by name (case-insensitive).
    pub fn output_index(&self, name: &str) -> Option<usize> {
        self.nl
            .outputs
            .iter()
            .position(|(p, _)| p.name.eq_ignore_ascii_case(name))
    }

    /// Sets top-level input `i` (does not settle).
    pub fn set_input(&mut self, i: usize, v: Logic) {
        if let Some((p, n)) = self.nl.inputs.get(i)
            && let Some(slot) = self.nets.get_mut(*n as usize)
        {
            *slot = v.masked(p.width);
        }
    }

    /// Value of top-level output `i`.
    pub fn output(&self, i: usize) -> Logic {
        self.nl
            .outputs
            .get(i)
            .map_or_else(|| Logic::z(1), |&(_, n)| self.net(n))
    }

    /// Every output, in pin order.
    pub fn outputs(&self) -> Vec<Logic> {
        (0..self.nl.outputs.len()).map(|i| self.output(i)).collect()
    }

    /// Sets inputs (in pin order) and settles. Returns whether it settled.
    pub fn apply(&mut self, inputs: &[Logic]) -> bool {
        for (i, &v) in inputs.iter().enumerate() {
            self.set_input(i, v);
        }
        self.settle()
    }

    /// Settles the logic and runs every clock edge that follows. Returns
    /// false if a loop oscillated or edges kept coming.
    pub fn settle(&mut self) -> bool {
        let mut ok = true;
        for _ in 0..MAX_EDGE_ROUNDS {
            ok &= self.comb();
            if !self.edges() {
                self.settled = ok;
                return ok;
            }
        }
        self.settled = false;
        false
    }

    /// Runs the CLOCK parts for `ps` picoseconds, settling at every edge.
    /// Returns false if some edge did not settle.
    pub fn run_for(&mut self, ps: u64) -> bool {
        let end = self.time_ps.saturating_add(ps);
        let mut ok = true;
        loop {
            let next = self
                .clocks
                .iter()
                .filter_map(|&c| match self.states.get(c as usize) {
                    Some(State::Clock { next_edge, .. }) => Some(*next_edge),
                    Some(State::Model { m, .. }) => m.next_time(),
                    _ => None,
                })
                .min();
            let Some(next) = next.filter(|&t| t <= end) else {
                break;
            };
            self.time_ps = next;
            for &c in &self.clocks {
                let period = self.nl.parts.get(c as usize).map_or(2, |p| p.period_ps);
                match self.states.get_mut(c as usize) {
                    Some(State::Clock { high, next_edge }) if *next_edge == next => {
                        *high = !*high;
                        // The high half gets the odd picosecond of an odd period.
                        *next_edge += if *high { period - period / 2 } else { period / 2 };
                    }
                    Some(State::Model { m, .. }) if m.next_time() == Some(next) => m.advance(next),
                    _ => {}
                }
            }
            self.write_state_outputs();
            ok &= self.settle();
        }
        self.time_ps = end;
        ok
    }

    /// What terminal `path` printed (`None` if there is no such terminal).
    /// With an empty path, the first terminal.
    pub fn printed(&self, path: &str) -> Option<&[u8]> {
        let i = self.part_index(PartKind::Terminal, path)?;
        match self.states.get(i) {
            Some(State::Terminal { printed, .. }) => Some(printed),
            _ => None,
        }
    }

    /// Queues a key on terminal `path` (empty: the first). False if there is
    /// no such terminal or its queue is full.
    pub fn type_key(&mut self, path: &str, byte: u8) -> bool {
        let Some(i) = self.part_index(PartKind::Terminal, path) else {
            return false;
        };
        let ok = match self.states.get_mut(i) {
            Some(State::Terminal { keys, .. }) if keys.len() < MAX_KEYS => {
                keys.push_back(byte);
                true
            }
            _ => false,
        };
        self.write_state_outputs();
        ok
    }

    /// Contents of RAM `path` (empty: the first).
    pub fn memory(&self, path: &str) -> Option<&[Logic]> {
        let i = self.part_index(PartKind::Ram, path)?;
        match self.states.get(i) {
            Some(State::Ram { mem, .. }) => Some(mem),
            _ => None,
        }
    }

    /// Writes `words` into RAM `path` from `offset`. False if there is no
    /// such RAM or the words do not fit.
    pub fn load_memory(&mut self, path: &str, offset: usize, words: &[u64]) -> bool {
        let Some(i) = self.part_index(PartKind::Ram, path) else {
            return false;
        };
        let w = self.nl.parts.get(i).map_or(8, |p| p.width);
        match self.states.get_mut(i) {
            Some(State::Ram { mem, .. }) if offset.checked_add(words.len()).is_some_and(|e| e <= mem.len()) => {
                for (slot, &v) in mem.iter_mut().skip(offset).zip(words) {
                    *slot = Logic::known(v, w);
                }
                true
            }
            _ => false,
        }
    }

    /// The behavioral part at `path` (empty: the first of type `T`), to read
    /// its state.
    pub fn model<T: 'static>(&self, path: &str) -> Option<&T> {
        self.nl.parts.iter().zip(&self.states).find_map(|(p, st)| match st {
            State::Model { m, .. } if path.is_empty() || p.path.eq_ignore_ascii_case(path) => {
                m.as_any().downcast_ref::<T>()
            }
            _ => None,
        })
    }

    /// The behavioral part at `path` (empty: the first of type `T`), to change
    /// its state.
    pub fn model_mut<T: 'static>(&mut self, path: &str) -> Option<&mut T> {
        let Sim { nl, states, .. } = self;
        nl.parts.iter().zip(states.iter_mut()).find_map(|(p, st)| match st {
            State::Model { m, .. } if path.is_empty() || p.path.eq_ignore_ascii_case(path) => {
                m.as_any_mut().downcast_mut::<T>()
            }
            _ => None,
        })
    }

    fn part_index(&self, kind: PartKind, path: &str) -> Option<usize> {
        self.nl
            .parts
            .iter()
            .position(|p| p.kind == kind && (path.is_empty() || p.path.eq_ignore_ascii_case(path)))
    }

    /// Writes the outputs of parts whose outputs come from state.
    fn write_state_outputs(&mut self) {
        let Sim { nl, nets, states, .. } = self;
        for (p, st) in nl.parts.iter().zip(states.iter_mut()) {
            let set = |nets: &mut Vec<Logic>, k: usize, v: Logic| {
                if let Some(&n) = p.outputs.get(k)
                    && let Some(slot) = nets.get_mut(n as usize)
                {
                    *slot = v;
                }
            };
            match st {
                State::Reg { q, .. } => set(nets, 0, *q),
                State::Clock { high, .. } => set(nets, 0, Logic::bit(*high)),
                State::Terminal { keys, .. } => {
                    set(nets, 0, Logic::known(u64::from(keys.front().copied().unwrap_or(0)), 8));
                    set(nets, 1, Logic::bit(!keys.is_empty()));
                }
                State::Model { m, .. } if !p.kind.is_combinational() => {
                    let ins: Vec<Logic> = p.inputs.iter().map(|&n| get(nets, n)).collect();
                    let mut outs: Vec<Logic> = p.outputs.iter().map(|&n| get(nets, n)).collect();
                    m.eval(&ins, &mut outs);
                    for (k, v) in outs.into_iter().enumerate() {
                        set(nets, k, v);
                    }
                }
                State::Latch { .. } | State::Ram { .. } | State::Rom | State::Model { .. } => {}
            }
        }
    }

    /// One pass of combinational logic; loops repeat until stable.
    fn comb(&mut self) -> bool {
        let mut ok = true;
        for si in 0..self.plan.len() {
            match self.plan.get(si).copied() {
                Some(Step::One(op)) => {
                    self.eval(op);
                }
                Some(Step::Loop { start, len }) => {
                    let mut stable = false;
                    for _ in 0..MAX_LOOP_PASSES {
                        let mut changed = false;
                        for k in start..start + len {
                            let op = self.order.get(k as usize).copied().unwrap_or(0);
                            changed |= self.eval(op);
                        }
                        if !changed {
                            stable = true;
                            break;
                        }
                    }
                    ok &= stable;
                }
                None => {}
            }
        }
        ok
    }

    /// Evaluates one operation; true if its output changed.
    fn eval(&mut self, op_index: u32) -> bool {
        let Some(&op) = self.nl.ops.get(op_index as usize) else {
            return false;
        };
        let nets = &self.nets;
        let w = |n: NetId| self.nl.width(n);
        let (out, v) = match op {
            Op::Gate { kind, args, out } => {
                let width = w(out);
                let a = self.nl.span(args);
                let mut it = a.iter().map(|&n| get(nets, n).as_input());
                let first = it.next().unwrap_or_default();
                let v = match kind {
                    GateKind::Buf => first.masked(width),
                    GateKind::Not => first.not(width),
                    GateKind::And | GateKind::Nand => {
                        let v = it.fold(first.masked(width), |acc, x| acc.and(x, width));
                        if kind == GateKind::Nand { v.not(width) } else { v }
                    }
                    GateKind::Or | GateKind::Nor => {
                        let v = it.fold(first.masked(width), |acc, x| acc.or(x, width));
                        if kind == GateKind::Nor { v.not(width) } else { v }
                    }
                    GateKind::Xor | GateKind::Xnor => {
                        let v = it.fold(first.xor(Logic::ZERO, width), |acc, x| acc.xor(x, width));
                        if kind == GateKind::Xnor { v.not(width) } else { v }
                    }
                };
                (out, v)
            }
            Op::Mux { sel, a, b, out } => (out, Logic::select(get(nets, sel), get(nets, a), get(nets, b), w(out))),
            Op::Tristate { a, en, out } => {
                let width = w(out);
                let e = get(nets, en);
                let v = if e.is_high() {
                    get(nets, a).as_input().masked(width)
                } else if e.is_low() {
                    Logic::z(width)
                } else {
                    Logic::x(width)
                };
                (out, v)
            }
            Op::OpenCollector { a, out } => {
                let width = w(out);
                let x = get(nets, a);
                (out, Logic::from_planes(0, mask(width) & !x.zeros(width), x.ones()))
            }
            Op::Slice { src, lo, out } => (out, get(nets, src).slice(lo, w(out))),
            Op::Concat { args, out } => {
                let total = w(out);
                let mut top = total;
                let mut v = Logic::ZERO;
                for &n in self.nl.span(args) {
                    let pw = w(n);
                    top = top.saturating_sub(pw);
                    v = v.with_slice(top, pw, get(nets, n));
                }
                (out, v)
            }
            Op::Resolve { args, out } => {
                let width = w(out);
                let drivers = self.nl.span(args).iter().map(|&n| {
                    let s = self.nl.nets.get(n as usize).map_or(Strength::Strong, |x| x.strength);
                    (get(nets, n), s)
                });
                let (v, clash) = resolve(drivers, width);
                if clash != 0 {
                    self.conflict_count += 1;
                    if self.conflicts.len() < MAX_CONFLICTS_KEPT {
                        self.conflicts.push(Conflict {
                            time_ps: self.time_ps,
                            net: out,
                            bits: clash,
                        });
                    }
                }
                (out, v)
            }
            Op::Part(p) => return self.eval_part(p),
        };
        match self.nets.get_mut(out as usize) {
            Some(slot) if *slot != v => {
                *slot = v;
                true
            }
            _ => false,
        }
    }

    fn eval_part(&mut self, p: u32) -> bool {
        let Some(part) = self.nl.parts.get(p as usize) else {
            return false;
        };
        if let Some(State::Model { m, .. }) = self.states.get_mut(p as usize) {
            let ins: Vec<Logic> = part.inputs.iter().map(|&n| get(&self.nets, n)).collect();
            let mut outs: Vec<Logic> = part.outputs.iter().map(|&n| get(&self.nets, n)).collect();
            m.eval(&ins, &mut outs);
            let mut changed = false;
            for (&n, v) in part.outputs.iter().zip(outs) {
                let v = v.masked(self.nl.width(n));
                if let Some(slot) = self.nets.get_mut(n as usize)
                    && *slot != v
                {
                    *slot = v;
                    changed = true;
                }
            }
            return changed;
        }
        let input = |k: usize| part.inputs.get(k).map_or_else(|| Logic::x(1), |&n| get(&self.nets, n));
        let width = part.width;
        let v = match (part.kind, self.states.get_mut(p as usize)) {
            (PartKind::Latch, Some(State::Latch { q })) => {
                let (d, en) = (input(0).as_input().masked(width), input(1));
                if en.is_high() {
                    *q = d;
                } else if !en.is_low() {
                    *q = q.merge(d, width);
                }
                *q
            }
            (PartKind::Ram, Some(State::Ram { mem, .. })) => match input(0).value(part.addr) {
                Some(a) => mem.get(a as usize).copied().unwrap_or_else(|| Logic::x(width)),
                None => Logic::x(width),
            },
            (PartKind::Rom, _) => match input(0).value(part.addr) {
                Some(a) => Logic::known(part.data.get(a as usize).copied().unwrap_or(0), width),
                None => Logic::x(width),
            },
            _ => return false,
        };
        let out = part.outputs.first().copied().unwrap_or(0);
        match self.nets.get_mut(out as usize) {
            Some(slot) if *slot != v => {
                *slot = v;
                true
            }
            _ => false,
        }
    }

    /// Finds clocked parts whose clock rose, updates them all from values
    /// sampled first, and writes their outputs. True if any fired.
    fn edges(&mut self) -> bool {
        let mut fired: Vec<(u32, Vec<Logic>)> = Vec::new();
        let mut model_edges: Vec<(u32, usize, bool, Vec<Logic>)> = Vec::new();
        for &pi in &self.clocked {
            let Some(part) = self.nl.parts.get(pi as usize) else {
                continue;
            };
            if let Some(State::Model { last, .. }) = self.states.get_mut(pi as usize) {
                let mut sampled: Option<Vec<Logic>> = None;
                for (k, &ci) in part.kind.clock_inputs().iter().enumerate() {
                    let now = part
                        .inputs
                        .get(ci)
                        .map_or_else(|| Logic::x(1), |&n| get(&self.nets, n))
                        .masked(1);
                    let Some(prev) = last.get_mut(k) else { continue };
                    let edge = if prev.is_low() && now.is_high() {
                        Some(true)
                    } else if prev.is_high() && now.is_low() {
                        Some(false)
                    } else {
                        None
                    };
                    *prev = now;
                    if let Some(rising) = edge {
                        let ins = sampled
                            .get_or_insert_with(|| part.inputs.iter().map(|&n| get(&self.nets, n)).collect())
                            .clone();
                        model_edges.push((pi, k, rising, ins));
                    }
                }
                continue;
            }
            let Some(ci) = part.kind.clock_input() else {
                continue;
            };
            let clk = part.inputs.get(ci).map_or_else(|| Logic::x(1), |&n| get(&self.nets, n));
            let last = match self.states.get_mut(pi as usize) {
                Some(State::Reg { last, .. } | State::Ram { last, .. } | State::Terminal { last, .. }) => last,
                _ => continue,
            };
            let rising = last.is_low() && clk.is_high();
            *last = clk.masked(1);
            if rising {
                let sampled = part.inputs.iter().map(|&n| get(&self.nets, n)).collect();
                fired.push((pi, sampled));
            }
        }
        if fired.is_empty() && model_edges.is_empty() {
            return false;
        }
        for (pi, k, rising, ins) in model_edges {
            if let Some(State::Model { m, .. }) = self.states.get_mut(pi as usize) {
                m.clock(k, rising, &ins);
            }
        }
        for (pi, ins) in fired {
            let Some(part) = self.nl.parts.get(pi as usize) else {
                continue;
            };
            let w = part.width;
            let at = |k: usize| ins.get(k).copied().unwrap_or_else(|| Logic::x(1));
            match (part.kind, self.states.get_mut(pi as usize)) {
                (PartKind::Dff, Some(State::Reg { q, .. })) => *q = at(0).as_input().masked(w),
                (PartKind::Reg, Some(State::Reg { q, .. })) => {
                    let (d, load, reset) = (at(0).as_input().masked(w), at(1), at(2));
                    if reset.is_high() {
                        *q = Logic::ZERO;
                    } else if !reset.is_low() {
                        *q = q.merge(Logic::ZERO, w).merge(if load.is_low() { *q } else { d }, w);
                    } else if load.is_high() {
                        *q = d;
                    } else if !load.is_low() {
                        *q = q.merge(d, w);
                    }
                }
                (PartKind::Ram, Some(State::Ram { mem, .. })) => {
                    let (addr, data, write, reset) = (at(0), at(1).as_input().masked(w), at(2), at(3));
                    if reset.is_high() {
                        mem.iter_mut().for_each(|m| *m = Logic::ZERO);
                    } else if !write.is_low() {
                        match addr.value(part.addr) {
                            Some(a) => {
                                if let Some(m) = mem.get_mut(a as usize) {
                                    *m = if write.is_high() { data } else { m.merge(data, w) };
                                }
                            }
                            // A write to an unknown address could have hit any word.
                            None => mem.iter_mut().for_each(|m| *m = m.merge(data, w)),
                        }
                    }
                }
                (PartKind::Terminal, Some(State::Terminal { keys, printed, .. })) => {
                    let (data, write, read, reset) = (at(0), at(1), at(2), at(3));
                    if reset.is_high() {
                        keys.clear();
                        printed.clear();
                    } else {
                        if write.is_high()
                            && let Some(b) = data.value(8)
                            && printed.len() < MAX_TRANSCRIPT
                        {
                            printed.push(b as u8);
                        }
                        if read.is_high() {
                            keys.pop_front();
                        }
                    }
                }
                _ => {}
            }
        }
        self.write_state_outputs();
        true
    }
}

/// Orders operations by dependency: strongly connected groups (feedback)
/// become loops, everything else runs once per pass.
fn schedule(nl: &Netlist) -> (Vec<u32>, Vec<Step>) {
    let n_ops = nl.ops.len();
    let mut writer = vec![u32::MAX; nl.nets.len()];
    for (i, op) in nl.ops.iter().enumerate() {
        nl.writes(op, |net| {
            if let Some(w) = writer.get_mut(net as usize) {
                *w = i as u32;
            }
        });
    }
    // succs[u] = ops reading what u writes.
    let mut succ_start = vec![0u32; n_ops + 1];
    let mut edges: Vec<(u32, u32)> = Vec::new();
    for (v, op) in nl.ops.iter().enumerate() {
        nl.reads(op, |net| {
            if let Some(&u) = writer.get(net as usize)
                && u != u32::MAX
            {
                edges.push((u, v as u32));
            }
        });
    }
    edges.sort_unstable();
    edges.dedup();
    for &(u, _) in &edges {
        if let Some(s) = succ_start.get_mut(u as usize + 1) {
            *s += 1;
        }
    }
    for i in 0..n_ops {
        let prev = succ_start.get(i).copied().unwrap_or(0);
        if let Some(s) = succ_start.get_mut(i + 1) {
            *s += prev;
        }
    }
    let succs: Vec<u32> = edges.iter().map(|&(_, v)| v).collect();
    let succ = |u: usize| -> &[u32] {
        let a = succ_start.get(u).copied().unwrap_or(0) as usize;
        let b = succ_start.get(u + 1).copied().unwrap_or(0) as usize;
        succs.get(a..b).unwrap_or_default()
    };
    let self_loop = |u: usize| succ(u).contains(&(u as u32));

    // Tarjan, iterative. SCCs come out in reverse topological order.
    let (mut index, mut low) = (vec![u32::MAX; n_ops], vec![0u32; n_ops]);
    let mut on_stack = vec![false; n_ops];
    let (mut stack, mut sccs): (Vec<u32>, Vec<Vec<u32>>) = (Vec::new(), Vec::new());
    let mut next = 0u32;
    for root in 0..n_ops {
        if index.get(root).copied() != Some(u32::MAX) {
            continue;
        }
        let mut call: Vec<(usize, usize)> = vec![(root, 0)];
        while let Some(&(u, ei)) = call.last() {
            if ei == 0 {
                if let Some(x) = index.get_mut(u) {
                    *x = next;
                }
                if let Some(x) = low.get_mut(u) {
                    *x = next;
                }
                next += 1;
                stack.push(u as u32);
                if let Some(x) = on_stack.get_mut(u) {
                    *x = true;
                }
            }
            let s = succ(u);
            if let Some(&v) = s.get(ei) {
                if let Some(top) = call.last_mut() {
                    top.1 = ei + 1;
                }
                let v = v as usize;
                if index.get(v).copied() == Some(u32::MAX) {
                    call.push((v, 0));
                } else if on_stack.get(v).copied().unwrap_or(false) {
                    let iv = index.get(v).copied().unwrap_or(0);
                    if let Some(lu) = low.get_mut(u) {
                        *lu = (*lu).min(iv);
                    }
                }
                continue;
            }
            call.pop();
            if let Some(&(parent, _)) = call.last() {
                let lu = low.get(u).copied().unwrap_or(0);
                if let Some(lp) = low.get_mut(parent) {
                    *lp = (*lp).min(lu);
                }
            }
            if low.get(u) == index.get(u) {
                let mut scc = Vec::new();
                while let Some(w) = stack.pop() {
                    if let Some(x) = on_stack.get_mut(w as usize) {
                        *x = false;
                    }
                    scc.push(w);
                    if w as usize == u {
                        break;
                    }
                }
                sccs.push(scc);
            }
        }
    }
    let mut order = Vec::with_capacity(n_ops);
    let mut plan = Vec::new();
    for mut scc in sccs.into_iter().rev() {
        let start = order.len() as u32;
        if scc.len() == 1 && !scc.first().is_some_and(|&u| self_loop(u as usize)) {
            plan.push(Step::One(scc.first().copied().unwrap_or(0)));
            order.extend(scc);
        } else {
            scc.sort_unstable();
            let len = scc.len() as u32;
            order.extend(scc);
            plan.push(Step::Loop { start, len });
        }
    }
    (order, plan)
}

#[cfg(test)]
mod tests {
    use super::*;
    use drl_core::builtins::{Builtin, DRL, Options as BOptions, lookup};
    use drl_core::{ChipDef, ChipRef, Instance, Library, Pin, Sig, flatten};

    fn builtin(name: &str, width: u32, n_inputs: usize) -> ChipRef {
        let spec = lookup(DRL, name).expect("builtin");
        ChipRef::Builtin(Builtin {
            spec,
            width,
            addr: 0,
            n_inputs,
            options: BOptions::default(),
        })
    }

    /// SR latch from two NANDs, and a DFF next to it.
    #[test]
    fn nand_latch_and_dff() {
        let mut c = ChipDef::new(
            "T",
            vec![Pin::new("S_N", 1), Pin::new("R_N", 1), Pin::new("CLK", 1)],
            vec![Pin::new("Q", 1), Pin::new("D", 1)],
        );
        let nq = c.add_net("nq", 1);
        c.instances.push(Instance {
            name: "a".into(),
            chip: builtin("NAND", 1, 2),
            inputs: vec![Sig::Net(0), Sig::Net(nq)],
            outputs: vec![3],
        });
        c.instances.push(Instance {
            name: "b".into(),
            chip: builtin("NAND", 1, 2),
            inputs: vec![Sig::Net(1), Sig::Net(3)],
            outputs: vec![nq],
        });
        c.instances.push(Instance {
            name: "f".into(),
            chip: builtin("DFF", 1, 2),
            inputs: vec![Sig::Net(3), Sig::Net(2)],
            outputs: vec![4],
        });
        let nl = flatten(&Library::new(), &c).expect("flatten");
        let mut s = Sim::new(nl, Options::default());
        let b = Logic::bit;
        assert!(s.apply(&[b(false), b(true), b(false)]));
        assert_eq!(s.output(0), b(true), "set");
        assert_eq!(s.output(1), Logic::x(1), "DFF never clocked");
        assert!(s.apply(&[b(true), b(true), b(false)]));
        assert_eq!(s.output(0), b(true), "hold");
        assert!(s.apply(&[b(true), b(true), b(true)]));
        assert_eq!(s.output(1), b(true), "DFF took Q on the edge");
        assert!(s.apply(&[b(true), b(false), b(true)]));
        assert_eq!((s.output(0), s.output(1)), (b(false), b(true)), "reset; no edge");
    }

    /// A shift register: two DFFs on one clock must not race.
    #[test]
    fn same_edge_registers_do_not_race() {
        let mut c = ChipDef::new("S", vec![Pin::new("D", 8), Pin::new("CLK", 1)], vec![Pin::new("Q", 8)]);
        let mid = c.add_net("mid", 8);
        for (name, input, out) in [("f2", mid, 2), ("f1", 0, mid)] {
            c.instances.push(Instance {
                name: name.into(),
                chip: builtin("DFF", 8, 2),
                inputs: vec![Sig::Net(input), Sig::Net(1)],
                outputs: vec![out],
            });
        }
        let nl = flatten(&Library::new(), &c).expect("flatten");
        let mut s = Sim::new(
            nl,
            Options {
                init: Init::Zero,
                seed: 0,
            },
        );
        let k = |v| Logic::known(v, 8);
        for (d, want) in [(1, 0), (2, 1), (3, 2)] {
            s.apply(&[k(d), Logic::bit(false)]);
            s.apply(&[k(d), Logic::bit(true)]);
            assert_eq!(s.output(0).value(8), Some(want));
        }
    }

    #[test]
    fn clock_runs() {
        let mut c = ChipDef::new("C", vec![], vec![Pin::new("CLK", 1)]);
        let mut b = builtin("CLOCK", 1, 0);
        if let ChipRef::Builtin(x) = &mut b {
            x.options.period_ps = Some(1000);
        }
        c.instances.push(Instance {
            name: "clk".into(),
            chip: b,
            inputs: vec![],
            outputs: vec![0],
        });
        let nl = flatten(&Library::new(), &c).expect("flatten");
        let mut s = Sim::new(nl, Options::default());
        assert!(s.output(0).is_low());
        s.run_for(600);
        assert!(s.output(0).is_high());
        s.run_for(500);
        assert!(s.output(0).is_low());
        assert_eq!(s.time_ps(), 1100);
    }
}
