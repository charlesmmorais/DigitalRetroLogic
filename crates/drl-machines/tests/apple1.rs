//! The Apple I with the Woz Monitor and Integer BASIC, on the simulated
//! 6502 and on the transistor-level one.
//!
//! The ROMs are Apple's and the netlist is CC BY-NC-SA: none is in the
//! repository. Put `wozmon.bin` (256 bytes) and `apple1basic.bin` (4 KiB)
//! in `media/apple1/`, and the Visual 6502 files in `media/visual6502/`;
//! tests whose files are missing pass with a note.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use std::path::PathBuf;

use drl_machines::apple1::{Apple1, BASIC};
use drl_machines::sha256;

const WOZMON_SHA: &str = "e5af0d1c4057bd8e0ef5cb069c208ff7cc0984a7dff53b12c5cf119de8cb5c25";
const BASIC_SHA: &str = "bf80009454610a1066489da635a8afb51ad42442d307251896a53bedbeaadd46";

fn media(rel: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../media").join(rel)
}

fn rom(name: &str, sha: &str) -> Option<Vec<u8>> {
    match std::fs::read(media("apple1").join(name)) {
        Ok(b) => {
            assert_eq!(sha256::hex(&b), sha, "{name} is not the expected file");
            Some(b)
        }
        Err(_) => {
            eprintln!("note: media/apple1/{name} not found; test skipped");
            None
        }
    }
}

#[test]
fn the_woz_monitor_examines_memory() {
    let Some(mon) = rom("wozmon.bin", WOZMON_SHA) else {
        return;
    };
    let mut a = Apple1::new(&mon);
    let boot = a.run_until_idle(200_000);
    assert_eq!(boot, "\\\n", "the monitor's prompt");
    a.type_str("FF00.FF07\n");
    let out = a.run_until_idle(2_000_000);
    assert!(out.contains("FF00: D8 58 A0 7F 8C 12 D0 A9"), "{out:?}");
    // Deposit a program and run it: LDA #'A'; JSR ECHO; JMP $FF1F (back to the monitor).
    a.type_str("300: A9 C1 20 EF FF 4C 1F FF\n300R\n");
    let out = a.run_until_idle(2_000_000);
    // R prints the first byte, then the program prints its A.
    assert!(out.contains("0300: A9A"), "{out:?}");
}

#[test]
fn integer_basic_runs() {
    let (Some(mon), Some(basic)) = (rom("wozmon.bin", WOZMON_SHA), rom("apple1basic.bin", BASIC_SHA)) else {
        return;
    };
    let mut a = Apple1::new(&mon);
    a.load(BASIC, &basic);
    a.run_until_idle(200_000);
    a.type_str("E000R\n");
    let out = a.run_until_idle(5_000_000);
    assert!(out.ends_with('>'), "BASIC's prompt: {out:?}");
    a.type_str("PRINT 12*12\n10 FOR I=1 TO 5\n20 PRINT I*I;\n30 NEXT I\nRUN\n");
    let out = a.run_until_idle(20_000_000);
    assert!(out.contains("144"), "{out:?}");
    assert!(out.contains("1491625"), "{out:?}");
}

/// About half a minute in release: `cargo test --release -p drl-machines
/// --test apple1 -- --include-ignored`.
#[test]
#[ignore = "slow: the 6502 at transistor level"]
fn the_woz_monitor_on_the_transistor_level_6502() {
    let Some(mon) = rom("wozmon.bin", WOZMON_SHA) else {
        return;
    };
    let mut t = match Apple1::with_transistors(&mon, &media("visual6502")) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("note: no Visual 6502 netlist ({e}); test skipped");
            return;
        }
    };
    let mut s = Apple1::new(&mon);
    // The same session on both: the same screen.
    for keys in ["", "FF00.FF07\n", "300: A9 C1 20 EF FF 4C 1F FF\n300R\n"] {
        t.type_str(keys);
        s.type_str(keys);
        let got = t.run_until_idle(400_000);
        let want = s.run_until_idle(400_000);
        assert_eq!(got, want, "after typing {keys:?}");
    }
    println!("{} cycles on the transistor-level 6502", t.cycles);
}
