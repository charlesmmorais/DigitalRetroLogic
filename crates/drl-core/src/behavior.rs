//! What every operation and part does, shared by the engines: they differ
//! in *when* they call these functions (in dependency order, or as events
//! fall due), not in what the logic computes.

use std::collections::VecDeque;

use crate::builtins::{GateKind, MAX_ADDR_BITS};
use crate::logic::{Logic, Strength, mask, resolve};
use crate::model::Model;
use crate::netlist::{NetId, Netlist, Op, Part, PartKind};

/// Most bytes a terminal keeps of what it printed.
pub const MAX_TRANSCRIPT: usize = 1 << 16;
/// Most keys a terminal queues.
pub const MAX_KEYS: usize = 256;

/// The state of one part.
#[derive(Clone, Debug)]
pub enum PartState {
    /// `DFF` and `REG`: the stored value and the clock seen last.
    Reg {
        /// Stored value.
        q: Logic,
        /// Clock seen last.
        last: Logic,
    },
    /// `LATCH`.
    Latch {
        /// Stored value.
        q: Logic,
    },
    /// `RAM`.
    Ram {
        /// Words.
        mem: Vec<Logic>,
        /// Clock seen last.
        last: Logic,
    },
    /// `ROM` (contents are in the part).
    Rom,
    /// `CLOCK`.
    Clock {
        /// Output level.
        high: bool,
        /// Time of the next edge, picoseconds.
        next_edge: u64,
    },
    /// `TERMINAL`.
    Terminal {
        /// Typed keys not read yet.
        keys: VecDeque<u8>,
        /// What it printed.
        printed: Vec<u8>,
        /// Clock seen last.
        last: Logic,
    },
    /// A behavioral part.
    Model {
        /// The model.
        m: Box<dyn Model>,
        /// Last value of each clock input.
        last: Vec<Logic>,
    },
}

impl PartState {
    /// A part at power-up; `start(width)` is the value of unset state.
    pub fn new(p: &Part, start: impl Fn(u32) -> Logic) -> PartState {
        let w = p.width;
        match p.kind {
            PartKind::Dff | PartKind::Reg | PartKind::DffSr => PartState::Reg {
                q: start(w),
                last: Logic::x(1),
            },
            PartKind::Latch => PartState::Latch { q: start(w) },
            PartKind::Ram => PartState::Ram {
                mem: vec![start(w); 1usize << p.addr.min(MAX_ADDR_BITS)],
                last: Logic::x(1),
            },
            PartKind::Rom => PartState::Rom,
            PartKind::Clock => PartState::Clock {
                high: false,
                next_edge: p.period_ps / 2,
            },
            PartKind::Terminal => PartState::Terminal {
                keys: VecDeque::new(),
                printed: Vec::new(),
                last: Logic::x(1),
            },
            PartKind::Model(spec) => PartState::Model {
                m: (spec.make)(),
                last: vec![Logic::x(1); spec.clocks.len()],
            },
        }
    }

    /// For timed parts (CLOCK, oscillator models): when they next change.
    pub fn next_time(&self) -> Option<u64> {
        match self {
            PartState::Clock { next_edge, .. } => Some(*next_edge),
            PartState::Model { m, .. } => m.next_time(),
            _ => None,
        }
    }

    /// Time reached `now`: a timed part due now takes its step.
    pub fn advance(&mut self, p: &Part, now: u64) {
        match self {
            PartState::Clock { high, next_edge } if *next_edge == now => {
                let period = p.period_ps.max(2);
                *high = !*high;
                // The high half gets the odd picosecond of an odd period.
                *next_edge += if *high { period - period / 2 } else { period / 2 };
            }
            PartState::Model { m, .. } if m.next_time() == Some(now) => m.advance(now),
            _ => {}
        }
    }
}

/// Evaluates an operation other than [`Op::Part`]: its output net, the new
/// value, and the bits where strong drivers clashed (for [`Op::Resolve`]).
pub fn eval_op(nl: &Netlist, op: &Op, get: impl Fn(NetId) -> Logic) -> Option<(NetId, Logic, u64)> {
    let w = |n: NetId| nl.width(n);
    Some(match *op {
        Op::Gate { kind, args, out } => {
            let width = w(out);
            let mut it = nl.span(args).iter().map(|&n| get(n).as_input());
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
            (out, v, 0)
        }
        Op::Mux { sel, a, b, out } => (out, Logic::select(get(sel), get(a), get(b), w(out)), 0),
        Op::Tristate { a, en, out } => {
            let width = w(out);
            let e = get(en);
            let v = if e.is_high() {
                get(a).as_input().masked(width)
            } else if e.is_low() {
                Logic::z(width)
            } else {
                Logic::x(width)
            };
            (out, v, 0)
        }
        Op::OpenCollector { a, out } => {
            let width = w(out);
            let x = get(a);
            (out, Logic::from_planes(0, mask(width) & !x.zeros(width), x.ones()), 0)
        }
        Op::Slice { src, lo, out } => (out, get(src).slice(lo, w(out)), 0),
        Op::Concat { args, out } => {
            let mut top = w(out);
            let mut v = Logic::ZERO;
            for &n in nl.span(args) {
                let pw = w(n);
                top = top.saturating_sub(pw);
                v = v.with_slice(top, pw, get(n));
            }
            (out, v, 0)
        }
        Op::Resolve { args, out } => {
            let drivers = nl.span(args).iter().map(|&n| {
                let s = nl.nets.get(n as usize).map_or(Strength::Strong, |x| x.strength);
                (get(n), s)
            });
            let (v, clash) = resolve(drivers, w(out));
            (out, v, clash)
        }
        Op::Part(_) => return None,
    })
}

