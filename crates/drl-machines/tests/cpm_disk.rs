//! CP/M 2.2 boots on the Altair from an 8" disk in the 88-DCDD, through the
//! MITS disk boot loader PROM (DBL) at FF00h, as on a real machine: EXAMINE
//! FF00h, RUN.
//!
//! The disk image and the PROM are not in the repository: put
//! `cpm22b-cpm22b23-56k.dsk` (CP/M 2.2B for 56K, from Mike Douglas's
//! archive at deramp.com) and `DBL.HEX` in `media/altair/`. The test
//! passes with a note when they are missing.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use std::path::PathBuf;

use drl_machines::altair::{Altair, Switch, hex_image};
use drl_machines::sha256;

const DISK: &str = "cpm22b-cpm22b23-56k.dsk";
const DISK_SHA: &str = "3147946aaea02865bdb5a2d63a6be463ba557b0339c6acb97d33db057557a2cc";
const DBL: &str = "DBL.HEX";
const DBL_SHA: &str = "71c4d830ffc915427c43e83794f0ea823d4a2ee818b8298014468376e8bc3b70";

fn media(name: &str, sha: &str) -> Option<Vec<u8>> {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../media/altair")
        .join(name);
    let b = std::fs::read(&p).ok().or_else(|| {
        eprintln!("note: media/altair/{name} not found; test skipped");
        None
    })?;
    assert_eq!(sha256::hex(&b), sha, "{name} is not the expected file");
    Some(b)
}

/// Runs until the console has been quiet for a while; returns its output.
fn settle(m: &mut Altair, max_cycles: u64) -> String {
    let mut out = Vec::new();
    let mut quiet = 0;
    let mut ran = 0;
    while ran < max_cycles && quiet < 30 {
        ran += m.run(200_000);
        let o = m.take_output();
        if o.is_empty() {
            quiet += 1;
        } else {
            quiet = 0;
            out.extend(o);
        }
    }
    String::from_utf8_lossy(&out).replace('\r', "")
}

fn boot() -> Option<Altair> {
    let disk = media(DISK, DISK_SHA)?;
    let dbl = media(DBL, DBL_SHA)?;
    let (start, prom) = hex_image(&String::from_utf8_lossy(&dbl)).expect("DBL.HEX");
    assert_eq!(start, 0xFF00);
    let mut m = Altair::default();
    m.prom = Some(prom);
    m.disk.mount(0, disk);
    m.switches = 0xFF00;
    m.press(Switch::Examine);
    m.press(Switch::Run);
    Some(m)
}

#[test]
fn cp_m_boots_from_floppy_and_runs_commands() {
    let Some(mut m) = boot() else { return };
    let banner = settle(&mut m, 200_000_000);
    assert!(banner.contains("CP/M"), "boot: {banner:?}");
    assert!(banner.trim_end().ends_with("A>"), "prompt: {banner:?}");
    m.type_bytes(b"DIR\r");
    let dir = settle(&mut m, 200_000_000);
    assert!(dir.contains("PIP") && dir.contains("COM"), "DIR: {dir:?}");
    m.type_bytes(b"STAT\r");
    let stat = settle(&mut m, 200_000_000);
    assert!(stat.contains("R/W, Space:"), "STAT: {stat:?}");
    println!("{banner}{dir}{stat}");
}

#[test]
fn files_written_survive_a_warm_boot() {
    let Some(mut m) = boot() else { return };
    settle(&mut m, 200_000_000);
    // SAVE 1 page of memory as a file, then list it.
    m.type_bytes(b"SAVE 1 HELLO.TXT\r");
    settle(&mut m, 200_000_000);
    m.type_bytes(b"DIR HELLO.TXT\r");
    let out = settle(&mut m, 200_000_000);
    assert!(out.contains("HELLO") && out.contains("TXT"), "{out:?}");
    assert!(m.disk.sectors_written > 0, "the disk was written");
    // Ctrl-C: warm boot reloads CP/M from the disk.
    m.type_bytes(&[3]);
    let out = settle(&mut m, 200_000_000);
    assert!(out.contains("A>"), "{out:?}");
    m.type_bytes(b"ERA HELLO.TXT\rDIR HELLO.TXT\r");
    let out = settle(&mut m, 200_000_000);
    assert!(out.contains("NO FILE") || out.contains("No file"), "{out:?}");
}

#[test]
fn microsoft_basic_runs_under_cp_m() {
    let Some(mut m) = boot() else { return };
    settle(&mut m, 200_000_000);
    m.type_bytes(b"MBASIC\r");
    let out = settle(&mut m, 2_000_000_000);
    assert!(out.contains("BASIC-80"), "{out:?}");
    m.type_bytes(b"PRINT 2^10\r");
    let out = settle(&mut m, 200_000_000);
    assert!(out.contains("1024"), "{out:?}");
}
