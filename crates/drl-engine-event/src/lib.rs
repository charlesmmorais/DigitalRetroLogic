//! Event-driven engine with delays: the timing reference.
//!
//! Every operation's output changes a delay after its inputs (the rise or
//! fall delay of the part, from `.drl`), as an event in a time-ordered
//! queue. Delays are *inertial*, as in real gates: a pulse shorter than the
//! delay is swallowed. Zero-delay operations change in the same instant, in
//! delta steps.
//!
//! At a clock edge every clocked part takes its inputs as they were just
//! before the edge (as in the compiled engine), and the engine checks
//! their setup and hold times. Bus conflicts are kept with their duration.
//! What each operation and part computes is [`drl_core::behavior`], shared
//! with the compiled engine.
#![forbid(unsafe_code)]

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};

use drl_core::behavior::{self, PartState};
use drl_core::builtins::Delay;
use drl_core::trace::Recorder;
use drl_core::{Logic, NetId, Netlist, Op, PartKind};

/// Most delta steps at one instant before the logic counts as oscillating.
pub const MAX_DELTAS: u32 = 10_000;
/// Most picoseconds `settle` runs before giving up on an oscillation.
pub const SETTLE_LIMIT_PS: u64 = 1_000_000_000;
/// Problems kept for reporting (the counts go on).
pub const MAX_KEPT: usize = 64;

pub use drl_engine_compiled::{Init, Options};

/// A setup or hold violation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Violation {
    /// When it was seen, picoseconds.
    pub time_ps: u64,
    /// The part (hierarchical path).
    pub part: String,
    /// `setup` or `hold`.
    pub kind: &'static str,
    /// Input pin index that changed too close to the edge.
    pub input: usize,
    /// How far from the edge it changed, picoseconds.
    pub margin_ps: u64,
    /// What the part requires, picoseconds.
    pub required_ps: u64,
}

/// A bus conflict with its duration.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConflictSpan {
    /// The net.
    pub net: NetId,
    /// Bits in conflict (when it began).
    pub bits: u64,
    /// Start, picoseconds.
    pub start_ps: u64,
    /// End, picoseconds (`None` while it lasts).
    pub end_ps: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Event {
    time: u64,
    seq: u64,
    net: NetId,
}

/// A running event-driven simulation.
#[derive(Clone, Debug)]
pub struct EventSim {
    nl: Netlist,
    nets: Vec<Logic>,
    changed_at: Vec<u64>,
    states: Vec<PartState>,
    /// Ops reading each net.
    readers: Vec<Vec<u32>>,
    /// Clocked parts whose clock is each net.
    clocks_of: Vec<Vec<u32>>,
    /// Clocked parts with a hold time whose data input is each net.
    holds_of: Vec<Vec<u32>>,
    /// Pending output value of each net: (time, seq, value).
    pending: Vec<Option<(u64, u64, Logic)>>,
    queue: BinaryHeap<Reverse<Event>>,
    seq: u64,
    time: u64,
    timed: Vec<u32>,
    /// The [`Op::Part`] of each combinational part.
    part_op: Vec<Option<u32>>,
    last_edge: Vec<Option<u64>>,
    violations: Vec<Violation>,
    violation_count: u64,
    conflicts: Vec<ConflictSpan>,
    conflict_count: u64,
    open_conflicts: HashMap<NetId, usize>,
    events: u64,
    settled: bool,
    trace: Option<Recorder>,
}

fn get(nets: &[Logic], n: NetId) -> Logic {
    nets.get(n as usize).copied().unwrap_or_default()
}

/// The delay of a change from `old` to `new`: rise if any bit goes up and
/// none down, fall if the reverse, the longer of the two if both.
fn delay_of(d: Delay, old: Logic, new: Logic, width: u32) -> u64 {
    let up = new.ones() & !old.ones() != 0 || (new.unk() & !old.unk() != 0);
    let down = new.zeros(width) & !old.zeros(width) != 0;
    u64::from(match (up, down) {
        (true, false) => d.rise_ps,
        (false, true) => d.fall_ps,
        _ => d.rise_ps.max(d.fall_ps),
    })
}

