//! The Apple I (1976): a 6502, a 6820 PIA for the keyboard and the
//! display, RAM, and the Woz Monitor in the top 256 bytes.
//!
//! The memory map is the usual one: RAM from 0000 (32 KiB here) and at
//! E000-EFFF (where Integer BASIC is loaded from tape), the PIA at
//! D010-D013 (KBD, KBDCR, DSP, DSPCR, repeated through D0FF), the monitor
//! ROM at FF00-FFFF.
//!
//! The PIA behaves as the Apple I wires it: the keyboard's strobe sets
//! KBDCR bit 7 and the key (with bit 7 high, as the keyboard sends it) is
//! read from KBD, which clears the flag; characters written to DSP (port B
//! selected) go to the display, whose busy line is DSP bit 7. The display
//! here takes a character at once.
//!
//! The 6502 is either the instruction-set simulator
//! ([`drl_parts::mos6502`]) or the transistor-level chip of the Visual 6502
//! netlist ([`drl_engine_switch::visual6502`]), about 5 000 cycles per
//! second instead of the real 1 MHz.
//!
//! The Woz Monitor and Integer BASIC are Apple's and are not included: the
//! user provides them (see the README).

use std::collections::VecDeque;
use std::path::Path;

use drl_engine_switch::visual6502::{Cpu6502, Memory};
use drl_parts::mos6502::{Bus, Mos6502};

/// The Apple I's clock: 1.023 MHz.
pub const CLOCK_HZ: u64 = 1_022_727;
/// KBD: the key, bit 7 high.
pub const KBD: u16 = 0xD010;
/// KBDCR: bit 7 set when a key is waiting.
pub const KBDCR: u16 = 0xD011;
/// DSP: the character to show; bit 7 reads the display's busy line.
pub const DSP: u16 = 0xD012;
/// DSPCR.
pub const DSPCR: u16 = 0xD013;
/// Where the Woz Monitor sits.
pub const MONITOR: u16 = 0xFF00;
/// Where Integer BASIC is loaded and started (`E000R`).
pub const BASIC: u16 = 0xE000;

/// One side of the 6820.
#[derive(Clone, Debug, Default)]
struct Port {
    ddr: u8,
    or: u8,
    cr: u8,
}

impl Port {
    /// Control register bit 2: the data register is selected (else the DDR).
    fn data_selected(&self) -> bool {
        self.cr & 0x04 != 0
    }
}

/// Memory, the PIA, the keyboard and the display.
#[derive(Clone, Debug)]
pub struct Board {
    mem: Vec<u8>,
    a: Port,
    b: Port,
    keys: VecDeque<u8>,
    /// Characters the display has shown (ASCII, CR as `\n`).
    pub output: Vec<u8>,
}

impl Board {
    fn new(monitor: &[u8]) -> Board {
        let mut mem = vec![0u8; 0x10000];
        let n = monitor.len().min(256);
        mem[0xFF00..0xFF00 + n].copy_from_slice(&monitor[..n]);
        Board {
            mem,
            a: Port::default(),
            b: Port::default(),
            keys: VecDeque::new(),
            output: Vec::new(),
        }
    }

    fn writable(addr: u16) -> bool {
        addr < 0x8000 || (0xE000..0xF000).contains(&addr)
    }

    /// Presents the next key when the last one was taken.
    fn strobe(&mut self) {
        if self.a.cr & 0x80 == 0
            && let Some(k) = self.keys.pop_front()
        {
            self.a.or = k | 0x80;
            self.a.cr |= 0x80;
        }
    }

    /// The PIA register an address selects: the board decodes it only in
    /// part (page D0, A4 high), so D010-D013 repeat through D0FF (Integer
    /// BASIC uses D0F2).
    fn pia(addr: u16) -> Option<u16> {
        (addr & 0xFF10 == 0xD010).then_some(KBD | (addr & 3))
    }

    fn rd(&mut self, addr: u16) -> u8 {
        match Board::pia(addr).unwrap_or(addr) {
            KBD => {
                if self.a.data_selected() {
                    // Reading the data clears the strobe flag.
                    self.a.cr &= 0x7F;
                    let v = self.a.or;
                    self.strobe();
                    v
                } else {
                    self.a.ddr
                }
            }
            KBDCR => {
                self.strobe();
                self.a.cr
            }
            DSP => {
                if self.b.data_selected() {
                    // Bit 7 is the display's busy line: never busy here.
                    self.b.or & 0x7F
                } else {
                    self.b.ddr
                }
            }
            DSPCR => self.b.cr & 0x7F,
            _ => self.mem[usize::from(addr)],
        }
    }

    fn wr(&mut self, addr: u16, v: u8) {
        match Board::pia(addr).unwrap_or(addr) {
            KBD => {
                if self.a.data_selected() {
                    self.a.or = v;
                } else {
                    self.a.ddr = v;
                }
            }
            KBDCR => self.a.cr = (self.a.cr & 0x80) | (v & 0x3F),
            DSP => {
                if self.b.data_selected() {
                    self.b.or = v;
                    match v & 0x7F {
                        0x0D => self.output.push(b'\n'),
                        c @ 0x20..=0x7E => self.output.push(c),
                        _ => {}
                    }
                } else {
                    self.b.ddr = v;
                }
            }
            DSPCR => self.b.cr = (self.b.cr & 0x80) | (v & 0x3F),
            _ if Board::writable(addr) => self.mem[usize::from(addr)] = v,
            _ => {}
        }
    }
}

