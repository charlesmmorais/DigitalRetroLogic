//! Clock cycles per second of DBL's B8 computer on the compiled engine.
//!
//! ```text
//! cargo run --release -p drl-import --example b8_speed
//! ```
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use std::time::Instant;

use drl_core::{Logic, flatten};
use drl_engine_compiled::{Init, Options, Sim};

fn main() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/dbl");
    let texts: Vec<String> = ["gates", "wide", "arithmetic", "storage", "b8"]
        .iter()
        .map(|f| std::fs::read_to_string(format!("{dir}/{f}.dbl")).expect("example"))
        .collect();
    let refs: Vec<&str> = texts.iter().map(String::as_str).collect();
    let lib = drl_import::dbl_library(&refs).expect("library");
    let chip = lib.get("B8_SYS").expect("B8_SYS");
    let nl = flatten(&lib, chip).expect("flatten");
    let s = nl.stats();
    println!(
        "B8_SYS: {} nets, {} gates, {} other ops, {} parts",
        s.nets, s.gates, s.other_ops, s.parts
    );
    let mut sim = Sim::new(
        nl,
        Options {
            init: Init::Zero,
            seed: 1,
        },
    );
    let pin = |sim: &Sim, n: &str| sim.input_index(n).expect("pin");
    let (clk, run) = (pin(&sim, "CLK"), pin(&sim, "RUN"));
    // A program of NOPs (memory is 0) runs forever: press RUN, then time cycles.
    for (level, run_level) in [(0, 1), (1, 1), (0, 0), (1, 0), (0, 0)] {
        sim.set_input(run, Logic::bit(run_level == 1));
        sim.set_input(clk, Logic::bit(level == 1));
        sim.settle();
    }
    let cycles = 20_000u32;
    let t = Instant::now();
    for _ in 0..cycles {
        for level in [true, false] {
            sim.set_input(clk, Logic::bit(level));
            sim.settle();
        }
    }
    let dt = t.elapsed().as_secs_f64();
    println!(
        "{cycles} clock cycles in {:.3} s: {:.0} cycles/s, {:.0} instructions/s (3 cycles each)",
        dt,
        f64::from(cycles) / dt,
        f64::from(cycles) / dt / 3.0
    );
}