impl EventSim {
    /// A simulation of `nl` at time 0, powered up as `opts` says, and settled.
    pub fn new(nl: Netlist, opts: Options) -> EventSim {
        let n_nets = nl.nets.len();
        let nets: Vec<Logic> = nl
            .nets
            .iter()
            .map(|n| n.konst.unwrap_or_else(|| opts.init.value(n.width)))
            .collect();
        let states: Vec<PartState> = nl
            .parts
            .iter()
            .map(|p| PartState::new(p, |w| opts.init.value(w)))
            .collect();
        let mut readers = vec![Vec::new(); n_nets];
        for (i, op) in nl.ops.iter().enumerate() {
            nl.reads(op, |n| {
                if let Some(r) = readers.get_mut(n as usize)
                    && r.last() != Some(&(i as u32))
                {
                    r.push(i as u32);
                }
            });
        }
        let mut clocks_of = vec![Vec::new(); n_nets];
        let mut holds_of = vec![Vec::new(); n_nets];
        let mut timed = Vec::new();
        for (pi, p) in nl.parts.iter().enumerate() {
            let clocks = p.kind.clock_inputs();
            for &ci in clocks {
                if let Some(&n) = p.inputs.get(ci)
                    && let Some(c) = clocks_of.get_mut(n as usize)
                    && !c.contains(&(pi as u32))
                {
                    c.push(pi as u32);
                }
            }
            if p.hold_ps > 0 {
                for (k, &n) in p.inputs.iter().enumerate() {
                    if !clocks.contains(&k)
                        && let Some(h) = holds_of.get_mut(n as usize)
                    {
                        h.push(pi as u32);
                    }
                }
            }
            if p.kind == PartKind::Clock || matches!(p.kind, PartKind::Model(_)) {
                timed.push(pi as u32);
            }
        }
        let n_parts = nl.parts.len();
        let mut part_op = vec![None; n_parts];
        for (i, op) in nl.ops.iter().enumerate() {
            if let Op::Part(p) = *op
                && let Some(slot) = part_op.get_mut(p as usize)
            {
                *slot = Some(i as u32);
            }
        }
        let mut sim = EventSim {
            nl,
            nets,
            changed_at: vec![0; n_nets],
            states,
            readers,
            clocks_of,
            holds_of,
            pending: vec![None; n_nets],
            queue: BinaryHeap::new(),
            seq: 0,
            time: 0,
            timed,
            part_op,
            last_edge: vec![None; n_parts],
            violations: Vec::new(),
            violation_count: 0,
            conflicts: Vec::new(),
            conflict_count: 0,
            open_conflicts: HashMap::new(),
            events: 0,
            settled: true,
            trace: None,
        };
        // Everything evaluates once at power-up.
        for i in 0..sim.nl.ops.len() {
            sim.eval_op(i as u32);
        }
        for p in 0..sim.nl.parts.len() {
            sim.part_state_outputs(p as u32);
        }
        sim.settle();
        sim
    }

    /// The netlist.
    pub fn netlist(&self) -> &Netlist {
        &self.nl
    }

    /// Simulated time, picoseconds.
    pub fn time_ps(&self) -> u64 {
        self.time
    }

    /// Events processed so far.
    pub fn events(&self) -> u64 {
        self.events
    }

    /// False if the last run hit an oscillation.
    pub fn settled(&self) -> bool {
        self.settled
    }

    /// Setup and hold violations seen so far.
    pub fn violation_count(&self) -> u64 {
        self.violation_count
    }

    /// The first violations (up to [`MAX_KEPT`]).
    pub fn violations(&self) -> &[Violation] {
        &self.violations
    }

    /// Bus conflicts seen so far.
    pub fn conflict_count(&self) -> u64 {
        self.conflict_count
    }

    /// The first conflicts, with their durations (up to [`MAX_KEPT`]).
    pub fn conflicts(&self) -> &[ConflictSpan] {
        &self.conflicts
    }

    /// Value of a net.
    pub fn net(&self, n: NetId) -> Logic {
        get(&self.nets, n).masked(self.nl.width(n))
    }

