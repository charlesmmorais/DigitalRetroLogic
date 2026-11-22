//! Just enough CP/M to run 8080 test programs: a `.COM` file loaded at
//! 0100h on a bare 8080 with 64 KiB of RAM, and the two BDOS calls they
//! print with (2: a character, 9: a `$`-terminated string). A jump to 0000h
//! (warm boot) ends the run.

use drl_parts::i8080::{Bus, Cpu};

/// Where a `.COM` program is loaded.
pub const TPA: u16 = 0x0100;
/// Top of the memory a program may use (BDOS address in 0006h).
pub const BDOS_TOP: u16 = 0xF000;
/// Most output kept from one run.
pub const MAX_OUTPUT: usize = 1 << 20;

/// 64 KiB of RAM with no I/O.
pub struct Ram(pub Vec<u8>);

impl Bus for Ram {
    fn read(&mut self, addr: u16) -> u8 {
        self.0.get(usize::from(addr)).copied().unwrap_or(0xFF)
    }

    fn write(&mut self, addr: u16, value: u8) {
        if let Some(m) = self.0.get_mut(usize::from(addr)) {
            *m = value;
        }
    }

    fn input(&mut self, _port: u8) -> u8 {
        0xFF
    }

    fn output(&mut self, _port: u8, _value: u8) {}
}

/// How a run ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stop {
    /// The program jumped to 0000h (warm boot): finished.
    WarmBoot,
    /// `HLT` with interrupts disabled.
    Halted,
    /// The instruction budget ran out.
    Budget,
}

/// The result of [`run_com`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Run {
    /// Everything the program printed.
    pub output: String,
    /// Why it stopped.
    pub stop: Stop,
    /// Instructions run.
    pub instructions: u64,
    /// T-states run (at 2 MHz, `cycles / 2e6` seconds).
    pub cycles: u64,
}

/// 64 KiB holding `program` at 0100h, with the warm-boot and BDOS entry
/// points the runners trap.
///
/// # Errors
/// If the program does not fit between 0100h and the BDOS.
pub fn memory_image(program: &[u8]) -> Result<Ram, String> {
    let room = usize::from(BDOS_TOP - TPA);
    if program.is_empty() || program.len() > room {
        return Err(format!(
            "a .COM file holds 1 to {room} bytes; this one has {}",
            program.len()
        ));
    }
    let mut ram = Ram(vec![0; 65536]);
    let start = usize::from(TPA);
    if let Some(dst) = ram.0.get_mut(start..start + program.len()) {
        dst.copy_from_slice(program);
    }
    // 0000h: warm boot (trapped). 0005h: BDOS entry (trapped, then RET);
    // 0006h: the BDOS address, which programs use as the top of memory.
    let [lo, hi] = BDOS_TOP.to_le_bytes();
    for (a, v) in [(0usize, 0x76u8), (5, 0xC9), (6, lo), (7, hi)] {
        if let Some(m) = ram.0.get_mut(a) {
            *m = v;
        }
    }
    Ok(ram)
}

/// The BDOS call the registers ask for (2: print E; 9: print the string at
/// DE up to `$`), appended to `out`.
pub fn bdos(cpu: &Cpu, ram: &mut Ram, out: &mut Vec<u8>) {
    match cpu.c {
        2 => out.push(cpu.e),
        9 => {
            let mut a = cpu.de();
            for _ in 0..u16::MAX {
                let ch = ram.read(a);
                if ch == b'$' {
                    break;
                }
                out.push(ch);
                a = a.wrapping_add(1);
            }
        }
        _ => {}
    }
    out.truncate(MAX_OUTPUT);
}

/// Port the [`bios_image`] BDOS prints on.
pub const CONSOLE_PORT: u8 = 0x01;

