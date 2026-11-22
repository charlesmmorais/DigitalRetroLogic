//! The 8080 instruction-set simulator against the classic 8080 test
//! programs, run under the minimal CP/M of `drl_machines::cpm`.
//!
//! The programs are not in the repository. Put them in `media/cpu_tests/`
//! (or the folder in `DRL_CPU_TESTS`); each file is checked against its
//! SHA-256 before it runs, and a test whose file is missing passes with a
//! note. The two exercisers take a while; run them with
//!
//! ```text
//! cargo test --release -p drl-machines --test cpu_tests -- --include-ignored
//! ```
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use std::path::PathBuf;

use drl_machines::cpm::{Stop, run_com};
use drl_machines::sha256;

/// The files of `superzazu/8080`'s `cpu_tests` folder, by SHA-256.
const KNOWN: [(&str, &str); 5] = [
    (
        "TST8080.COM",
        "9561c6fb6c99efe3de00eb77e4044fd102151058b39ac2d7bce10483838a08e7",
    ),
    (
        "8080PRE.COM",
        "18eb3c79cba42c0718f160be6a1853cb64cdce7aa47d65780189a57bdd98c4e0",
    ),
    (
        "8080EXER.COM",
        "8e1736b667c088ac63b69f20768a9a237f3cd739b4cb0ebea99b9e39d3ab1da4",
    ),
    (
        "8080EXM.COM",
        "6e3286e11bb1a8f47b8ee1280b4a067be813193363e3223c99b0d21912f44aeb",
    ),
    (
        "CPUTEST.COM",
        "e61a9a75348c774486c2207080ea4effbf6c2367fdace31b0731081a4144030b",
    ),
];

fn program(name: &str) -> Option<Vec<u8>> {
    let dir = std::env::var_os("DRL_CPU_TESTS")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../media/cpu_tests"));
    let Ok(bytes) = std::fs::read(dir.join(name)) else {
        eprintln!("note: {name} not found in {}; test skipped", dir.display());
        return None;
    };
    let want = KNOWN
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, h)| *h)
        .expect("known file");
    assert_eq!(sha256::hex(&bytes), want, "{name} is not the expected file");
    Some(bytes)
}

fn run(name: &str, budget: u64) -> Option<String> {
    let bytes = program(name)?;
    let r = run_com(&bytes, budget).expect("run");
    println!(
        "{name}: {} instructions, {} T-states ({:.1} s at 2 MHz)",
        r.instructions,
        r.cycles,
        r.cycles as f64 / 2e6
    );
    println!("{}", r.output);
    assert_eq!(r.stop, Stop::WarmBoot, "{name} did not finish:\n{}", r.output);
    Some(r.output)
}

#[test]
fn cpudiag() {
    // Microcosm Associates' 8080/8085 CPU diagnostic.
    if let Some(out) = run("TST8080.COM", 10_000_000) {
        assert!(out.contains("CPU IS OPERATIONAL"), "{out}");
    }
}

#[test]
fn preliminary_8080exer() {
    if let Some(out) = run("8080PRE.COM", 10_000_000) {
        assert!(out.contains("8080 Preliminary tests complete"), "{out}");
    }
}

#[test]
fn supersoft_cputest() {
    if let Some(out) = run("CPUTEST.COM", 1_000_000_000) {
        assert!(out.contains("CPU TESTS OK"), "{out}");
    }
}

fn exerciser(name: &str) {
    if let Some(out) = run(name, 20_000_000_000) {
        assert!(out.contains("Tests complete"), "{out}");
        assert!(!out.contains("ERROR"), "{out}");
        // 8080EXER prints "OK" for a group, 8080EXM "PASS! crc is:...".
        let passed = out
            .lines()
            .filter(|l| l.trim_end().ends_with("  OK") || l.contains("PASS!"))
            .count();
        assert_eq!(passed, 25, "{out}");
    }
}

/// Ian Bartholomew's 8080 exerciser: CRCs of every instruction group over
/// many operands, against values recorded on a real 8080.
#[test]
#[ignore = "long: run in release with --include-ignored"]
fn exerciser_8080exer() {
    exerciser("8080EXER.COM");
}

/// The same exerciser with CRCs corrected for the real chip (8080EXM).
#[test]
#[ignore = "long: run in release with --include-ignored"]
fn exerciser_8080exm() {
    exerciser("8080EXM.COM");
}

// ------------------------------------------------------------------------
// The same programs on the pin-level 8080, compared instruction by
// instruction with the simulator (accesses, T-states, registers).
// ------------------------------------------------------------------------

use drl_machines::cpm_pins::{PinOptions, run_com_pins};

fn run_pins(name: &str, budget: u64, wait_states: u8) -> Option<String> {
    let bytes = program(name)?;
    let opts = PinOptions {
        wait_states,
        lockstep: true,
    };
    let r = run_com_pins(&bytes, budget, opts).unwrap_or_else(|d| panic!("{name}: {d:?}"));
    println!(
        "{name} on the pins: {} instructions, {} T-states",
        r.instructions, r.cycles
    );
    assert_eq!(r.stop, Stop::WarmBoot, "{name} did not finish:\n{}", r.output);
    Some(r.output)
}

#[test]
fn cpudiag_on_the_pins() {
    if let Some(out) = run_pins("TST8080.COM", 10_000_000, 0) {
        assert!(out.contains("CPU IS OPERATIONAL"), "{out}");
    }
    if let Some(out) = run_pins("TST8080.COM", 10_000_000, 3) {
        assert!(out.contains("CPU IS OPERATIONAL"), "with wait states: {out}");
    }
}

#[test]
fn preliminary_on_the_pins() {
    if let Some(out) = run_pins("8080PRE.COM", 10_000_000, 1) {
        assert!(out.contains("8080 Preliminary tests complete"), "{out}");
    }
}

#[test]
#[ignore = "long: run in release with --include-ignored"]
fn supersoft_on_the_pins() {
    if let Some(out) = run_pins("CPUTEST.COM", 1_000_000_000, 0) {
        assert!(out.contains("CPU TESTS OK"), "{out}");
    }
}

#[test]
#[ignore = "very long: the whole exerciser at pin level"]
fn exerciser_on_the_pins() {
    if let Some(out) = run_pins("8080EXM.COM", 20_000_000_000, 0) {
        assert!(out.contains("Tests complete") && !out.contains("ERROR"), "{out}");
    }
}
