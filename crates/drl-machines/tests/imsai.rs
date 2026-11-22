//! The IMSAI 8080 boots CP/M from its FIF floppy interface through the
//! MPU-A's ROM, as on the machine: power up (the ROM's jump-start), RUN.
//!
//! The ROM and the disks are not in the repository: put `mpu-a-rom.hex`,
//! `cpm22.dsk` and `imsai-cpm13.dsk` (from z80pack's `imsaisim`) in
//! `media/imsai/`. Tests whose files are missing pass with a note.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use std::path::PathBuf;

use drl_machines::altair::{Switch, hex_image};
use drl_machines::imsai::{Imsai, ROM_BASE};

fn media(name: &str) -> Option<Vec<u8>> {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../media/imsai")
        .join(name);
    std::fs::read(&p).ok().or_else(|| {
        eprintln!("note: media/imsai/{name} not found; test skipped");
        None
    })
}

fn settle(m: &mut Imsai, max: u64) -> String {
    let mut out = Vec::new();
    let (mut quiet, mut ran) = (0, 0);
    while ran < max && quiet < 30 {
        ran += m.run(200_000);
        let o = m.take_output();
        if o.is_empty() && m.keys_waiting() == 0 {
            quiet += 1;
        } else {
            quiet = 0;
            out.extend(o);
        }
    }
    String::from_utf8_lossy(&out).replace('\r', "")
}

fn boot(disk: &str) -> Option<Imsai> {
    let rom = media("mpu-a-rom.hex")?;
    let image = media(disk)?;
    let (start, rom) = hex_image(&String::from_utf8_lossy(&rom)).expect("ROM hex");
    assert_eq!(usize::from(start), ROM_BASE);
    let mut m = Imsai::new(Some(rom));
    m.fif.mount(0, image);
    m.press(Switch::Run);
    Some(m)
}

#[test]
fn cp_m_2_2_boots_from_the_fif() {
    let Some(mut m) = boot("cpm22.dsk") else { return };
    let banner = settle(&mut m, 100_000_000);
    assert!(banner.contains("CP/M"), "{banner:?}");
    assert!(banner.trim_end().ends_with('>'), "{banner:?}");
    m.type_bytes(b"DIR\r");
    let dir = settle(&mut m, 100_000_000);
    assert!(dir.contains("COM"), "{dir:?}");
    println!("{banner}{dir}");
}

#[test]
fn imsai_cp_m_1_3_boots() {
    let Some(mut m) = boot("imsai-cpm13.dsk") else { return };
    let banner = settle(&mut m, 100_000_000);
    assert!(banner.trim_end().ends_with('>'), "{banner:?}");
    m.type_bytes(b"DIR\r");
    let dir = settle(&mut m, 100_000_000);
    assert!(dir.contains("COM"), "{dir:?}");
    println!("{banner}{dir}");
}
