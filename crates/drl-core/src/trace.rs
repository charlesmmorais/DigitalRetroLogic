//! Logic analyzer: probes on nets, a trigger, and a window of changes
//! around it, written as VCD (GTKWave, Surfer).
//!
//! Engines call [`Recorder::record`] whenever a probed net changes. Before
//! the trigger fires, only the last `pre` changes are kept; after it, the
//! changes of the next `post_ps` picoseconds (up to a limit).

use std::collections::VecDeque;
use std::fmt::Write as _;

use crate::logic::{Bit, Logic};
use crate::netlist::{NetId, Netlist};

/// Most changes one recording keeps.
pub const MAX_CHANGES: usize = 1 << 20;

/// A probed net.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Probe {
    /// Name shown in the waveform.
    pub name: String,
    /// The net.
    pub net: NetId,
    /// Its width.
    pub width: u32,
}

/// When the trigger fires.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Condition {
    /// A 1-bit probe goes from 0 to 1.
    Rising,
    /// A 1-bit probe goes from 1 to 0.
    Falling,
    /// The probe takes this value.
    Equals(u64),
    /// The probe changes at all.
    Changes,
}

/// A trigger on one probe.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Trigger {
    /// Index into the probes.
    pub probe: usize,
    /// Condition.
    pub condition: Condition,
}

/// One recorded change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Change {
    /// Time, picoseconds.
    pub time_ps: u64,
    /// Index into the probes.
    pub probe: usize,
    /// New value.
    pub value: Logic,
}

/// A recording in progress (or finished).
#[derive(Clone, Debug)]
pub struct Recorder {
    probes: Vec<Probe>,
    watched: Vec<Vec<usize>>,
    current: Vec<Logic>,
    base: Vec<Logic>,
    base_time: u64,
    changes: VecDeque<Change>,
    trigger: Option<Trigger>,
    pre: usize,
    post_ps: u64,
    limit: usize,
    triggered_at: Option<u64>,
    full: bool,
}

impl Recorder {
    /// Probes the named nets of `nl` (a name may also be a top-level input
    /// or output pin). Records everything from the start, up to `limit`
    /// changes.
    ///
    /// # Errors
    /// The first name that is not a net.
    pub fn new(nl: &Netlist, names: &[&str], limit: usize) -> Result<Recorder, String> {
        let mut probes = Vec::new();
        for &n in names {
            let net = nl
                .find(n)
                .or_else(|| {
                    nl.inputs
                        .iter()
                        .chain(&nl.outputs)
                        .find(|(p, _)| p.name.eq_ignore_ascii_case(n))
                        .map(|(_, id)| *id)
                })
                .ok_or_else(|| format!("no net named '{n}'"))?;
            probes.push(Probe {
                name: n.to_string(),
                net,
                width: nl.width(net),
            });
        }
        let mut watched = vec![Vec::new(); nl.nets.len()];
        for (i, p) in probes.iter().enumerate() {
            if let Some(w) = watched.get_mut(p.net as usize) {
                w.push(i);
            }
        }
        let n = probes.len();
        Ok(Recorder {
            probes,
            watched,
            current: vec![Logic::x(64); n],
            base: vec![Logic::x(64); n],
            base_time: 0,
            changes: VecDeque::new(),
            trigger: None,
            pre: usize::MAX,
            post_ps: u64::MAX,
            limit: limit.min(MAX_CHANGES),
            triggered_at: None,
            full: false,
        })
    }

    /// Arms a trigger: keep only the last `pre` changes until it fires, then
    /// record for `post_ps` picoseconds.
    pub fn with_trigger(mut self, trigger: Trigger, pre: usize, post_ps: u64) -> Recorder {
        self.trigger = Some(trigger);
        self.pre = pre;
        self.post_ps = post_ps;
        self
    }

    /// The probes.
    pub fn probes(&self) -> &[Probe] {
        &self.probes
    }

    /// True if `net` is probed.
    pub fn watches(&self, net: NetId) -> bool {
        self.watched.get(net as usize).is_some_and(|w| !w.is_empty())
    }

    /// Sets the probes' values at `time` without recording a change (call
    /// once when attaching).
    pub fn start(&mut self, time_ps: u64, value_of: impl Fn(NetId) -> Logic) {
        for (i, p) in self.probes.iter().enumerate() {
            let v = value_of(p.net).masked(p.width);
            if let (Some(c), Some(b)) = (self.current.get_mut(i), self.base.get_mut(i)) {
                *c = v;
                *b = v;
            }
        }
        self.base_time = time_ps;
    }

