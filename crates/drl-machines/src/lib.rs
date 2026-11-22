//! Machines: buses, backplanes, cards and whole computers (the Altair 8800
//! next, see `docs/DESIGN.md`).
//!
//! So far: [`cpm`], just enough CP/M to run the 8080 test programs, and
//! [`sha256`] to check user-supplied images.
#![forbid(unsafe_code)]

pub mod altair;
pub mod apple1;
pub mod cpm;
pub mod cpm_pins;
pub mod dcdd;
pub mod imsai;
pub mod pdp8;
pub mod sha256;
