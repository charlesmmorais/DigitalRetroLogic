//! The `.drl` text format and projects.
//!
//! `.drl` extends DBL's `.dbl`: any width from 1 to 64 bits, slices
//! (`A[7:4]`, `A[0]`), joins (`{HI, LO}`), and DRL's built-ins (gates of
//! any width and input count, three-state and open-collector drivers,
//! pull-ups, flip-flops, registers, latches, RAM, ROM, clocks, terminals).
//! `.dbl` files compile in the [`Dialect::Dbl`] dialect, with DBL's built-ins.
//!
//! See `docs/DRL-FORMAT.md`.
#![forbid(unsafe_code)]

pub mod compile;
pub mod dbl;
pub mod parse;
pub mod project;

pub use compile::{ChipSpan, Dialect, Unit, UnitResult, compile, compile_units};
pub use parse::FormatError;
pub use project::Project;
