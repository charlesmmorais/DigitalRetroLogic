//! Compiled zero-delay engine: the netlist IR as a flat list of operations
//! run in dependency order (strongly connected groups for feedback), advancing
//! from clock edge to clock edge with a two-phase update of clocked parts.
//!
//! See `docs/DESIGN.md` for the design; this crate is a skeleton so far.
#![forbid(unsafe_code)]
