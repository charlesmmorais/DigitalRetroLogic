//! The PDP-8/E simulator against DEC's MAINDEC-8E instruction diagnostics,
//! run as SIMH's `pdp8_test.ini` runs them: the same patches (a HLT where
//! a pass ends), the same switch register settings, the same halt
//! addresses expected.
//!
//! The diagnostics are DEC's and are not in the repository: put the
//! `.bin` tapes from SIMH's `PDP8/tests/diags` in `media/pdp8/`. Tests
//! whose tapes are missing pass with a note.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use std::path::PathBuf;

use drl_parts::pdp8::{Pdp8, load_bin};

fn tape(name: &str) -> Option<Vec<u8>> {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../media/pdp8")
        .join(name);
    std::fs::read(&p).ok().or_else(|| {
        eprintln!("note: media/pdp8/{name} not found; test skipped");
        None
    })
}

/// Loads `name` into a 32K machine.
fn machine(name: &str) -> Option<Pdp8> {
    let t = tape(name)?;
    let mut m = Pdp8::new(32 * 1024);
    load_bin(&mut m, &t).unwrap_or_else(|e| panic!("{name}: {e}"));
    Some(m)
}

/// Runs from the current PC until HLT, at most `max` instructions.
fn go(m: &mut Pdp8, max: u64) {
    m.halted = false;
    let start = m.instructions;
    while !m.halted {
        m.step();
        assert!(
            m.unknown.is_none(),
            "unknown IOT {:04o} at {:04o}",
            m.unknown.unwrap_or(0),
            m.pc
        );
        assert!(
            m.instructions - start < max,
            "no halt after {max} instructions (PC {:04o})",
            m.pc
        );
    }
}

fn start(m: &mut Pdp8, sr: u16, pc: u16) {
    m.sr = sr;
    m.pc = pc;
    m.if_ = 0;
    m.ib = 0;
    m.df = 0;
}

#[test]
fn d0ab_basic_instructions() {
    let Some(mut m) = machine("maindec-8e-d0ab-pb.bin") else {
        return;
    };
    m.write(0, 0o5276, 0o7402);
    start(&mut m, 0o7777, 0o200);
    go(&mut m, 10_000_000);
    assert_eq!(
        (m.pc, m.ac()),
        (0o147, 0),
        "the first halt, after HLT and CLA are checked"
    );
    go(&mut m, 200_000_000);
    assert_eq!(m.pc, 0o5277, "a full pass");
}

#[test]
fn d0bb_autoindex_indirect_dca() {
    let Some(mut m) = machine("maindec-8e-d0bb-pb.bin") else {
        return;
    };
    m.write(0, 0o3740, 0o7402);
    start(&mut m, 0, 0o200);
    go(&mut m, 200_000_000);
    assert_eq!(m.pc, 0o3741);
}

#[test]
fn d0cc_adder() {
    let Some(mut m) = machine("maindec-8e-d0cc-pb.bin") else {
        return;
    };
    m.write(0, 0o4561, 0o7402);
    start(&mut m, 0o200, 0o200);
    go(&mut m, 1_500_000_000);
    println!("D0CC: {} instructions", m.instructions);
    assert_eq!(m.pc, 0o4622);
}

#[test]
fn d0db_random_and() {
    let Some(mut m) = machine("maindec-8e-d0db-pb.bin") else {
        return;
    };
    start(&mut m, 0o2400, 0o200);
    go(&mut m, 500_000_000);
    assert_eq!(m.pc, 0o355);
}

#[test]
fn d0eb_random_tad() {
    let Some(mut m) = machine("maindec-8e-d0eb-pb.bin") else {
        return;
    };
    m.write(0, 0o6743, 0o7402);
    start(&mut m, 0o400, 0o200);
    go(&mut m, 500_000_000);
    assert_eq!(m.pc, 0o6744);
}

#[test]
fn d0fc_random_isz() {
    let Some(mut m) = machine("maindec-8e-d0fc-pb.bin") else {
        return;
    };
    start(&mut m, 0, 0o200);
    // It prints "FC" after each pass and "F nnnn" on an error; it never halts.
    m.halted = false;
    let mut printed = String::new();
    for _ in 0..200_000_000u64 {
        m.step();
        if !m.tty.output.is_empty() {
            printed.push_str(&String::from_utf8_lossy(&std::mem::take(&mut m.tty.output)));
            if printed.contains("FC") || printed.contains("F ") {
                break;
            }
        }
    }
    assert!(printed.contains("FC"), "the ISZ test printed {printed:?}");
}

#[test]
fn d0gc_random_dca() {
    let Some(mut m) = machine("maindec-8e-d0gc-pb.bin") else {
        return;
    };
    m.write(0, 0o404, 0o7402);
    start(&mut m, 0, 0o200);
    go(&mut m, 500_000_000);
    assert_eq!(m.pc, 0o405);
}
