//! Parts library: chips with their pins, datasheet timing and one or more
//! views (see `docs/DESIGN.md` §4 and §7).
//!
//! So far: the Intel 8080 instruction-set simulator ([`i8080`]), the
//! reference every lower view of the 8080 will be checked against.
#![forbid(unsafe_code)]

pub mod i8080;