/// A 64 KiB image for running a `.COM` program on a real (pin- or
/// gate-level) 8080 with no traps: `program` at 0100h; a boot loader at
/// F040h, reached from RESET by `JMP F040h` at 0000h, that sets SP and jumps
/// to 0100h the first time and halts the second (a warm boot ends the run);
/// a BDOS at F000h (reached by `CALL 5`) that prints with `OUT 1`
/// (functions 2 and 9).
pub fn bios_image(program: &[u8]) -> Vec<u8> {
    let mut m = vec![0u8; 65536];
    let start = usize::from(TPA);
    let end = (start + program.len()).min(0xF000);
    if let (Some(dst), Some(src)) = (m.get_mut(start..end), program.get(..end - start)) {
        dst.copy_from_slice(src);
    }
    #[rustfmt::skip]
    let low: [(usize, &[u8]); 2] = [
        (0x0000, &[0xC3, 0x40, 0xF0]), // JMP F040
        (0x0005, &[0xC3, 0x00, 0xF0]), // JMP F000 (CALL 5); 0006h holds F000h, the top of memory
    ];
    #[rustfmt::skip]
    let bdos: [u8; 24] = [
        0x79,             // F000 MOV A,C
        0xFE, 0x02,       // F001 CPI 2
        0xCA, 0x14, 0xF0, // F003 JZ F014
        0xFE, 0x09,       // F006 CPI 9
        0xC0,             // F008 RNZ
        0x1A,             // F009 LDAX D
        0xFE, b'$',       // F00A CPI '$'
        0xC8,             // F00C RZ
        0xD3, 0x01,       // F00D OUT 1
        0x13,             // F00F INX D
        0xC3, 0x09, 0xF0, // F010 JMP F009
        0x00,             // F013
        0x7B,             // F014 MOV A,E
        0xD3, 0x01,       // F015 OUT 1
        0xC9,             // F017 RET
    ];
    #[rustfmt::skip]
    let boot: [u8; 18] = [
        0x3A, 0x80, 0xF0, // F040 LDA F080 (booted already?)
        0xB7,             // F043 ORA A
        0xC2, 0x51, 0xF0, // F044 JNZ F051
        0x3C,             // F047 INR A
        0x32, 0x80, 0xF0, // F048 STA F080
        0x31, 0x00, 0xF0, // F04B LXI SP,F000
        0xC3, 0x00, 0x01, // F04E JMP 0100
        0x76,             // F051 HLT
    ];
    for (at, bytes) in low.iter().copied().chain([(0xF000, &bdos[..]), (0xF040, &boot[..])]) {
        if let Some(dst) = m.get_mut(at..at + bytes.len()) {
            dst.copy_from_slice(bytes);
        }
    }
    m
}

/// Runs a CP/M `.COM` program for at most `max_instructions`.
///
/// # Errors
/// If the program does not fit between 0100h and the BDOS.
pub fn run_com(program: &[u8], max_instructions: u64) -> Result<Run, String> {
    let mut ram = memory_image(program)?;
    let mut cpu = Cpu::new();
    cpu.pc = TPA;
    cpu.sp = BDOS_TOP;
    let mut out: Vec<u8> = Vec::new();
    let stop = loop {
        if cpu.instructions >= max_instructions {
            break Stop::Budget;
        }
        match cpu.pc {
            0x0000 => break Stop::WarmBoot,
            0x0005 => bdos(&cpu, &mut ram, &mut out),
            _ => {}
        }
        cpu.step(&mut ram);
        if cpu.halted && !cpu.inte {
            break Stop::Halted;
        }
    };
    Ok(Run {
        output: String::from_utf8_lossy(&out).into_owned(),
        stop,
        instructions: cpu.instructions,
        cycles: cpu.cycles,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prints_and_exits() {
        // MVI C,9; LXI D,0112h; CALL 5; MVI C,2; MVI E,'!'; CALL 5; JMP 0; then "HI$" at 0112h.
        let mut prog = vec![
            0x0E, 0x09, 0x11, 0x12, 0x01, 0xCD, 0x05, 0x00, 0x0E, 0x02, 0x1E, b'!', 0xCD, 0x05, 0x00, 0xC3, 0x00, 0x00,
        ];
        prog.extend(b"HI$");
        let r = run_com(&prog, 1000).expect("run");
        assert_eq!((r.output.as_str(), r.stop), ("HI!", Stop::WarmBoot));
    }
}
