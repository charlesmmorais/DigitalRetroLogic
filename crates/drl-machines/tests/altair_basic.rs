//! Milestone 1: Altair 8K BASIC 3.2 on the Altair 8800, loaded as in 1975:
//! the bootloader keyed in on the front panel, sense switches A11 and A10
//! up (console on the 88-2SIO), RUN, and the paper tape read through the
//! console port; then a conversation with BASIC at the terminal.
//!
//! The tape and loader are not in the repository. Put
//! `8K BASIC Ver 3-2.tap` and `LDR8K32.HEX` (from Mike Douglas's archive at
//! deramp.com) in `media/altair/` (or the folder in `DRL_ALTAIR_MEDIA`).
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use std::path::PathBuf;

use drl_machines::altair::{Altair, CLOCK_HZ, Switch, hex_image};
use drl_machines::sha256;

const TAPE_SHA256: &str = "677fbb00c53c843a98f4272f26ab93e3e236805f2f3a1b3645f0c7ef68c668f4";
const LOADER_SHA256: &str = "bd4dd80a6045ae4de0871d56bb6d748221608ebe67912d14b12c6ebf0e4c8caa";

fn media(name: &str, sha: &str) -> Option<Vec<u8>> {
    let dir = std::env::var_os("DRL_ALTAIR_MEDIA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../media/altair"));
    let Ok(bytes) = std::fs::read(dir.join(name)) else {
        eprintln!("note: {name} not found in {}; test skipped", dir.display());
        return None;
    };
    assert_eq!(sha256::hex(&bytes), sha, "{name} is not the expected file");
    Some(bytes)
}

/// Runs until the console has printed `want` (or `max_seconds` of 2 MHz time pass).
fn until(m: &mut Altair, screen: &mut String, want: &str, max_seconds: u64) {
    let mut t = 0;
    while t < max_seconds * CLOCK_HZ {
        t += m.run(CLOCK_HZ / 100).max(1);
        screen.push_str(&String::from_utf8_lossy(&m.take_output()));
        if screen.contains(want) {
            return;
        }
        if m.cpu.halted && !m.cpu.inte {
            break;
        }
    }
    panic!("waited {max_seconds} s for {want:?}; the screen shows:\n{screen}");
}

fn answer(m: &mut Altair, screen: &mut String, text: &str, want: &str) {
    screen.clear();
    let mut bytes = text.as_bytes().to_vec();
    bytes.push(b'\r');
    assert!(m.type_bytes(&bytes));
    until(m, screen, want, 30);
}

/// Keys in the loader, sets the sense switches, runs and feeds the tape;
/// returns once BASIC asks MEMORY SIZE.
fn boot(ram: usize) -> Option<(Altair, String)> {
    let (Some(tape), Some(loader)) = (
        media("8K BASIC Ver 3-2.tap", TAPE_SHA256),
        media("LDR8K32.HEX", LOADER_SHA256),
    ) else {
        return None;
    };
    let (start, boot) = hex_image(std::str::from_utf8(&loader).expect("text")).expect("hex");
    assert_eq!((start, boot.len()), (0, 28));
    let mut m = Altair::new(ram);
    // Key in the 26-byte loader (and its 2-byte stack word) at 0000h.
    m.key_in(0x0000, &boot);
    for (i, &b) in boot.iter().enumerate() {
        assert_eq!(m.mem[i], b, "deposited byte {i}");
    }
    // Sense switches A11 and A10 up: the console is on the 2SIO.
    m.switches = 0x0C00;
    m.press(Switch::Run);
    assert!(m.type_bytes(&tape), "the tape goes into the reader");
    let mut screen = String::new();
    until(&mut m, &mut screen, "MEMORY SIZE?", 60);
    Some((m, screen))
}

#[test]
fn eight_k_basic_from_the_front_panel() {
    let Some((mut m, mut screen)) = boot(drl_machines::altair::DEFAULT_RAM) else {
        return;
    };
    answer(&mut m, &mut screen, "", "TERMINAL WIDTH?");
    answer(&mut m, &mut screen, "", "WANT SIN-COS-TAN-ATN?");
    answer(&mut m, &mut screen, "Y", "OK");
    println!("{screen}");
    assert!(screen.contains("BYTES FREE"), "{screen}");
    assert!(screen.contains("BASIC VERSION 3.2"), "{screen}");

    answer(&mut m, &mut screen, "PRINT 2+2", "OK");
    assert!(screen.contains(" 4 "), "{screen}");

    for line in ["10 FOR I=1 TO 5", "20 PRINT I, I*I, SQR(I)", "30 NEXT I"] {
        answer(
            &mut m,
            &mut screen,
            line,
            "
",
        );
    }
    answer(&mut m, &mut screen, "RUN", "OK");
    println!("{screen}");
    assert!(
        screen.contains(" 5 ") && screen.contains(" 25 ") && screen.contains("2.23607"),
        "{screen}"
    );

    answer(&mut m, &mut screen, "PRINT SIN(1)", "OK");
    assert!(screen.contains(".841471"), "{screen}");
}

#[test]
fn full_64k_with_memory_size_given() {
    let Some((mut m, mut screen)) = boot(65536) else {
        return;
    };
    answer(&mut m, &mut screen, "61440", "TERMINAL WIDTH?");
    answer(&mut m, &mut screen, "72", "WANT SIN-COS-TAN-ATN?");
    answer(&mut m, &mut screen, "N", "OK");
    assert!(screen.contains("BYTES FREE"), "{screen}");
    answer(&mut m, &mut screen, "PRINT 6*7", "OK");
    assert!(screen.contains(" 42 "), "{screen}");
}