    /// Value of a named net.
    pub fn probe(&self, name: &str) -> Option<Logic> {
        self.nl.find(name).map(|n| self.net(n))
    }

    /// Index of a top-level input, by name.
    pub fn input_index(&self, name: &str) -> Option<usize> {
        self.nl
            .inputs
            .iter()
            .position(|(p, _)| p.name.eq_ignore_ascii_case(name))
    }

    /// Index of a top-level output, by name.
    pub fn output_index(&self, name: &str) -> Option<usize> {
        self.nl
            .outputs
            .iter()
            .position(|(p, _)| p.name.eq_ignore_ascii_case(name))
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

    /// Changes top-level input `i` now (takes effect when the engine runs).
    pub fn set_input(&mut self, i: usize, v: Logic) {
        if let Some(&(ref p, n)) = self.nl.inputs.get(i) {
            let v = v.masked(p.width);
            self.schedule(n, v, self.time, false);
        }
    }

    /// Sets inputs (in pin order) and settles.
    pub fn apply(&mut self, inputs: &[Logic]) -> bool {
        for (i, &v) in inputs.iter().enumerate() {
            self.set_input(i, v);
        }
        self.settle()
    }

    /// Starts recording the probes of `rec`.
    pub fn attach_trace(&mut self, mut rec: Recorder) {
        let nets = &self.nets;
        rec.start(self.time, |n| get(nets, n));
        self.trace = Some(rec);
    }

    /// The recording (if any), leaving none attached.
    pub fn take_trace(&mut self) -> Option<Recorder> {
        self.trace.take()
    }

    /// The recording in progress.
    pub fn trace(&self) -> Option<&Recorder> {
        self.trace.as_ref()
    }

    /// The behavioral part at `path` (empty: the first of type `T`).
    pub fn model<T: 'static>(&self, path: &str) -> Option<&T> {
        self.nl.parts.iter().zip(&self.states).find_map(|(p, st)| match st {
            PartState::Model { m, .. } if path.is_empty() || p.path.eq_ignore_ascii_case(path) => {
                m.as_any().downcast_ref::<T>()
            }
            _ => None,
        })
    }