/// The combinational side of a part ([`Op::Part`]): its outputs, in pin
/// order, from its inputs and state.
pub fn eval_part(p: &Part, st: &mut PartState, ins: &[Logic]) -> Vec<Logic> {
    let input = |k: usize| ins.get(k).copied().unwrap_or_else(|| Logic::x(1));
    let width = p.width;
    match (p.kind, st) {
        (PartKind::Latch, PartState::Latch { q }) => {
            let (d, en) = (input(0).as_input().masked(width), input(1));
            if en.is_high() {
                *q = d;
            } else if !en.is_low() {
                *q = q.merge(d, width);
            }
            vec![*q]
        }
        (PartKind::Ram, PartState::Ram { mem, .. }) => vec![match input(0).value(p.addr) {
            Some(a) => mem.get(a as usize).copied().unwrap_or_else(|| Logic::x(width)),
            None => Logic::x(width),
        }],
        (PartKind::DffSr, PartState::Reg { q, .. }) => {
            let (pre, clr) = (input(2), input(3));
            if pre.is_low() && clr.is_low() {
                // Both asynchronous inputs active: Q and QN both high.
                let ones = Logic::known(u64::MAX, width);
                return vec![ones, ones];
            }
            if clr.is_low() {
                *q = Logic::ZERO;
            } else if pre.is_low() {
                *q = Logic::known(u64::MAX, width);
            } else if !clr.is_high() || !pre.is_high() {
                *q = Logic::x(width);
            }
            vec![*q, q.not(width)]
        }
        (PartKind::Rom, _) => vec![match input(0).value(p.addr) {
            Some(a) => Logic::known(p.data.get(a as usize).copied().unwrap_or(0), width),
            None => Logic::x(width),
        }],
        (PartKind::Model(_), PartState::Model { m, .. }) => {
            let mut outs = vec![Logic::z(1); p.outputs.len()];
            m.eval(ins, &mut outs);
            outs
        }
        _ => Vec::new(),
    }
}

/// Outputs that come from state (registers, clocks, terminals, sequential
/// models), in pin order; `None` for parts whose outputs follow their inputs.
pub fn state_outputs(p: &Part, st: &mut PartState, ins: &[Logic]) -> Option<Vec<Logic>> {
    match st {
        PartState::Reg { .. } if p.kind == PartKind::DffSr => None,
        PartState::Reg { q, .. } => Some(vec![*q]),
        PartState::Clock { high, .. } => Some(vec![Logic::bit(*high)]),
        PartState::Terminal { keys, .. } => Some(vec![
            Logic::known(u64::from(keys.front().copied().unwrap_or(0)), 8),
            Logic::bit(!keys.is_empty()),
        ]),
        PartState::Model { m, .. } if !p.kind.is_combinational() => {
            let mut outs = vec![Logic::z(1); p.outputs.len()];
            m.eval(ins, &mut outs);
            Some(outs)
        }
        _ => None,
    }
}

/// Compares the part's clock inputs with the values it saw last (and
/// remembers them): which clocks changed, and whether they rose. Built-in
/// parts act only on rising edges; models on both.
pub fn detect_edges(p: &Part, st: &mut PartState, ins: &[Logic]) -> Vec<(usize, bool)> {
    let clocks = p.kind.clock_inputs();
    let lasts: &mut [Logic] = match st {
        PartState::Reg { last, .. } | PartState::Ram { last, .. } | PartState::Terminal { last, .. } => {
            std::slice::from_mut(last)
        }
        PartState::Model { last, .. } => last,
        _ => return Vec::new(),
    };
    let both = matches!(p.kind, PartKind::Model(_));
    let mut edges = Vec::new();
    for (k, (&ci, prev)) in clocks.iter().zip(lasts.iter_mut()).enumerate() {
        let now = ins.get(ci).copied().unwrap_or_else(|| Logic::x(1)).masked(1);
        if prev.is_low() && now.is_high() {
            edges.push((k, true));
        } else if both && prev.is_high() && now.is_low() {
            edges.push((k, false));
        }
        *prev = now;
    }
    edges
}

/// Applies clock edges found by [`detect_edges`], with the inputs sampled
/// just before them.
pub fn commit_edges(p: &Part, st: &mut PartState, edges: &[(usize, bool)], at_edge: &[Logic]) {
    let w = p.width;
    let at = |k: usize| at_edge.get(k).copied().unwrap_or_else(|| Logic::x(1));
    match (p.kind, st) {
        (PartKind::Model(_), PartState::Model { m, .. }) => {
            for &(k, rising) in edges {
                m.clock(k, rising, at_edge);
            }
        }
        _ if edges.is_empty() => {}
        (PartKind::Dff, PartState::Reg { q, .. }) => *q = at(0).as_input().masked(w),
        (PartKind::DffSr, PartState::Reg { q, .. }) => {
            // The clock acts only while preset and clear are inactive.
            if at(2).is_high() && at(3).is_high() {
                *q = at(0).as_input().masked(w);
            }
        }
        (PartKind::Reg, PartState::Reg { q, .. }) => {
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
        (PartKind::Ram, PartState::Ram { mem, .. }) => {
            let (addr, data, write, reset) = (at(0), at(1).as_input().masked(w), at(2), at(3));
            if reset.is_high() {
                mem.iter_mut().for_each(|m| *m = Logic::ZERO);
            } else if !write.is_low() {
                match addr.value(p.addr) {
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
        (PartKind::Terminal, PartState::Terminal { keys, printed, .. }) => {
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