impl Bus for Board {
    fn read(&mut self, addr: u16) -> u8 {
        self.rd(addr)
    }
    fn write(&mut self, addr: u16, value: u8) {
        self.wr(addr, value);
    }
}

impl Memory for Board {
    fn read(&mut self, addr: u16) -> u8 {
        self.rd(addr)
    }
    fn write(&mut self, addr: u16, value: u8) {
        self.wr(addr, value);
    }
}

/// The 6502 of the machine.
#[derive(Clone, Debug)]
pub enum Cpu {
    /// The instruction-set simulator.
    Simulator(Mos6502),
    /// The transistors of the Visual 6502 netlist.
    Transistors(Box<Cpu6502>),
}

/// An Apple I.
#[derive(Clone, Debug)]
pub struct Apple1 {
    /// The CPU.
    pub cpu: Cpu,
    /// Memory and I/O.
    pub board: Board,
    /// Cycles since reset.
    pub cycles: u64,
}

impl Apple1 {
    /// An Apple I with the instruction-set simulator, reset.
    pub fn new(monitor: &[u8]) -> Apple1 {
        let mut m = Apple1 {
            cpu: Cpu::Simulator(Mos6502::new()),
            board: Board::new(monitor),
            cycles: 0,
        };
        m.reset();
        m
    }

    /// An Apple I whose 6502 is the Visual 6502 netlist in `netlist_dir`, reset.
    ///
    /// # Errors
    /// The netlist cannot be read.
    pub fn with_transistors(monitor: &[u8], netlist_dir: &Path) -> Result<Apple1, String> {
        let cpu = Cpu6502::load(netlist_dir)?;
        let mut m = Apple1 {
            cpu: Cpu::Transistors(Box::new(cpu)),
            board: Board::new(monitor),
            cycles: 0,
        };
        m.reset();
        Ok(m)
    }

    /// True if the 6502 is the transistor-level one.
    pub fn transistors(&self) -> bool {
        matches!(self.cpu, Cpu::Transistors(_))
    }

    /// Presses RESET.
    pub fn reset(&mut self) {
        match &mut self.cpu {
            Cpu::Simulator(c) => c.reset(&mut self.board),
            Cpu::Transistors(c) => c.reset(&mut self.board),
        }
        self.cycles = 0;
    }

    /// Loads `data` at `addr` (as from a cassette).
    pub fn load(&mut self, addr: u16, data: &[u8]) {
        for (i, &b) in data.iter().enumerate() {
            let a = usize::from(addr) + i;
            if a < 0x10000 {
                self.board.mem[a] = b;
            }
        }
    }

    /// Reads memory without side effects.
    pub fn peek(&self, addr: u16) -> u8 {
        self.board.mem[usize::from(addr)]
    }

    /// Types characters (upper case, as the Apple I keyboard sends them;
    /// `\n` is RETURN).
    pub fn type_str(&mut self, s: &str) {
        for c in s.chars() {
            let b = match c {
                '\n' | '\r' => 0x0D,
                '\u{8}' => 0x5F,
                c if c.is_ascii() => c.to_ascii_uppercase() as u8,
                _ => continue,
            };
            self.board.keys.push_back(b);
        }
    }

    /// Keys typed but not read yet.
    pub fn keys_waiting(&self) -> usize {
        self.board.keys.len() + usize::from(self.board.a.cr & 0x80 != 0)
    }

    /// Runs at least `n` cycles (whole instructions with the simulator).
    pub fn run_cycles(&mut self, n: u64) {
        let end = self.cycles + n;
        while self.cycles < end {
            match &mut self.cpu {
                Cpu::Simulator(c) => {
                    let k = c.step(&mut self.board);
                    if k == 0 {
                        // Jammed: time still passes.
                        self.cycles = end;
                        return;
                    }
                    self.cycles += u64::from(k);
                }
                Cpu::Transistors(c) => {
                    c.cycle(&mut self.board);
                    self.cycles += 1;
                }
            }
        }
    }

    /// Takes what the display showed since the last call.
    pub fn take_output(&mut self) -> String {
        let out = String::from_utf8_lossy(&self.board.output).into_owned();
        self.board.output.clear();
        out
    }

    /// Runs until the keyboard is drained and the machine is waiting for a
    /// key, or `max` cycles. Returns what it printed.
    pub fn run_until_idle(&mut self, max: u64) -> String {
        let start = self.cycles;
        let mut quiet = 0u64;
        while self.cycles - start < max {
            let before = (self.board.output.len(), self.keys_waiting());
            self.run_cycles(2000);
            if (self.board.output.len(), self.keys_waiting()) == before && self.keys_waiting() == 0 {
                quiet += 1;
                if quiet > 20 {
                    break;
                }
            } else {
                quiet = 0;
            }
        }
        self.take_output()
    }
}