    /// The behavioral part at `path` (empty: the first of type `T`), to change it.
    pub fn model_mut<T: 'static>(&mut self, path: &str) -> Option<&mut T> {
        let EventSim { nl, states, .. } = self;
        nl.parts.iter().zip(states.iter_mut()).find_map(|(p, st)| match st {
            PartState::Model { m, .. } if path.is_empty() || p.path.eq_ignore_ascii_case(path) => {
                m.as_any_mut().downcast_mut::<T>()
            }
            _ => None,
        })
    }

    /// Contents of RAM `path` (empty: the first).
    pub fn memory(&self, path: &str) -> Option<&[Logic]> {
        let i = self.part_index(PartKind::Ram, path)?;
        match self.states.get(i) {
            Some(PartState::Ram { mem, .. }) => Some(mem),
            _ => None,
        }
    }

    /// Writes `words` into RAM `path` from `offset`.
    pub fn load_memory(&mut self, path: &str, offset: usize, words: &[u64]) -> bool {
        let Some(i) = self.part_index(PartKind::Ram, path) else {
            return false;
        };
        let w = self.nl.parts.get(i).map_or(8, |p| p.width);
        let ok = match self.states.get_mut(i) {
            Some(PartState::Ram { mem, .. }) if offset.checked_add(words.len()).is_some_and(|e| e <= mem.len()) => {
                for (slot, &v) in mem.iter_mut().skip(offset).zip(words) {
                    *slot = Logic::known(v, w);
                }
                true
            }
            _ => false,
        };
        // The read side shows the new contents.
        if ok && let Some(op) = self.nl.ops.iter().position(|o| *o == Op::Part(i as u32)) {
            self.eval_op(op as u32);
        }
        ok
    }

    /// What terminal `path` printed (empty: the first).
    pub fn printed(&self, path: &str) -> Option<&[u8]> {
        let i = self.part_index(PartKind::Terminal, path)?;
        match self.states.get(i) {
            Some(PartState::Terminal { printed, .. }) => Some(printed),
            _ => None,
        }
    }

    fn part_index(&self, kind: PartKind, path: &str) -> Option<usize> {
        self.nl
            .parts
            .iter()
            .position(|p| p.kind == kind && (path.is_empty() || p.path.eq_ignore_ascii_case(path)))
    }

    /// Schedules `net` to become `v` at `at`. Inertial: a pending change to
    /// another value is cancelled, and a pulse back to the present value
    /// disappears.
    fn schedule(&mut self, net: NetId, v: Logic, at: u64, inertial: bool) {
        let cur = get(&self.nets, net);
        let Some(slot) = self.pending.get_mut(net as usize) else {
            return;
        };
        if let Some((_, _, pv)) = *slot {
            if pv == v {
                return;
            }
            if inertial || at <= self.time {
                *slot = None;
            }
        }
        if v == cur && slot.is_none() {
            return;
        }
        self.seq += 1;
        *slot = Some((at, self.seq, v));
        self.queue.push(Reverse(Event {
            time: at,
            seq: self.seq,
            net,
        }));
    }

    fn eval_op(&mut self, i: u32) {
        let Some(&op) = self.nl.ops.get(i as usize) else { return };
        let d = self.nl.delays.get(i as usize).copied().unwrap_or_default();
        if let Op::Part(p) = op {
            let (Some(part), Some(st)) = (self.nl.parts.get(p as usize), self.states.get_mut(p as usize)) else {
                return;
            };
            let ins: Vec<Logic> = part.inputs.iter().map(|&n| get(&self.nets, n)).collect();
            let outs = behavior::eval_part(part, st, &ins);
            let targets = part.outputs.clone();
            for (n, v) in targets.into_iter().zip(outs) {
                self.drive(n, v, d);
            }
            return;
        }
        let nets = &self.nets;
        let Some((out, v, clash)) = behavior::eval_op(&self.nl, &op, |n| get(nets, n)) else {
            return;
        };
        self.note_conflict(out, clash);
        self.drive(out, v, d);
    }

    fn drive(&mut self, n: NetId, v: Logic, d: Delay) {
        let w = self.nl.width(n);
        let v = v.masked(w);
        let at = self.time + delay_of(d, get(&self.nets, n), v, w);
        self.schedule(n, v, at, true);
    }

    fn note_conflict(&mut self, net: NetId, clash: u64) {
        match (clash != 0, self.open_conflicts.get(&net).copied()) {
            (true, None) => {
                self.conflict_count += 1;
                if self.conflicts.len() < MAX_KEPT {
                    self.open_conflicts.insert(net, self.conflicts.len());
                    self.conflicts.push(ConflictSpan {
                        net,
                        bits: clash,
                        start_ps: self.time,
                        end_ps: None,
                    });
                } else {
                    self.open_conflicts.insert(net, usize::MAX);
                }
            }
            (false, Some(k)) => {
                self.open_conflicts.remove(&net);
                if let Some(c) = self.conflicts.get_mut(k) {
                    c.end_ps = Some(self.time);
                }
            }
            _ => {}
        }
    }

    fn part_state_outputs(&mut self, p: u32) {
        let (Some(part), Some(st)) = (self.nl.parts.get(p as usize), self.states.get_mut(p as usize)) else {
            return;
        };
        let ins: Vec<Logic> = part.inputs.iter().map(|&n| get(&self.nets, n)).collect();
        if let Some(outs) = behavior::state_outputs(part, st, &ins) {
            let (targets, d) = (part.outputs.clone(), part.delay);
            for (n, v) in targets.into_iter().zip(outs) {
                self.drive(n, v, d);
            }
        }
    }

    fn violation(&mut self, v: Violation) {
        self.violation_count += 1;
        if self.violations.len() < MAX_KEPT {
            self.violations.push(v);
        }
    }

    /// Processes every event at the earliest pending time (all its delta
    /// steps). Returns false if it oscillated.
    fn step_instant(&mut self) -> bool {
        let Some(&Reverse(first)) = self.queue.peek() else {
            return true;
        };
        self.time = self.time.max(first.time);
        let now = self.time;
        for _ in 0..MAX_DELTAS {
            // Apply every event due now.
            let mut changed: Vec<(NetId, Logic)> = Vec::new();
            while let Some(&Reverse(e)) = self.queue.peek() {
                if e.time > now {
                    break;
                }
                self.queue.pop();
                let Some(slot) = self.pending.get_mut(e.net as usize) else {
                    continue;
                };
                match *slot {
                    Some((_, seq, v)) if seq == e.seq => {
                        *slot = None;
                        let old = get(&self.nets, e.net);
                        if old != v {
                            if let Some(n) = self.nets.get_mut(e.net as usize) {
                                *n = v;
                            }
                            if let Some(t) = self.changed_at.get_mut(e.net as usize) {
                                *t = now;
                            }
                            changed.push((e.net, old));
                            self.events += 1;
                            if let Some(rec) = self.trace.as_mut() {
                                rec.record(now, e.net, v);
                            }
                        }
                    }
                    _ => {}
                }
            }
            if changed.is_empty() {
                return true;
            }
            // Hold checks: data changed too soon after a clock edge.
            for &(n, _) in &changed {
                let parts = self.holds_of.get(n as usize).cloned().unwrap_or_default();
                for p in parts {
                    let Some(part) = self.nl.parts.get(p as usize) else {
                        continue;
                    };
                    let held = part.kind == PartKind::DffSr
                        && !part
                            .inputs
                            .get(2..4)
                            .is_some_and(|pc| pc.iter().all(|&n| get(&self.nets, n).is_high()));
                    if let Some(edge) = self.last_edge.get(p as usize).copied().flatten()
                        && now - edge < u64::from(part.hold_ps)
                        && !held
                    {
                        let input = part.inputs.iter().position(|&x| x == n).unwrap_or(0);
                        let v = Violation {
                            time_ps: now,
                            part: part.path.clone(),
                            kind: "hold",
                            input,
                            margin_ps: now - edge,
                            required_ps: u64::from(part.hold_ps),
                        };
                        self.violation(v);
                    }
                }
            }
            // Clock edges: sample inputs as they were before this step.
            let old: HashMap<NetId, Logic> = changed.iter().copied().collect();
            let mut clocked: Vec<u32> = changed
                .iter()
                .flat_map(|&(n, _)| self.clocks_of.get(n as usize).cloned().unwrap_or_default())
                .collect();
            clocked.sort_unstable();
            clocked.dedup();
            let mut fired = Vec::new();
            for p in clocked {
                let (Some(part), Some(st)) = (self.nl.parts.get(p as usize), self.states.get_mut(p as usize)) else {
                    continue;
                };
                let now_ins: Vec<Logic> = part.inputs.iter().map(|&n| get(&self.nets, n)).collect();
                let edges = behavior::detect_edges(part, st, &now_ins);
                if edges.is_empty() {
                    continue;
                }
                let before: Vec<Logic> = part
                    .inputs
                    .iter()
                    .map(|&n| old.get(&n).copied().unwrap_or_else(|| get(&self.nets, n)))
                    .collect();
                fired.push((p, edges, before));
            }
            for (p, edges, before) in fired {
                if let Some(part) = self.nl.parts.get(p as usize) {
                    // Setup: data must have been still since `setup` before the
                    // edge. A flip-flop held by its preset or clear ignores the
                    // clock, so there is nothing to check.
                    let held = part.kind == PartKind::DffSr
                        && !(before.get(2).is_some_and(|v| v.is_high()) && before.get(3).is_some_and(|v| v.is_high()));
                    if part.setup_ps > 0 && !held && edges.iter().any(|&(_, rising)| rising) {
                        let clocks = part.kind.clock_inputs();
                        let mut bad = Vec::new();
                        for (k, &n) in part.inputs.iter().enumerate() {
                            if clocks.contains(&k) {
                                continue;
                            }
                            let since = now - self.changed_at.get(n as usize).copied().unwrap_or(0);
                            let changed_now = old.contains_key(&n);
                            let since = if changed_now { 0 } else { since };
                            if since < u64::from(part.setup_ps)
                                && (self.changed_at.get(n as usize) != Some(&0) || changed_now)
                            {
                                bad.push(Violation {
                                    time_ps: now,
                                    part: part.path.clone(),
                                    kind: "setup",
                                    input: k,
                                    margin_ps: since,
                                    required_ps: u64::from(part.setup_ps),
                                });
                            }
                        }
                        for v in bad {
                            self.violation(v);
                        }
                    }
                }
                if let Some(e) = self.last_edge.get_mut(p as usize) {
                    *e = Some(now);
                }
                if let (Some(part), Some(st)) = (self.nl.parts.get(p as usize), self.states.get_mut(p as usize)) {
                    behavior::commit_edges(part, st, &edges, &before);
                }
                match self.part_op.get(p as usize).copied().flatten() {
                    Some(op) => self.eval_op(op),
                    None => self.part_state_outputs(p),
                }
            }
            // Everything reading a changed net evaluates again.
            let mut ops: Vec<u32> = changed
                .iter()
                .flat_map(|&(n, _)| self.readers.get(n as usize).cloned().unwrap_or_default())
                .collect();
            ops.sort_unstable();
            ops.dedup();
            for i in ops {
                self.eval_op(i);
            }
            // Sequential models whose (non-clock) inputs changed may change outputs.
            for &(n, _) in &changed {
                let parts = self.clocks_of.get(n as usize).cloned().unwrap_or_default();
                for p in parts {
                    self.part_state_outputs(p);
                }
            }
        }
        false
    }

    /// Runs until no change is pending (timed sources such as clocks do not
    /// advance). Returns false on an oscillation.
    pub fn settle(&mut self) -> bool {
        let start = self.time;
        let mut ok = true;
        while let Some(&Reverse(e)) = self.queue.peek() {
            if e.time.saturating_sub(start) > SETTLE_LIMIT_PS {
                ok = false;
                break;
            }
            ok &= self.step_instant();
            if !ok {
                break;
            }
        }
        self.settled = ok;
        ok
    }

    /// Runs for `ps` picoseconds, with clocks and oscillators.
    pub fn run_for(&mut self, ps: u64) -> bool {
        let end = self.time.saturating_add(ps);
        let mut ok = true;
        loop {
            let next_event = self.queue.peek().map(|Reverse(e)| e.time);
            let next_timed = self
                .timed
                .iter()
                .filter_map(|&c| self.states.get(c as usize).and_then(PartState::next_time))
                .min();
            let next = match (next_event, next_timed) {
                (Some(a), Some(b)) => a.min(b),
                (a, b) => match a.or(b) {
                    Some(t) => t,
                    None => break,
                },
            };
            if next > end {
                break;
            }
            if next_timed == Some(next) && next_event.is_none_or(|e| e >= next) {
                self.time = next;
                let timed = self.timed.clone();
                for c in timed {
                    let due = self.states.get(c as usize).and_then(PartState::next_time) == Some(next);
                    if due {
                        if let (Some(p), Some(st)) = (self.nl.parts.get(c as usize), self.states.get_mut(c as usize)) {
                            st.advance(p, next);
                        }
                        match self.part_op.get(c as usize).copied().flatten() {
                            Some(op) => self.eval_op(op),
                            None => self.part_state_outputs(c),
                        }
                    }
                }
            }
            ok &= self.step_instant();
            if !ok {
                break;
            }
        }
        self.time = self.time.max(end);
        self.settled = ok;
        ok
    }
}

