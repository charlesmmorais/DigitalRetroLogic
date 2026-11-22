//! Intel 8228 system controller and bus driver for the 8080.
//!
//! It latches the status byte the 8080 puts on its data bus at `SYNC` (when
//! `STSTB_N` rises) and decodes it with `DBIN` and `WR_N` into the system
//! control lines: `MEMR_N`, `MEMW_N`, `IOR_N`, `IOW_N` and `INTA_N`. It
//! buffers the data bus between the CPU (`D` in, `CPU_DIN` out) and the
//! system (`SYS_DIN` in, `SYS_DOUT` out). With `BUSEN_N` high (during
//! `HOLD`) every system output floats.

use std::any::Any;

use drl_core::builtins::Width;
use drl_core::{Logic, Model, ModelSpec};

/// The 8228.
#[derive(Clone, Debug, Default)]
pub struct I8228 {
    status: u8,
}

impl I8228 {
    /// The status byte latched last.
    pub fn status(&self) -> u8 {
        self.status
    }
}

const MEMR: u8 = 0x80;
const INP: u8 = 0x40;
const OUT: u8 = 0x10;
const INTA: u8 = 0x01;

impl Model for I8228 {
    fn eval(&mut self, inputs: &[Logic], outputs: &mut [Logic]) {
        // Inputs: D, STSTB_N, DBIN, WR_N, HLDA, BUSEN_N, SYS_DIN.
        let at = |k: usize| inputs.get(k).copied().unwrap_or_else(|| Logic::x(1));
        let (d, dbin, wr_n, busen_n, sys_din) = (at(0), at(2), at(3), at(5), at(6));
        let st = self.status;
        let line = |active: bool| {
            if busen_n.is_high() {
                Logic::z(1)
            } else {
                Logic::bit(!active)
            }
        };
        let reading = dbin.is_high();
        let writing = wr_n.is_low();
        let vals = [
            if reading {
                sys_din.as_input().masked(8)
            } else {
                Logic::z(8)
            },
            if !reading && busen_n.is_low() {
                d.as_input().masked(8)
            } else {
                Logic::z(8)
            },
            line(reading && st & MEMR != 0),
            line(writing && st & OUT == 0),
            line(reading && st & INP != 0),
            line(writing && st & OUT != 0),
            line(reading && st & INTA != 0),
        ];
        for (o, v) in outputs.iter_mut().zip(vals) {
            *o = v;
        }
    }

    fn clock(&mut self, _clock: usize, rising: bool, inputs: &[Logic]) {
        if rising && let Some(v) = inputs.first().and_then(|d| d.value(8)) {
            self.status = v as u8;
        }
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
    Box::new(I8228::default())
}

const ONE: Width = Width::One;
const BYTE: Width = Width::Fixed(8);

/// Inputs.
pub const INPUTS: &[(&str, Width)] = &[
    ("D", BYTE),
    ("STSTB_N", ONE),
    ("DBIN", ONE),
    ("WR_N", ONE),
    ("HLDA", ONE),
    ("BUSEN_N", ONE),
    ("SYS_DIN", BYTE),
];
/// Outputs.
pub const OUTPUTS: &[(&str, Width)] = &[
    ("CPU_DIN", BYTE),
    ("SYS_DOUT", BYTE),
    ("MEMR_N", ONE),
    ("MEMW_N", ONE),
    ("IOR_N", ONE),
    ("IOW_N", ONE),
    ("INTA_N", ONE),
];

/// The part.
pub static SPEC: ModelSpec = ModelSpec {
    name: "I8228",
    aliases: &["8228"],
    doc: "Intel 8228 system controller: latches the 8080 status on STSTB_N, decodes MEMR_N/MEMW_N/IOR_N/IOW_N/INTA_N, buffers the data bus (D/CPU_DIN to the CPU, SYS_DIN/SYS_DOUT to the system)",
    inputs: INPUTS,
    outputs: OUTPUTS,
    clocks: &[1],
    combinational: true,
    make,
};
