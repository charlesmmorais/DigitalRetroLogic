//! FOCAL,1969 on the PDP-8/E: loaded from its BIN tape, started at 0200,
//! used at the teletype.
//!
//! The tape (`dec-08-ajae-pb`, FOCAL,1969 + INIT, from bitsavers.org) is
//! DEC's and is not in the repository: put it in `media/pdp8/`. The test
//! passes with a note when it is missing.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use std::path::PathBuf;

use drl_machines::pdp8::Machine;

/// Types `line` at the next prompt and returns what FOCAL answers, up to
/// its next prompt.
fn ask(m: &mut Machine, line: &str) -> String {
    let mut out = String::new();
    if !line.is_empty() {
        m.type_str(line);
        m.type_str("\n");
    }
    for _ in 0..2000 {
        m.run_for(10_000_000);
        out.push_str(&m.take_output());
        if m.keys_waiting() == 0 && out.trim_end().ends_with('*') && (line.is_empty() || out.len() > line.len()) {
            break;
        }
    }
    out
}

#[test]
fn focal_1969_computes() {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../media/pdp8/dec-08-ajae-pb");
    let Ok(tape) = std::fs::read(&p) else {
        eprintln!("note: media/pdp8/dec-08-ajae-pb not found; test skipped");
        return;
    };
    let mut m = Machine::new(8);
    assert!(m.load_tape(&tape).expect("tape") > 3000);
    m.start(0o200);
    let prompt = ask(&mut m, "");
    assert!(prompt.trim_end().ends_with('*'), "{prompt:?}");
    assert!(ask(&mut m, "TYPE FSQT(2),!").contains("1.4142"));
    ask(&mut m, "1.1 FOR I=1,5; TYPE I*I,!");
    ask(&mut m, "1.2 TYPE \"HELLO FROM 1969\",!");
    let out = ask(&mut m, "GO");
    for v in ["1.0000", "4.0000", "9.0000", "16.0000", "25.0000", "HELLO FROM 1969"] {
        assert!(out.contains(v), "{out:?}");
    }
    assert!(ask(&mut m, "TYPE FSIN(1),FEXP(1),!").contains("0.8415"));
}