    /// When the trigger fired, if it has.
    pub fn triggered_at(&self) -> Option<u64> {
        self.triggered_at
    }

    /// True once the recording is complete (trigger fired and the window
    /// after it passed, or the change limit reached).
    pub fn finished(&self, now_ps: u64) -> bool {
        self.full
            || self
                .triggered_at
                .is_some_and(|t| now_ps.saturating_sub(t) >= self.post_ps)
    }

    /// A net changed.
    pub fn record(&mut self, time_ps: u64, net: NetId, value: Logic) {
        if self.full || self.finished(time_ps) {
            return;
        }
        let Some(idx) = self.watched.get(net as usize).cloned() else {
            return;
        };
        for i in idx {
            let Some(p) = self.probes.get(i) else { continue };
            let v = value.masked(p.width);
            let old = self.current.get(i).copied().unwrap_or_default();
            if old == v {
                continue;
            }
            if let Some(c) = self.current.get_mut(i) {
                *c = v;
            }
            if self.triggered_at.is_none()
                && let Some(t) = self.trigger
                && t.probe == i
            {
                let fire = match t.condition {
                    Condition::Rising => old.is_low() && v.is_high(),
                    Condition::Falling => old.is_high() && v.is_low(),
                    Condition::Equals(x) => v.value(p.width) == Some(x),
                    Condition::Changes => true,
                };
                if fire {
                    self.triggered_at = Some(time_ps);
                }
            }
            self.changes.push_back(Change {
                time_ps,
                probe: i,
                value: v,
            });
            if self.triggered_at.is_none() {
                while self.changes.len() > self.pre {
                    if let Some(c) = self.changes.pop_front() {
                        if let Some(b) = self.base.get_mut(c.probe) {
                            *b = c.value;
                        }
                        self.base_time = c.time_ps;
                    }
                }
            } else if self.changes.len() >= self.limit {
                self.full = true;
            }
        }
    }

    /// The recorded changes, in time order.
    pub fn changes(&self) -> impl Iterator<Item = &Change> {
        self.changes.iter()
    }

    /// Value of every probe at the start of the window.
    pub fn initial(&self) -> &[Logic] {
        &self.base
    }

    /// Start of the window, picoseconds.
    pub fn start_time(&self) -> u64 {
        self.base_time
    }

    /// The recording as a VCD file (timescale 1 ps).
    pub fn to_vcd(&self) -> String {
        let id = |i: usize| -> String {
            let mut n = i;
            let mut s = String::new();
            loop {
                s.push(char::from(b'!' + (n % 94) as u8));
                n /= 94;
                if n == 0 {
                    break s;
                }
            }
        };
        let val = |v: Logic, w: u32, code: &str| -> String {
            let bits: String = (0..w)
                .rev()
                .map(|b| match v.get(b) {
                    Bit::Zero => '0',
                    Bit::One => '1',
                    Bit::X => 'x',
                    Bit::Z => 'z',
                })
                .collect();
            if w == 1 {
                format!("{bits}{code}")
            } else {
                format!("b{bits} {code}")
            }
        };
        let mut out = String::new();
        out.push_str("$date DigitalRetroLogic $end\n$version DigitalRetroLogic logic analyzer $end\n");
        out.push_str("$timescale 1ps $end\n$scope module drl $end\n");
        for (i, p) in self.probes.iter().enumerate() {
            let name: String = p
                .name
                .chars()
                .map(|c| if c.is_whitespace() { '_' } else { c })
                .collect();
            let _ = writeln!(out, "$var wire {} {} {name} $end", p.width, id(i));
        }
        out.push_str("$upscope $end\n$enddefinitions $end\n");
        let _ = writeln!(out, "#{}", self.base_time);
        out.push_str("$dumpvars\n");
        for (i, p) in self.probes.iter().enumerate() {
            let v = self.base.get(i).copied().unwrap_or_default();
            let _ = writeln!(out, "{}", val(v, p.width, &id(i)));
        }
        out.push_str("$end\n");
        let mut last = self.base_time;
        for c in &self.changes {
            if c.time_ps != last {
                let _ = writeln!(out, "#{}", c.time_ps);
                last = c.time_ps;
            }
            let w = self.probes.get(c.probe).map_or(1, |p| p.width);
            let _ = writeln!(out, "{}", val(c.value, w, &id(c.probe)));
        }
        out
    }
}
