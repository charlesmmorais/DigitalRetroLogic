//! Switch-level engine: transistors as switches between nodes.
//!
//! This is the algorithm of the Visual 6502 simulator and of perfect6502:
//! an NMOS chip is a set of nodes (wires) and of enhancement transistors,
//! each a switch between two nodes that is on while its gate node is high.
//! Some nodes have a pull-up (a depletion load). When an input changes,
//! the nodes it may affect are grouped with every node they reach through
//! transistors that are on; each group takes one value:
//!
//! 1. 0 if it reaches ground, else 1 if it reaches the supply;
//! 2. else 0 if a node of it is pulled down from outside (an input pin);
//! 3. else 1 if a node of it has a pull-up;
//! 4. else 1 if a node of it was high (the charge it holds), else 0.
//!
//! Nodes whose value changes switch the transistors they gate, and the
//! groups of those transistors' ends are worked out again, until nothing
//! changes. [`visual6502`] loads the 6502 netlist of the Visual 6502
//! project and runs it as a CPU.
#![forbid(unsafe_code)]

pub mod visual6502;

/// A node number.
pub type Node = u32;

/// A transistor: a switch between `c1` and `c2` that `gate` turns on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Transistor {
    /// Gate node.
    pub gate: Node,
    /// One end.
    pub c1: Node,
    /// The other end.
    pub c2: Node,
}

/// What a group of connected nodes contains, weakest first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Contains {
    Nothing,
    High,
    Pullup,
    Pulldown,
    Vcc,
    Vss,
}

/// A chip at switch level.
#[derive(Clone, Debug)]
pub struct SwitchSim {
    vss: Node,
    vcc: Node,
    value: Vec<bool>,
    pullup: Vec<bool>,
    pulldown: Vec<bool>,
    trans: Vec<Transistor>,
    on: Vec<bool>,
    /// Transistors gated by each node.
    gates: Vec<Vec<u32>>,
    /// Transistors with an end at each node.
    ends: Vec<Vec<u32>>,
    // Work lists.
    group: Vec<Node>,
    in_group: Vec<bool>,
    queued: Vec<bool>,
    /// Node recomputations so far (a measure of work).
    pub work: u64,
}

/// Most rounds of recomputation for one change before giving up (an
/// oscillation).
const MAX_ROUNDS: usize = 100;

impl SwitchSim {
    /// A chip of `nodes` nodes, ground `vss` and supply `vcc`, with pull-ups
    /// on the nodes `pullups` marks and the transistors `trans`. Every node
    /// starts low and every transistor off.
    ///
    /// # Errors
    /// A node number out of range.
    pub fn new(
        nodes: usize,
        vss: Node,
        vcc: Node,
        pullups: &[bool],
        trans: Vec<Transistor>,
    ) -> Result<SwitchSim, String> {
        let n = nodes;
        let ok = |x: Node| (x as usize) < n;
        if !ok(vss) || !ok(vcc) {
            return Err("ground or supply node out of range".into());
        }
        let mut gates = vec![Vec::new(); n];
        let mut ends = vec![Vec::new(); n];
        for (i, t) in trans.iter().enumerate() {
            if !ok(t.gate) || !ok(t.c1) || !ok(t.c2) {
                return Err(format!("transistor {i} has a node out of range"));
            }
            gates[t.gate as usize].push(i as u32);
            ends[t.c1 as usize].push(i as u32);
            if t.c2 != t.c1 {
                ends[t.c2 as usize].push(i as u32);
            }
        }
        let mut pullup = pullups.to_vec();
        pullup.resize(n, false);
        Ok(SwitchSim {
            vss,
            vcc,
            value: vec![false; n],
            pullup,
            pulldown: vec![false; n],
            on: vec![false; trans.len()],
            trans,
            gates,
            ends,
            group: Vec::new(),
            in_group: vec![false; n],
            queued: vec![false; n],
            work: 0,
        })
    }

    /// Number of nodes.
    pub fn nodes(&self) -> usize {
        self.value.len()
    }

    /// Number of transistors.
    pub fn transistors(&self) -> usize {
        self.trans.len()
    }

    /// The value of a node.
    pub fn is_high(&self, n: Node) -> bool {
        self.value.get(n as usize).copied().unwrap_or(false)
    }

    /// Drives a node from outside (an input pin) high or low, and settles.
    pub fn set(&mut self, n: Node, high: bool) {
        let i = n as usize;
        if i >= self.value.len() {
            return;
        }
        self.pullup[i] = high;
        self.pulldown[i] = !high;
        self.recalc(vec![n]);
    }

    /// Drives several nodes, then settles once.
    pub fn set_many(&mut self, nodes: &[(Node, bool)]) {
        let mut list = Vec::new();
        for &(n, high) in nodes {
            let i = n as usize;
            if i < self.value.len() {
                self.pullup[i] = high;
                self.pulldown[i] = !high;
                list.push(n);
            }
        }
        self.recalc(list);
    }

