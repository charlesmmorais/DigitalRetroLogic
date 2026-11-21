//! Bit-parallel engine: each 1-bit net holds 64 test vectors in a `u64`,
//! for exhaustive checks, truth tables and equivalence between views.
//!
//! See `docs/DESIGN.md` for the design; this crate is a skeleton so far.
#![forbid(unsafe_code)]
