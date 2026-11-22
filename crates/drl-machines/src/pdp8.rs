//! The PDP-8/E as a machine: the CPU of [`drl_parts::pdp8`] with its front
//! panel and an ASR-33 teletype on the console.
//!
//! The panel works as the 8/E's: the twelve switch register keys, ADDR
//! LOAD (the switches into the PC), EXTD ADDR LOAD (switches 6-8 into the
//! instruction field, 9-11 into the data field), CLEAR, CONT, EXAM (the
//! word at the PC into the memory data lamps, then PC + 1), HALT, SING STEP
//! and DEP (the switches into memory at the PC, then PC + 1). Paper tapes in
//! BIN format load as the BIN loader would load them.

use drl_parts::pdp8::{CYCLE_NS, Pdp8, load_bin};

/// A front panel key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    /// The switch register into the PC.
    AddrLoad,
    /// Switches 6-8 into IF, 9-11 into DF.
    ExtdAddrLoad,
    /// Clear AC, L, the flags and interrupts.
    Clear,
    /// Run from the PC.
    Cont,
    /// Show the word at the PC, then PC + 1.
    Exam,
    /// Stop.
    Halt,
    /// Run one instruction.
    SingStep,
    /// The switch register into memory at the PC, then PC + 1.
    Dep,
}

/// What the panel's lamps show.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Lamps {
    /// Extended memory address (the field) and memory address.
    pub field: u16,
    /// Memory address.
    pub address: u16,
    /// Memory data.
    pub data: u16,
    /// Accumulator.
    pub ac: u16,
    /// Link.
    pub link: bool,
    /// MQ.
    pub mq: u16,
    /// Running.
    pub run: bool,
    /// Interrupts on.
    pub ion: bool,
}

/// A PDP-8/E.
#[derive(Clone, Debug)]
pub struct Machine {
    /// The CPU, memory and teletype.
    pub cpu: Pdp8,
    md: u16,
}

impl Machine {
    /// A PDP-8/E with `kwords` K of memory (4 to 32), halted.
    pub fn new(kwords: usize) -> Machine {
        let mut cpu = Pdp8::new(kwords * 1024);
        // The ASR-33 prints ten characters a second: about 7 000
        // instructions apart at the 8/E's speed; less here, to keep pace.
        cpu.tty.print_time = 200;
        Machine { cpu, md: 0 }
    }

    /// Loads a BIN paper tape; returns the words loaded.
    ///
    /// # Errors
    /// A bad tape.
    pub fn load_tape(&mut self, tape: &[u8]) -> Result<usize, String> {
        load_bin(&mut self.cpu, tape)
    }

    /// Presses a panel key.
    pub fn press(&mut self, k: Key) {
        let c = &mut self.cpu;
        match k {
            Key::AddrLoad if c.halted => c.pc = c.sr & 0o7777,
            Key::ExtdAddrLoad if c.halted => {
                c.if_ = (c.sr >> 3) & 7;
                c.ib = c.if_;
                c.df = c.sr & 7;
            }
            Key::Clear if c.halted => c.clear(),
            Key::Cont if c.halted => c.halted = false,
            Key::Exam if c.halted => {
                self.md = c.read(c.if_, c.pc);
                c.pc = (c.pc + 1) & 0o7777;
            }
            Key::Halt => c.halted = true,
            Key::SingStep if c.halted => {
                c.step();
                c.halted = true;
            }
            Key::Dep if c.halted => {
                let v = c.sr & 0o7777;
                c.write(c.if_, c.pc, v);
                self.md = v;
                c.pc = (c.pc + 1) & 0o7777;
            }
            _ => {}
        }
    }

    /// Loads `start` and runs (ADDR LOAD, CLEAR, CONT).
    pub fn start(&mut self, start: u16) {
        self.cpu.halted = true;
        self.cpu.sr = start;
        self.press(Key::AddrLoad);
        self.press(Key::Clear);
        self.press(Key::Cont);
    }

    /// The lamps.
    pub fn lamps(&self) -> Lamps {
        let c = &self.cpu;
        Lamps {
            field: c.if_,
            address: c.pc,
            data: if c.halted { self.md } else { c.read(c.if_, c.pc) },
            ac: c.ac(),
            link: c.link(),
            mq: c.mq,
            run: !c.halted,
            ion: c.ion,
        }
    }

    /// Runs up to `ns` nanoseconds of 8/E time; returns the instructions run.
    pub fn run_for(&mut self, ns: u64) -> u64 {
        let end = self.cpu.cycles + ns / CYCLE_NS;
        let start = self.cpu.instructions;
        while !self.cpu.halted && self.cpu.cycles < end {
            self.cpu.step();
        }
        self.cpu.instructions - start
    }

    /// Types characters on the teletype (upper case, with the parity bit the
    /// ASR-33 sends; `\n` is RETURN).
    pub fn type_str(&mut self, s: &str) {
        for c in s.chars() {
            let b = match c {
                '\n' | '\r' => 0x0D,
                c if c.is_ascii() => c.to_ascii_uppercase() as u8,
                _ => continue,
            };
            self.cpu.tty.input.push_back(b | 0x80);
        }
    }

    /// Keys typed but not read yet.
    pub fn keys_waiting(&self) -> usize {
        self.cpu.tty.input.len()
    }

    /// What the teletype printed since the last call (no NULs).
    pub fn take_output(&mut self) -> String {
        let out: Vec<u8> = std::mem::take(&mut self.cpu.tty.output)
            .into_iter()
            .filter(|&b| b != 0)
            .collect();
        String::from_utf8_lossy(&out).into_owned()
    }
}
