//! The circuit editor: DigitalBinaryLogic's editor (after Sebastian Lague's
//! Digital Logic Sim, MIT: see LICENSE-DLS) on DigitalRetroLogic's core.
//!
//! Chips are drawn with boxes and wires, simulated as they are drawn, and
//! saved as `.drl` text in the project's `Circuits/` folder, like every
//! other circuit; how they are drawn is kept next to it in `Layout/`.

pub mod boxes;
pub mod canvas;
pub mod circuits;
pub mod demo;
pub mod editor;
pub mod menus;
pub mod model;
pub mod session;
pub mod sim;
pub mod store;
pub mod text;
pub mod theme;

#[cfg(test)]
mod tests;
