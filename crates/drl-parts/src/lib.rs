//! Parts library: chips with their pins, datasheet timing and one or more
//! views (see `docs/DESIGN.md` §4 and §7).
//!
//! - [`i8080`]: the Intel 8080 instruction-set simulator, the reference the
//!   lower views are checked against.
//! - [`i8080_pins`]: the 8080 at pin level (`I8080` in `.drl`).
//! - [`i8224`]: the 8224 clock generator (`I8224`).
//! - [`i8228`]: the 8228 system controller (`I8228`).
//! - [`mc6850`]: the 6850 ACIA serial interface (`MC6850`).
//! - [`disasm8080`]: an 8080 disassembler.
//! - [`mos6502`]: the MOS 6502 instruction-set simulator, cycle by cycle.
//!
//! [`SPECS`] lists the parts that `.drl` files can place.
#![forbid(unsafe_code)]

use drl_core::ModelSpec;
use drl_core::builtins::{Kind, Spec};

pub mod disasm8080;
pub mod i8080;
pub mod i8080_pins;
pub mod i8224;
pub mod i8228;
pub mod mc6850;
pub mod mos6502;
pub mod pdp8;

const fn part(m: &'static ModelSpec) -> Spec {
    Spec {
        name: m.name,
        aliases: m.aliases,
        kind: Kind::Model(m),
        inputs: m.inputs,
        outputs: m.outputs,
        variadic: false,
        default_width: 1,
        default_addr: 0,
        fixed: true,
        doc: m.doc,
    }
}

/// The parts `.drl` files can place, with their pins.
pub static SPECS: &[Spec] = &[
    part(&i8080_pins::SPEC),
    part(&i8224::SPEC),
    part(&i8228::SPEC),
    part(&mc6850::SPEC),
];
