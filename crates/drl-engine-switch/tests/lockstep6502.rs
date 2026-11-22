//! The transistor-level 6502 (Visual 6502 netlist) against the 6502
//! instruction-set simulator, access by access: every instruction makes
//! the same reads and writes, at the same addresses, with the same data, in
//! the same order and so in the same number of cycles.
//!
//! The netlist and the test program are not in the repository: put the
//! Visual 6502 files in `media/visual6502/` and Klaus Dormann's
//! `6502_functional_test.bin` in `media/cpu_tests/`; tests whose files are
//! missing pass with a note. `DRL_LOCKSTEP=n` runs `n` instructions of the
//! functional test (default 2 000; the whole test is 30 million).
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use std::path::PathBuf;

use drl_engine_switch::visual6502::{Access, Cpu6502, Memory};
use drl_parts::mos6502::{Bus, Mos6502};

fn media(rel: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../media").join(rel)
}

struct Ram {
    m: Vec<u8>,
    log: Vec<Access>,
}

impl Memory for Ram {
    fn read(&mut self, a: u16) -> u8 {
        self.m[usize::from(a)]
    }
    fn write(&mut self, a: u16, v: u8) {
        self.m[usize::from(a)] = v;
    }
}

impl Bus for Ram {
    fn read(&mut self, a: u16) -> u8 {
        let v = self.m[usize::from(a)];
        self.log.push(Access {
            addr: a,
            data: v,
            read: true,
            sync: self.log.is_empty(),
        });
        v
    }
    fn write(&mut self, a: u16, v: u8) {
        self.m[usize::from(a)] = v;
        self.log.push(Access {
            addr: a,
            data: v,
            read: false,
            sync: false,
        });
    }
}

fn chip() -> Option<Cpu6502> {
    let dir = media("visual6502");
    match Cpu6502::load(&dir) {
        Ok(c) => Some(c),
        Err(e) => {
            eprintln!("note: Visual 6502 netlist not loaded ({e}); test skipped");
            None
        }
    }
}

/// Runs `image` (reset vector set to `start`) on both for `n` instructions.
fn lockstep(mut image: Vec<u8>, start: u16, n: usize) {
    let Some(mut t) = chip() else { return };
    image[0xFFFC] = start as u8;
    image[0xFFFD] = (start >> 8) as u8;
    let mut tm = Ram {
        m: image.clone(),
        log: Vec::new(),
    };
    let mut im = Ram {
        m: image,
        log: Vec::new(),
    };
    let begin = std::time::Instant::now();
    t.reset(&mut tm);
    // Run the reset sequence (it raises SYNC once on its first cycle) up to
    // the first opcode fetch after the vector is read.
    let mut vector_read = false;
    let mut next = loop {
        let a = t.cycle(&mut tm).expect("an access per cycle");
        if a.sync && vector_read {
            break a;
        }
        vector_read |= a.addr == 0xFFFD;
        assert!(t.cycles < 20, "no opcode fetch after reset");
    };
    assert_eq!(next.addr, start, "the reset vector");
    let mut cpu = Mos6502::new();
    let (a, x, y, s, p, _) = t.registers();
    (cpu.a, cpu.x, cpu.y, cpu.s, cpu.p, cpu.pc) = (a, x, y, s, p | 0x20, start);
    for k in 0..n {
        // The chip: this fetch and the accesses up to the next fetch.
        let mut chip_accesses = vec![next];
        loop {
            let a = t.cycle(&mut tm).expect("an access per cycle");
            if a.sync {
                next = a;
                break;
            }
            chip_accesses.push(a);
            assert!(
                chip_accesses.len() < 10,
                "instruction {k}: no fetch after {chip_accesses:?}"
            );
        }
        im.log.clear();
        let pc = cpu.pc;
        cpu.step(&mut im);
        assert!(cpu.jammed.is_none(), "undocumented opcode at {pc:04X}");
        assert_eq!(
            im.log, chip_accesses,
            "instruction {k} at {pc:04X}: simulator (left) and transistors (right) differ"
        );
    }
    let secs = begin.elapsed().as_secs_f64();
    println!(
        "{n} instructions, {} cycles identical; {:.0} cycles/s at transistor level ({} transistors)",
        t.cycles,
        t.cycles as f64 / secs,
        t.sim().transistors()
    );
}

#[test]
fn transistors_and_simulator_agree_on_the_functional_test() {
    let Ok(image) = std::fs::read(media("cpu_tests/6502_functional_test.bin")) else {
        eprintln!("note: 6502_functional_test.bin not found; test skipped");
        return;
    };
    let n = std::env::var("DRL_LOCKSTEP")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(2000);
    lockstep(image, 0x0400, n);
}

#[test]
fn decimal_mode_and_interrupt_free_code_agree() {
    // SED, ADC and SBC over many BCD values, PHP/PLP, JSR/RTS, (zp),Y and abs,X
    // across pages, BIT, branches both ways.
    let mut img = vec![0u8; 0x10000];
    let prog: &[u8] = &[
        0xA2, 0x00, // LDX #0
        0xF8, // SED
        0x8A, // loop: TXA
        0x18, // CLC
        0x69, 0x19, // ADC #$19
        0x08, // PHP
        0x95, 0x10, // STA $10,X
        0x38, // SEC
        0xE9, 0x27, // SBC #$27
        0x28, // PLP
        0x9D, 0xF0, 0x20, // STA $20F0,X (crosses into 21xx)
        0xBD, 0xF0, 0x20, // LDA $20F0,X
        0x24, 0x10, // BIT $10
        0x20, 0x40, 0x02, // JSR $0240
        0xE8, // INX
        0xD0, 0xE5, // BNE loop
        0xD8, // CLD
        0x4C, 0x1E, 0x02, // JMP * (021E)
    ];
    img[0x0200..0x0200 + prog.len()].copy_from_slice(prog);
    // $0240: LDY #3; LDA ($30),Y; RTS with ($30) = $20FE.
    img[0x0240..0x0246].copy_from_slice(&[0xA0, 0x03, 0xB1, 0x30, 0x60, 0xEA]);
    img[0x30] = 0xFE;
    img[0x31] = 0x20;
    lockstep(img, 0x0200, 1500);
}
