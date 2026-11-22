//! Intel 8224 clock generator and driver for the 8080.
//!
//! A crystal oscillator divided by 9 gives the two non-overlapping phases:
//! of every 9 oscillator periods, φ1 is high for 2, then 1 gap, φ2 high for
//! 5, then 1 gap. With an 18 MHz crystal that is the 8080's 2 MHz clock.
//! `STSTB_N` (status strobe) is low while `SYNC` and φ1 are both high, so a
//! status latch (8212, 8228) can catch the status byte. `RESIN_N` and `RDYIN`
//! are synchronised to φ2: `RESET` and `READY` change only as φ2 ends.

use std::any::Any;

use drl_core::builtins::Width;
use drl_core::{Logic, Model, ModelSpec};

/// Oscillator period for an 18 MHz crystal, in picoseconds.
pub const OSC_PERIOD_PS: u64 = 55_555;

/// The 8224.
#[derive(Clone, Debug)]
pub struct I8224 {
    /// Oscillator period, picoseconds.
    pub osc_period_ps: u64,
    count: u8,
    next: u64,
    reset: bool,
    ready: bool,
    sync: bool,
    resin_n: bool,
    rdyin: bool,
}

impl Default for I8224 {
    fn default() -> Self {
        I8224::new()
    }
}

impl I8224 {
    /// An 8224 with an 18 MHz crystal, starting with φ1 high. `RESET` starts
    /// high, as after power-up, until `RESIN_N` is seen high.
    pub fn new() -> I8224 {
        I8224 {
            osc_period_ps: OSC_PERIOD_PS,
            count: 0,
            next: OSC_PERIOD_PS,
            reset: true,
            ready: true,
            sync: false,
            resin_n: false,
            rdyin: true,
        }
    }

    fn phi1(&self) -> bool {
        self.count < 2
    }

    fn phi2(&self) -> bool {
        (3..8).contains(&self.count)
    }
}

impl Model for I8224 {
    fn eval(&mut self, inputs: &[Logic], outputs: &mut [Logic]) {
        // Inputs: SYNC, RESIN_N, RDYIN.
        self.sync = inputs.first().is_some_and(|v| v.is_high());
        self.resin_n = inputs.get(1).is_some_and(|v| v.is_high());
        self.rdyin = inputs.get(2).is_some_and(|v| v.is_high());
        let vals = [
            Logic::bit(self.phi1()),
            Logic::bit(self.phi2()),
            Logic::bit(!(self.sync && self.phi1())),
            Logic::bit(self.reset),
            Logic::bit(self.ready),
        ];
        for (o, v) in outputs.iter_mut().zip(vals) {
            *o = v;
        }
    }

    fn next_time(&self) -> Option<u64> {
        Some(self.next)
    }

    fn advance(&mut self, now: u64) {
        self.count = (self.count + 1) % 9;
        if self.count == 8 {
            // φ2 just fell: synchronise RESET and READY.
            self.reset = !self.resin_n;
            self.ready = self.rdyin;
        }
        self.next = now + self.osc_period_ps;
    }

    fn clone_box(&self) -> Box<dyn Model> {
        Box::new(self.clone())
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

fn make() -> Box<dyn Model> {
    Box::new(I8224::new())
}

const ONE: Width = Width::One;

/// Inputs.
pub const INPUTS: &[(&str, Width)] = &[("SYNC", ONE), ("RESIN_N", ONE), ("RDYIN", ONE)];
/// Outputs.
pub const OUTPUTS: &[(&str, Width)] = &[
    ("PHI1", ONE),
    ("PHI2", ONE),
    ("STSTB_N", ONE),
    ("RESET", ONE),
    ("READY", ONE),
];

/// The part.
pub static SPEC: ModelSpec = ModelSpec {
    name: "I8224",
    aliases: &["8224"],
    doc: "Intel 8224 clock generator: 18 MHz crystal / 9 into non-overlapping φ1/φ2 (2 MHz), STSTB_N = NOT(SYNC AND φ1), RESET and READY synchronised to φ2",
    inputs: INPUTS,
    outputs: OUTPUTS,
    clocks: &[],
    combinational: true,
    make,
};

#[cfg(test)]
#[allow(clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn phases_do_not_overlap() {
        let mut c = I8224::new();
        let mut seen = String::new();
        for _ in 0..9 {
            seen.push(match (c.phi1(), c.phi2()) {
                (true, false) => '1',
                (false, true) => '2',
                (false, false) => '-',
                (true, true) => panic!("overlap"),
            });
            let t = c.next;
            c.advance(t);
        }
        assert_eq!(seen, "11-22222-");
        assert_eq!(c.next, 10 * OSC_PERIOD_PS);
    }
}