    /// Works every node out again (after power-up).
    pub fn settle_all(&mut self) {
        let all: Vec<Node> = (0..self.value.len() as Node).collect();
        self.recalc(all);
    }

    /// Recomputes the groups of the nodes in `list` until nothing changes.
    /// Returns false if it had to give up (the nodes oscillate).
    pub fn recalc(&mut self, mut list: Vec<Node>) -> bool {
        let mut next: Vec<Node> = Vec::new();
        for _ in 0..MAX_ROUNDS {
            if list.is_empty() {
                return true;
            }
            for &n in &list {
                let i = n as usize;
                if n == self.vss || n == self.vcc || self.in_group[i] {
                    continue;
                }
                self.recalc_group(n, &mut next);
            }
            // Clear the marks of this round; `next` holds each node once.
            for &n in &next {
                self.queued[n as usize] = false;
            }
            for n in std::mem::take(&mut self.group) {
                self.in_group[n as usize] = false;
            }
            list = std::mem::take(&mut next);
        }
        list.is_empty()
    }

    /// Works out the group of node `n`; changed nodes switch their
    /// transistors, whose ends go to `next`.
    fn recalc_group(&mut self, n: Node, next: &mut Vec<Node>) {
        let start = self.group.len();
        let mut contains = Contains::Nothing;
        let mut stack = vec![n];
        self.in_group[n as usize] = true;
        self.group.push(n);
        while let Some(x) = stack.pop() {
            let i = x as usize;
            self.work += 1;
            if self.pulldown[i] && contains < Contains::Pulldown {
                contains = Contains::Pulldown;
            }
            if self.pullup[i] && contains < Contains::Pullup {
                contains = Contains::Pullup;
            }
            if self.value[i] && contains < Contains::High {
                contains = Contains::High;
            }
            for k in 0..self.ends[i].len() {
                let t = self.ends[i][k] as usize;
                if !self.on[t] {
                    continue;
                }
                let tr = self.trans[t];
                let other = if tr.c1 == x { tr.c2 } else { tr.c1 };
                if other == self.vss {
                    contains = Contains::Vss;
                    continue;
                }
                if other == self.vcc {
                    if contains < Contains::Vcc {
                        contains = Contains::Vcc;
                    }
                    continue;
                }
                let o = other as usize;
                if !self.in_group[o] {
                    self.in_group[o] = true;
                    self.group.push(other);
                    stack.push(other);
                }
            }
        }
        let high = matches!(contains, Contains::Vcc | Contains::Pullup | Contains::High);
        for g in start..self.group.len() {
            let x = self.group[g];
            let i = x as usize;
            if self.value[i] == high {
                continue;
            }
            self.value[i] = high;
            for k in 0..self.gates[i].len() {
                let t = self.gates[i][k] as usize;
                self.on[t] = high;
                let tr = self.trans[t];
                for e in [tr.c1, tr.c2] {
                    if e != self.vss && e != self.vcc && !self.queued[e as usize] {
                        self.queued[e as usize] = true;
                        next.push(e);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An NMOS inverter: a pull-up on the output, a transistor to ground.
    #[test]
    fn nmos_inverter_and_nand() {
        // Nodes: 0 vss, 1 vcc, 2 in A, 3 in B, 4 NOT A, 5 NAND out, 6 mid.
        let mut pull = vec![false; 7];
        pull[4] = true;
        pull[5] = true;
        let t = vec![
            Transistor { gate: 2, c1: 4, c2: 0 },
            // NAND: two transistors in series to ground.
            Transistor { gate: 2, c1: 5, c2: 6 },
            Transistor { gate: 3, c1: 6, c2: 0 },
        ];
        let mut s = SwitchSim::new(7, 0, 1, &pull, t).expect("netlist");
        s.settle_all();
        for (a, b) in [(false, false), (false, true), (true, false), (true, true)] {
            s.set_many(&[(2, a), (3, b)]);
            assert_eq!(s.is_high(4), !a);
            assert_eq!(s.is_high(5), !(a && b), "NAND {a} {b}");
        }
    }

    /// A node cut off from everything keeps its charge (dynamic storage).
    #[test]
    fn charge_is_kept() {
        // 2 = pass gate control, 3 = data in, 4 = storage node.
        let t = vec![Transistor { gate: 2, c1: 3, c2: 4 }];
        let mut s = SwitchSim::new(5, 0, 1, &[], t).expect("netlist");
        s.set_many(&[(2, true), (3, true)]);
        assert!(s.is_high(4));
        s.set(2, false);
        s.set(3, false);
        assert!(s.is_high(4), "the stored 1 stays");
    }
}
