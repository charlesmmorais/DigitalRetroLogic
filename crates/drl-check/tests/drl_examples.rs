//! `examples/drl/basics.drl`: DRL's own features, checked.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use std::collections::BTreeMap;

use drl_check::{Case, run_cases, verify};
use drl_core::Library;
use drl_engine_compiled::Options;
use drl_format::{Dialect, compile};

fn library() -> Library {
    let path = format!("{}/../../examples/drl/basics.drl", env!("CARGO_MANIFEST_DIR"));
    let src = std::fs::read_to_string(path).expect("example");
    let mut lib = Library::new();
    for c in compile(&src, &lib, Dialect::Drl).unwrap_or_else(|e| panic!("{e:?}")) {
        lib.insert(c);
    }
    lib
}

fn holds(lib: &Library, chip: &str, rule: &str) -> &'static str {
    let r = verify(lib, lib.get(chip).expect("chip"), rule, 3, Options::default()).expect("verify");
    assert_eq!((r.failed, r.passed), (0, r.combinations), "{chip}: {:?}", r.failures);
    r.engine
}

#[test]
fn combinational_examples() {
    let lib = library();
    assert_eq!(holds(&lib, "ADD8", "S + 256*COUT == X + Y + CIN"), "bit-parallel");
    assert_eq!(holds(&lib, "WIRED_AND", "Y == A & B"), "compiled");
    holds(&lib, "BUS2", "Y == select(SEL, B, A)");
}

fn case(ins: &[(&str, u64)], exp: &[(&str, u64)]) -> Case {
    Case {
        inputs: ins
            .iter()
            .map(|(k, v)| ((*k).to_string(), *v))
            .collect::<BTreeMap<_, _>>(),
        expect: exp.iter().map(|(k, v)| ((*k).to_string(), *v)).collect(),
        repeat: None,
    }
}

#[test]
fn counter_and_memory() {
    let lib = library();
    let cases = vec![
        case(&[("RESET", 1)], &[("Q", 0)]),
        case(&[("RESET", 0)], &[("Q", 1)]),
        Case {
            repeat: Some(254),
            expect: [("Q".to_string(), 255)].into(),
            ..Case::default()
        },
        case(&[], &[("Q", 0)]),
        case(&[("D", 0x80), ("LOAD", 1)], &[("Q", 0x80)]),
    ];
    let r = run_cases(
        &lib,
        lib.get("COUNTER8").expect("chip"),
        &cases,
        Some("CLK"),
        Options::default(),
    )
    .expect("run");
    assert_eq!(r.failed, 0, "{:?}", r.results);

    let cases = vec![
        case(&[("ADDR", 5), ("DATA", 0x11), ("WE", 1)], &[("OUT", 0x11)]),
        case(&[("DATA", 0x22)], &[("OUT", 0x22), ("LAST", 0x11)]),
        case(&[("WE", 0), ("ADDR", 5)], &[("OUT", 0x22), ("LAST", 0x22)]),
    ];
    let r = run_cases(
        &lib,
        lib.get("MEM_REG").expect("chip"),
        &cases,
        Some("CLK"),
        Options::default(),
    )
    .expect("run");
    assert_eq!(r.failed, 0, "{:?}", r.results);
}

#[test]
fn conflicts_are_reported() {
    let lib = library();
    let cases = vec![case(&[("A", 0x0F), ("B", 0xF0), ("SEL", 0)], &[("Y", 0x0F)])];
    let r = run_cases(&lib, lib.get("BUS2").expect("chip"), &cases, None, Options::default()).expect("run");
    assert_eq!((r.failed, r.conflicts), (0, 0));
    // Both drivers on at once: X bits where they disagree, and a conflict.
    let src = "chip CLASH\n in A:4, B:4\n out Y:4\n wire TRISTATE(A, 1) -> Y\n wire TRISTATE(B, 1) -> Y\nend\n";
    let chips = compile(src, &lib, Dialect::Drl).expect("compile");
    let r = run_cases(
        &lib,
        &chips[0],
        &[case(&[("A", 0b0011), ("B", 0b0101)], &[])],
        None,
        Options::default(),
    )
    .expect("run");
    assert!(r.conflicts > 0);
    assert_eq!(r.results[0].outputs["Y"], None, "x where the drivers disagree");
}

#[test]
fn errors_explain_themselves() {
    let lib = library();
    let bad = |src: &str| -> String {
        let e = compile(src, &lib, Dialect::Drl).expect_err("should fail");
        e.iter().map(ToString::to_string).collect::<Vec<_>>().join("\n")
    };
    let e = bad("chip W\n in A:8\n out Y:4\n Y = NOT(A)\nend");
    assert!(e.contains("4:") && e.contains("width mismatch"), "{e}");
    let e = bad("chip W\n in A\n out Y\n Y = FOO(A)\nend");
    assert!(e.contains("unknown chip 'FOO'"), "{e}");
    let e = bad("chip W\n in A\n out Y\n Y = a\nend");
    assert!(e.contains("did you mean 'A'"), "{e}");
    let e = bad("chip AND\n in A\n out Y\n Y = A\nend");
    assert!(e.contains("built-in"), "{e}");
    let e = bad("chip W\n in A:8\n out Y\n Y = A[8]\nend");
    assert!(e.contains("out of range"), "{e}");
    let e = bad("chip W\n in A:8\n out Y:8\n Y = AND(A, 300)\nend");
    assert!(e.contains("does not fit"), "{e}");
}
