//! Behavioral parts: chips written in Rust (the `pin` view of a part).
//!
//! A [`ModelSpec`] describes a chip's pins and how the engines must call it;
//! a [`Model`] is one running copy with its state. Models are compiled into
//! the program (`drl-parts`): nothing is loaded at run time.
//!
//! Engines call a model in up to three ways:
//!
//! - [`Model::eval`] whenever its outputs may change: every settle pass for a
//!   combinational model (outputs follow inputs), otherwise after its state
//!   changed.
//! - [`Model::clock`] when one of its clock inputs changes, with the inputs
//!   as they were just before (like every clocked part, all models on one
//!   edge see the same pre-edge values).
//! - [`Model::advance`] at the times it asks for with [`Model::next_time`]:
//!   a timed source such as a crystal oscillator.

use std::any::Any;
use std::fmt;

use crate::builtins::Width;
use crate::logic::Logic;

/// One running copy of a behavioral part.
pub trait Model: Send {
    /// Writes the outputs (in pin order) from the inputs and the state.
    fn eval(&mut self, inputs: &[Logic], outputs: &mut [Logic]);

    /// Clock input `clock` (an index into the spec's `clocks`) rose or fell;
    /// `inputs` are every input just before the change.
    fn clock(&mut self, clock: usize, rising: bool, inputs: &[Logic]) {
        let _ = (clock, rising, inputs);
    }

    /// For timed sources: when the model next changes on its own
    /// (picoseconds, absolute), if ever.
    fn next_time(&self) -> Option<u64> {
        None
    }

    /// For timed sources: simulated time reached `now` (one of the times
    /// [`Model::next_time`] gave).
    fn advance(&mut self, now: u64) {
        let _ = now;
    }

    /// A copy with the same state.
    fn clone_box(&self) -> Box<dyn Model>;

    /// For inspection (registers of a CPU, ...).
    fn as_any(&self) -> &dyn Any;

    /// For loading state (memory contents, ...).
    fn as_any_mut(&mut self) -> &mut dyn Any;
}

impl Clone for Box<dyn Model> {
    fn clone(&self) -> Box<dyn Model> {
        self.clone_box()
    }
}

impl fmt::Debug for dyn Model {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Model")
    }
}

/// A behavioral part type. Two specs are the same part if they have the
/// same name.
#[derive(Debug)]
pub struct ModelSpec {
    /// Name used in `.drl` (upper case), e.g. `I8080`.
    pub name: &'static str,
    /// Other accepted names.
    pub aliases: &'static [&'static str],
    /// What it is.
    pub doc: &'static str,
    /// Input pins in argument order.
    pub inputs: &'static [(&'static str, Width)],
    /// Output pins.
    pub outputs: &'static [(&'static str, Width)],
    /// Indices (into `inputs`) of the inputs whose changes call [`Model::clock`].
    pub clocks: &'static [usize],
    /// Outputs follow the other inputs at once (call [`Model::eval`] every pass).
    pub combinational: bool,
    /// Makes a model in its power-up state.
    pub make: fn() -> Box<dyn Model>,
}

impl PartialEq for ModelSpec {
    fn eq(&self, other: &ModelSpec) -> bool {
        self.name == other.name
    }
}

impl Eq for ModelSpec {}

impl std::hash::Hash for ModelSpec {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.name.hash(state);
    }
}
