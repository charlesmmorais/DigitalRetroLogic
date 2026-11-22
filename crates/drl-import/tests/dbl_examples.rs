//! DBL's example library (`examples/dbl/`, copied from DigitalBinaryLogic)
//! compiles unchanged and passes the checks it passes in DBL.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use std::collections::BTreeMap;

use drl_check::{Case, run_cases, verify};
use drl_core::Library;
use drl_engine_compiled::{Init, Options};

const FILES: [&str; 5] = ["gates", "wide", "arithmetic", "storage", "b8"];

fn library() -> Library {
    let texts: Vec<String> = FILES
        .iter()
        .map(|f| {
            let path = format!("{}/../../examples/dbl/{f}.dbl", env!("CARGO_MANIFEST_DIR"));
            std::fs::read_to_string(path).expect("example file")
        })
        .collect();
    let refs: Vec<&str> = texts.iter().map(String::as_str).collect();
    drl_import::dbl_library(&refs).unwrap_or_else(|e| panic!("{e:?}"))
}

const DBL: Options = Options {
    init: Init::Zero,
    seed: 1,
};

fn check(lib: &Library, chip: &str, rule: &str) -> &'static str {
    let c = lib.get(chip).expect("chip");
    let r = verify(lib, c, rule, 5, DBL).expect("verify");
    assert_eq!(r.failed, 0, "{chip}: {:?}", r.failures);
    assert_eq!(r.passed, r.combinations);
    r.engine
}

#[test]
fn every_example_compiles() {
    let lib = library();
    for name in [
        "XOR",
        "MUX16",
        "ADD16",
        "SUB8",
        "REG16",
        "COUNTER16",
        "ALU8",
        "B8_SYS",
        "B8",
    ] {
        assert!(lib.get(name).is_some(), "{name}");
    }
}

#[test]
fn combinational_chips_verify_bit_parallel() {
    let lib = library();
    assert_eq!(check(&lib, "XOR", "OUT == A ^ B"), "bit-parallel");
    assert_eq!(check(&lib, "MUX", "OUT == select(SEL, B, A)"), "bit-parallel");
    check(&lib, "ADD8", "S + 256*COUT == X + Y + CIN");
    check(&lib, "SUB8", "D == wrap(X - Y - BIN, 8); BOUT == (X < Y + BIN)");
    check(&lib, "INC12", "Y + 4096*C == X + INC");
    check(&lib, "DEC4", "Y == 1 << X");
    // All 1 048 576 inputs of the B8 ALU.
    let engine = check(
        &lib,
        "ALU8",
        "R == select(((OP & 7) == 1), wrap(A + B, 8), select(((OP & 7) == 2), wrap(A - B, 8), \
         select(((OP & 7) == 3), A & B, select(((OP & 7) == 4), A | B, \
         select(((OP & 7) == 5), A ^ B, B))))); \
         C == select(((OP & 7) == 1), (A + B > 255), select(((OP & 7) == 2), (A < B), 0)); \
         Z == (R == 0)",
    );
    assert_eq!(engine, "bit-parallel");
}

#[test]
fn latches_fall_back_to_the_compiled_engine() {
    let lib = library();
    let c = lib.get("SR_LATCH").expect("SR_LATCH");
    // Not a function of its inputs alone, but it settles.
    let r = verify(&lib, c, "Q <= 1", 1, DBL).expect("verify");
    assert_eq!(r.engine, "compiled");
}

type Values<'a> = &'a [(&'a str, u64)];

fn cases(rows: &[(Values<'_>, Values<'_>)]) -> Vec<Case> {
    rows.iter()
        .map(|(ins, exp)| Case {
            inputs: ins
                .iter()
                .map(|(k, v)| ((*k).to_string(), *v))
                .collect::<BTreeMap<_, _>>(),
            expect: exp.iter().map(|(k, v)| ((*k).to_string(), *v)).collect(),
            repeat: None,
        })
        .collect()
}

fn run(lib: &Library, chip: &str, c: &[Case]) {
    let def = lib.get(chip).expect("chip");
    let r = run_cases(lib, def, c, Some("CLK"), DBL).expect("run");
    assert_eq!(r.failed, 0, "{chip}: {:?}", r.results);
}

#[test]
fn flip_flops_registers_and_counters() {
    let lib = library();
    run(
        &lib,
        "DFF",
        &cases(&[
            (&[("D", 1)], &[("Q", 1)]),
            (&[("D", 0)], &[("Q", 0)]),
            (&[], &[("Q", 0)]),
        ]),
    );
    run(
        &lib,
        "REG8",
        &cases(&[
            (&[("RESET", 1)], &[("Q", 0)]),
            (&[("RESET", 0), ("D", 0xA5), ("LOAD", 1)], &[("Q", 0xA5)]),
            (&[("D", 0x3C), ("LOAD", 0)], &[("Q", 0xA5)]),
            (&[("LOAD", 1)], &[("Q", 0x3C)]),
        ]),
    );
    let mut c = cases(&[
        (&[("RESET", 1)], &[("Q", 0)]),
        (&[("RESET", 0), ("INC", 1)], &[("Q", 1)]),
    ]);
    c.push(Case {
        repeat: Some(4),
        expect: [("Q".to_string(), 5)].into(),
        ..Case::default()
    });
    c.extend(cases(&[
        (&[("D", 0xFFFF), ("LOAD", 1)], &[("Q", 0xFFFF)]),
        (&[("LOAD", 0)], &[("Q", 0)]),
    ]));
    run(&lib, "COUNTER16", &c);
}
