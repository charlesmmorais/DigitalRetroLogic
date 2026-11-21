//! Core of DigitalRetroLogic: the signal model (4-state values of 1 to 64
//! bits, driver strengths), the part interface and its views, the design
//! hierarchy, and the flattener that compiles a design into the netlist IR
//! every engine runs.
//!
//! See `docs/DESIGN.md` for the design; this crate is a skeleton so far.
#![forbid(unsafe_code)]
