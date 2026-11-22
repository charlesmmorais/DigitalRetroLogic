//! Core of DigitalRetroLogic: the signal model (4-state values of 1 to 64
//! bits, driver strengths), built-in chips, chip definitions (the design
//! hierarchy), the flattener that compiles a design into the netlist IR
//! every engine runs, and the rule language used to verify chips.
//!
//! See `docs/DESIGN.md`.
#![forbid(unsafe_code)]

pub mod behavior;
pub mod builtins;
pub mod design;
pub mod logic;
pub mod model;
pub mod netlist;
pub mod rng;
pub mod rules;
pub mod trace;

pub use design::{ChipDef, ChipRef, Instance, Library, Pin, Sig};
pub use logic::{Bit, Logic, MAX_WIDTH, Strength, mask};
pub use model::{Model, ModelSpec};
pub use netlist::{FlattenError, NetId, Netlist, Op, Part, PartKind, flatten};
