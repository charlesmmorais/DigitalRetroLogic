//! Importers into DigitalRetroLogic.
//!
//! `.dbl` (DigitalBinaryLogic) circuits compile unchanged in the
//! [`Dialect::Dbl`] dialect of `drl-format`: DBL's built-ins (NAND, splits
//! and merges, RAM-64K, TERMINAL, ...) map onto DRL primitives, and
//! unconnected inputs read 0 as in DBL. Run them with `Init::Zero`, the
//! power-up DBL assumes. [`yosys`] turns Yosys JSON netlists (synthesised
//! Verilog) into `.drl`, and [`logisim`] Logisim-evolution circuits.
#![forbid(unsafe_code)]

pub mod logisim;
pub mod yosys;

use drl_core::Library;
use drl_format::{Dialect, FormatError, Unit, compile_units};

/// Compiles `.dbl` sources together into a library. Errors carry the index
/// of their source.
pub fn dbl_library(sources: &[&str]) -> Result<Library, Vec<(usize, FormatError)>> {
    let units: Vec<Unit<'_>> = sources
        .iter()
        .map(|text| Unit {
            dialect: Dialect::Dbl,
            text,
        })
        .collect();
    let mut lib = Library::new();
    let mut errors = Vec::new();
    for (i, r) in compile_units(&units, &Library::new()).into_iter().enumerate() {
        errors.extend(r.errors.into_iter().map(|e| (i, e)));
        for c in r.chips {
            lib.insert(c);
        }
    }
    if errors.is_empty() { Ok(lib) } else { Err(errors) }
}
