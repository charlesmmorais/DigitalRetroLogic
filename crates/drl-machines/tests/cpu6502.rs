//! The 6502 instruction-set simulator against Klaus Dormann's functional
//! test (`6502_functional_test.bin` from
//! github.com/Klaus2m5/6502_65C02_functional_tests, GPL-3).
//!
//! The file is not in the repository: put it in `media/cpu_tests/`. It is
//! checked against its SHA-256 before it runs; a missing file passes with a
//! note. The test loops on itself where it fails (`JMP *`); it passes when
//! it loops at 3469h.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use std::path::PathBuf;

use drl_machines::sha256;
use drl_parts::mos6502::{Bus, Mos6502};

const FILE: &str = "6502_functional_test.bin";
const SHA256: &str = "fa12bfc761e6f9057e4cc01a665a7b800ff01ae91f598af1e39a1201d01953fd";
const SUCCESS: u16 = 0x3469;

struct Ram(Vec<u8>);

impl Bus for Ram {
    fn read(&mut self, a: u16) -> u8 {
        self.0[usize::from(a)]
    }
    fn write(&mut self, a: u16, v: u8) {
        self.0[usize::from(a)] = v;
    }
}

#[test]
fn klaus_dormann_functional_test() {
    let dir = std::env::var_os("DRL_CPU_TESTS").map_or_else(
        || PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../media/cpu_tests"),
        PathBuf::from,
    );
    let Ok(image) = std::fs::read(dir.join(FILE)) else {
        eprintln!("note: {FILE} not found; test skipped");
        return;
    };
    assert_eq!(sha256::hex(&image), SHA256, "{FILE} is not the expected file");
    let mut ram = Ram(image);
    let mut cpu = Mos6502::new();
    cpu.pc = 0x0400;
    let mut last = 0xFFFF;
    let mut instructions = 0u64;
    loop {
        let pc = cpu.pc;
        cpu.step(&mut ram);
        instructions += 1;
        if let Some(op) = cpu.jammed {
            panic!("undocumented opcode {op:02X} at {pc:04X}");
        }
        if cpu.pc == pc && pc == last {
            break;
        }
        last = pc;
        assert!(instructions < 200_000_000, "runaway at {pc:04X}");
    }
    println!(
        "{instructions} instructions, {} cycles; trapped at {:04X}",
        cpu.cycles, cpu.pc
    );
    assert_eq!(
        cpu.pc, SUCCESS,
        "the test failed at {:04X} (see 6502_functional_test.lst); A={:02X} X={:02X} Y={:02X} P={:02X}",
        cpu.pc, cpu.a, cpu.x, cpu.y, cpu.p
    );
}