#[cfg(test)]
#[allow(clippy::panic)]
mod tests {
    use super::*;
    use drl_core::{Library, flatten};
    use drl_format::{Dialect, compile};

    fn sim(src: &str, top: &str) -> EventSim {
        let mut lib = Library::new();
        for c in compile(src, &lib, Dialect::Drl).unwrap_or_else(|e| panic!("{e:?}")) {
            lib.insert(c);
        }
        let nl = flatten(&lib, lib.get(top).expect("top")).expect("flatten");
        EventSim::new(nl, Options::default())
    }

    #[test]
    fn delays_add_up_along_a_chain() {
        let mut s = sim(
            "chip C\n in A\n out Y\n delay rise 9ns fall 10ns\n Y = NOT(NOT(NOT(A)))\nend",
            "C",
        );
        s.set_input(0, Logic::bit(false));
        s.settle();
        assert!(s.output(0).is_high());
        let t0 = s.time_ps();
        s.set_input(0, Logic::bit(true));
        s.settle();
        assert!(s.output(0).is_low());
        // A rises: NOT falls (10), NOT rises (9), NOT falls (10).
        assert_eq!(s.time_ps() - t0, 29_000);
    }

    #[test]
    fn short_pulses_are_swallowed() {
        let mut s = sim("chip P\n in A\n out Y\n Y = BUF(A) with delay=10ns\nend", "P");
        s.set_input(0, Logic::bit(false));
        s.settle();
        // A 5 ns pulse through a 10 ns buffer disappears.
        let before = s.events();
        s.set_input(0, Logic::bit(true));
        s.run_for(5_000);
        s.set_input(0, Logic::bit(false));
        s.settle();
        assert!(s.output(0).is_low());
        assert_eq!(s.events() - before, 2, "only the input changed (twice)");
        // A 15 ns pulse gets through.
        s.set_input(0, Logic::bit(true));
        s.run_for(15_000);
        assert!(s.output(0).is_high());
    }

