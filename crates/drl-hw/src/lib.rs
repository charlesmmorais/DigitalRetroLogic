//! Building DigitalRetroLogic circuits with real chips: the hardware
//! builder.
//!
//! A design is walked down to single bits ([`flat`]); the 74-series chips
//! it places (`SN74LS161`...) stay whole, and its loose gates, flip-flops
//! and buffers are packed into the ICs of the catalog ([`catalog`],
//! `library/ic74.txt`) in a family (74LS, 74HC, 74HCT) by [`pack`]. The
//! board gets a decoupling capacitor per IC and a header with the design's
//! pins. [`erc`] checks it electrically, [`bom`] lists and prices its parts
//! from a table the user keeps, and [`kicad`] writes the netlist KiCad's
//! PCB editor reads.
#![forbid(unsafe_code)]

pub mod bom;
pub mod catalog;
pub mod erc;
pub mod flat;
pub mod kicad;
pub mod pack;

use std::collections::HashSet;

use drl_core::Library;
use drl_format::{Dialect, compile};

pub use catalog::Catalog;
pub use pack::{Board, Family, Options};

/// The 74LS logic chips (`library/ttl74.drl`).
pub const TTL74: &str = include_str!("../../../library/ttl74.drl");

/// `lib` with the 74LS logic chips added (those it does not define).
///
/// # Errors
/// The shipped library does not compile (tested).
pub fn with_ttl(lib: &Library) -> Result<Library, String> {
    let chips = compile(TTL74, lib, Dialect::Drl)
        .map_err(|e| e.iter().map(ToString::to_string).collect::<Vec<_>>().join("; "))?;
    let mut out = lib.clone();
    for c in chips {
        if out.get(&c.name).is_none() {
            out.insert(c);
        }
    }
    Ok(out)
}

/// Which logic pins of each catalog part are inputs and outputs.
pub fn pin_directions(lib: &Library, catalog: &Catalog) -> erc::PinDirections {
    let mut out = erc::PinDirections::new();
    for p in &catalog.parts {
        let Some(def) = lib.get(&p.logic) else { continue };
        let names = |pins: &[drl_core::Pin]| -> HashSet<String> {
            pins.iter()
                .flat_map(|pin| {
                    if pin.width == 1 {
                        vec![pin.name.clone()]
                    } else {
                        (0..pin.width).map(|i| format!("{}[{i}]", pin.name)).collect()
                    }
                })
                .collect()
        };
        out.insert(p.number.clone(), (names(&def.inputs), names(&def.outputs)));
    }
    out
}

/// Everything about a board: the board, its findings, its bill of
/// materials.
#[derive(Clone, Debug)]
pub struct Build {
    /// The board.
    pub board: Board,
    /// Electrical findings.
    pub findings: Vec<erc::Finding>,
}

/// Builds chip `top` of `lib` (which must have the 74LS logic chips, see
/// [`with_ttl`]) with the built-in catalog.
///
/// # Errors
/// Unknown chip, or a gate kind no catalog part holds.
pub fn build(lib: &Library, top: &str, opts: &Options) -> Result<Build, String> {
    let catalog = Catalog::builtin()?;
    let def = lib
        .get(&top.to_ascii_uppercase())
        .ok_or_else(|| format!("no chip named {top}"))?;
    let flat = flat::flatten(lib, &catalog, def)?;
    let board = pack::pack(flat, &catalog, opts)?;
    let dirs = pin_directions(lib, &catalog);
    let findings = erc::check(&board, &catalog, &dirs);
    Ok(Build { board, findings })
}
