//! Event-driven engine: a time-ordered queue of value changes with
//! per-part rise/fall delays (picoseconds), inertial filtering, setup/hold
//! and bus-conflict checks. The timing reference for the other engines.
//!
//! See `docs/DESIGN.md` for the design; this crate is a skeleton so far.
#![forbid(unsafe_code)]