    #[test]
    fn a_glitch_from_unequal_paths() {
        // Y = A AND NOT(A): zero logically, but the inverter's delay lets a
        // pulse through when A rises.
        let mut s = sim(
            "chip G\n in A\n out Y\n n = NOT(A) with delay=10ns\n Y = AND(A, n) with delay=2ns\nend",
            "G",
        );
        s.set_input(0, Logic::bit(false));
        s.settle();
        let rec = Recorder::new(s.netlist(), &["Y"], 100).expect("probe");
        s.attach_trace(rec);
        s.set_input(0, Logic::bit(true));
        s.settle();
        let changes: Vec<_> = s.trace().expect("trace").changes().map(|c| c.value).collect();
        assert_eq!(changes, vec![Logic::bit(true), Logic::bit(false)], "a 10 ns glitch");
        assert!(s.output(0).is_low());
    }

    #[test]
    fn setup_and_hold_are_checked() {
        let src = "chip F\n in D, CLK\n out Q\n Q = DFF(D, CLK) with delay=12ns, setup=20ns, hold=5ns\nend";
        let mut s = sim(src, "F");
        let b = Logic::bit;
        s.apply(&[b(false), b(false)]);
        s.run_for(100_000);
        // D changes 50 ns before the edge: fine.
        s.set_input(0, b(true));
        s.run_for(50_000);
        s.set_input(1, b(true));
        s.run_for(50_000);
        assert!(s.output(0).is_high());
        assert_eq!(s.violation_count(), 0);
        s.set_input(1, b(false));
        s.run_for(50_000);
        // D changes 10 ns before the edge: setup violation.
        s.set_input(0, b(false));
        s.run_for(10_000);
        s.set_input(1, b(true));
        // ...and 2 ns after it: hold violation.
        s.run_for(2_000);
        s.set_input(0, b(true));
        s.run_for(50_000);
        let kinds: Vec<&str> = s.violations().iter().map(|v| v.kind).collect();
        assert_eq!(kinds, vec!["setup", "hold"], "{:?}", s.violations());
        assert_eq!(s.violations()[0].margin_ps, 10_000);
    }

    #[test]
    fn conflicts_have_durations() {
        let src = "chip B\n in A, B, EA, EB\n out Y\n wire TRISTATE(A, EA) -> Y\n wire TRISTATE(B, EB) -> Y\nend";
        let mut s = sim(src, "B");
        let b = Logic::bit;
        s.apply(&[b(true), b(false), b(true), b(false)]);
        s.run_for(10_000);
        s.set_input(3, b(true));
        s.run_for(30_000);
        s.set_input(2, b(false));
        s.run_for(10_000);
        assert_eq!(s.conflict_count(), 1);
        let c = &s.conflicts()[0];
        assert_eq!(c.end_ps.map(|e| e - c.start_ps), Some(30_000));
    }
}
