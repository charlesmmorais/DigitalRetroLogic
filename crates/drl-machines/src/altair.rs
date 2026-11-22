//! The MITS Altair 8800 at transaction level: the 8080 instruction-set
//! simulator on an S-100 bus of cards that answer reads and writes
//! directly. Fast enough to run far above the real 2 MHz.
//!
//! Cards:
//!
//! | Card | What |
//! | --- | --- |
//! | CPU (8800 CPU board) | 8080 at 2 MHz |
//! | Memory | RAM from 0000h (56 KiB by default, see [`DEFAULT_RAM`]); above it reads FFh |
//! | 88-2SIO | two 6850 ACIAs: port A at 10h (status/control) and 11h (data), port B at 12h/13h. Port A is the console: a terminal whose paper-tape reader feeds it too |
//! | Front panel | 16 address/data switches (A15-A8 are also the sense switches, `IN 0FFh`), the control switches and the lamps |
//!
//! The front panel works as the real one does: EXAMINE puts a `JMP` with
//! the switches' address on the data bus for the CPU to execute,
//! EXAMINE NEXT a `NOP`, and DEPOSIT writes the low eight switches to the
//! address on the lamps. SINGLE STEP runs one instruction, as the
//! Altair manual describes it (the CPU waits only in M1 cycles).

use drl_parts::i8080::{Bus, Cpu};

use crate::dcdd::{self, Dcdd};
use drl_parts::i8080_pins::Cycle;
use drl_parts::mc6850::Acia6850;

/// Port of the sense switches.
pub const SENSE_PORT: u8 = 0xFF;
/// 2SIO port A status/control.
pub const SIO_A: u8 = 0x10;
/// 2SIO port B status/control.
pub const SIO_B: u8 = 0x12;
/// The 8080's clock, in Hz.
pub const CLOCK_HZ: u64 = 2_000_000;

/// A front-panel control switch.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Switch {
    /// Stop the processor (between instructions).
    Stop,
    /// Run from the current address.
    Run,
    /// Run one instruction.
    SingleStep,
    /// Load the address switches into the program counter.
    Examine,
    /// Step to the next address.
    ExamineNext,
    /// Write the data switches (A7-A0) to the current address.
    Deposit,
    /// Step to the next address, then deposit.
    DepositNext,
    /// Reset the processor: program counter to 0.
    Reset,
}

impl Switch {
    /// All switches, with their names on the panel.
    pub const ALL: [(Switch, &'static str); 8] = [
        (Switch::Stop, "STOP"),
        (Switch::Run, "RUN"),
        (Switch::SingleStep, "SINGLE STEP"),
        (Switch::Examine, "EXAMINE"),
        (Switch::ExamineNext, "EXAMINE NEXT"),
        (Switch::Deposit, "DEPOSIT"),
        (Switch::DepositNext, "DEPOSIT NEXT"),
        (Switch::Reset, "RESET"),
    ];

    /// The switch with this panel name (case and separators ignored).
    pub fn by_name(name: &str) -> Option<Switch> {
        let norm = |s: &str| {
            s.chars()
                .filter(char::is_ascii_alphanumeric)
                .collect::<String>()
                .to_ascii_uppercase()
        };
        let want = norm(name);
        Switch::ALL.iter().find(|(_, n)| norm(n) == want).map(|(s, _)| *s)
    }
}

/// What the panel lamps show.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Lamps {
    /// A15-A0.
    pub address: u16,
    /// D7-D0.
    pub data: u8,
    /// Status byte of the last machine cycle (MEMR INP M1 OUT HLTA STACK WO INTA).
    pub status: u8,
    /// Interrupts enabled.
    pub inte: bool,
    /// The processor is stopped (WAIT lamp).
    pub wait: bool,
}

/// The cards the CPU sees, during one instruction.
struct Cards<'a> {
    mem: &'a mut [u8],
    ram_top: usize,
    sio: &'a mut [Acia6850; 2],
    sense: u8,
    disk: &'a mut Dcdd,
    prom: Option<&'a [u8]>,
    lamps: &'a mut Lamps,
    jam: Option<&'a [u8]>,
    jam_pos: usize,
}

impl Cards<'_> {
    fn lamp(&mut self, cycle: Cycle, addr: u16, data: u8) {
        self.lamps.address = addr;
        self.lamps.data = data;
        self.lamps.status = cycle.status(false);
    }

    fn mem_read(&mut self, addr: u16) -> u8 {
        let a = usize::from(addr);
        if let Some(p) = self.prom
            && a >= PROM_BASE
        {
            return p.get(a - PROM_BASE).copied().unwrap_or(0xFF);
        }
        if a < self.ram_top {
            self.mem.get(a).copied().unwrap_or(0xFF)
        } else {
            0xFF
        }
    }

    fn jammed(&mut self) -> Option<u8> {
        let j = self.jam?;
        let v = j.get(self.jam_pos).copied();
        self.jam_pos += 1;
        v
    }
}

impl Bus for Cards<'_> {
    fn read(&mut self, addr: u16) -> u8 {
        let v = match self.jammed() {
            Some(v) => v,
            None => self.mem_read(addr),
        };
        self.lamp(Cycle::Read, addr, v);
        v
    }

    fn fetch(&mut self, addr: u16) -> u8 {
        let v = match self.jammed() {
            Some(v) => v,
            None => self.mem_read(addr),
        };
        self.lamp(Cycle::Fetch, addr, v);
        v
    }

    fn write(&mut self, addr: u16, v: u8) {
        let a = usize::from(addr);
        if a < self.ram_top
            && let Some(m) = self.mem.get_mut(a)
        {
            *m = v;
        }
        self.lamp(Cycle::Write, addr, v);
    }

    fn read_stack(&mut self, addr: u16) -> u8 {
        let v = self.mem_read(addr);
        self.lamp(Cycle::StackRead, addr, v);
        v
    }

    fn write_stack(&mut self, addr: u16, v: u8) {
        self.write(addr, v);
        self.lamps.status = Cycle::StackWrite.status(false);
    }

    fn input(&mut self, port: u8) -> u8 {
        let v = match port {
            SENSE_PORT => self.sense,
            0x10..=0x13 => {
                let (card, rs) = (usize::from((port - 0x10) / 2), port & 1 == 1);
                self.sio.get_mut(card).map_or(0xFF, |a| a.read(rs))
            }
            dcdd::STATUS..=dcdd::DATA => self.disk.input(port),
            _ => 0xFF,
        };
        self.lamp(Cycle::Input, u16::from_be_bytes([port, port]), v);
        v
    }

    fn output(&mut self, port: u8, v: u8) {
        if let 0x10..=0x13 = port {
            let (card, rs) = (usize::from((port - 0x10) / 2), port & 1 == 1);
            if let Some(a) = self.sio.get_mut(card) {
                a.write(rs, v);
            }
        }
        if let dcdd::STATUS..=dcdd::DATA = port {
            self.disk.output(port, v);
        }
        self.lamp(Cycle::Output, u16::from_be_bytes([port, port]), v);
    }
}

/// The Altair 8800.
#[derive(Clone, Debug)]
pub struct Altair {
    /// The 8080.
    pub cpu: Cpu,
    /// 64 KiB of address space.
    pub mem: Vec<u8>,
    /// RAM fitted, in bytes from 0000h.
    pub ram_size: usize,
    /// The 88-2SIO's two ACIAs (port A = console).
    pub sio: [Acia6850; 2],
    /// The 16 address/data switches (up = 1).
    pub switches: u16,
    /// The 88-DCDD floppy controller and its drives.
    pub disk: Dcdd,
    /// A PROM at FF00h (the disk boot loader), over the RAM there.
    pub prom: Option<Vec<u8>>,
    running: bool,
    lamps: Lamps,
}

/// Where a boot PROM sits (the 88-DBL disk boot loader, the turnkey
/// monitor's address).
pub const PROM_BASE: usize = 0xFF00;

/// RAM of the default machine: 56 KiB. Altair BASIC's MEMORY SIZE probe
/// runs past the top of a full 64 KiB, wraps to 0000h and overwrites BASIC
/// itself (as on a real Altair); with 64 KiB, answer MEMORY SIZE with a
/// number instead of pressing RETURN.
pub const DEFAULT_RAM: usize = 56 * 1024;

impl Default for Altair {
    fn default() -> Self {
        Altair::new(DEFAULT_RAM)
    }
}

impl Altair {
    /// An Altair with `ram_size` bytes of RAM (up to 64 KiB), stopped, as at power-up.
    pub fn new(ram_size: usize) -> Altair {
        let mut a = Altair {
            cpu: Cpu::new(),
            mem: vec![0; 65536],
            ram_size: ram_size.min(65536),
            sio: [Acia6850::new(), Acia6850::new()],
            switches: 0,
            disk: Dcdd::new(),
            prom: None,
            running: false,
            lamps: Lamps::default(),
        };
        a.show_stopped();
        a
    }

    /// True while running.
    pub fn running(&self) -> bool {
        self.running
    }

    /// The lamps.
    pub fn lamps(&self) -> Lamps {
        self.lamps
    }

    /// Paper tape or keyboard bytes for the console (2SIO port A).
    pub fn type_bytes(&mut self, bytes: &[u8]) -> bool {
        self.sio[0].receive(bytes)
    }

    /// What the console printed since the last call (parity bit cleared).
    pub fn take_output(&mut self) -> Vec<u8> {
        self.sio[0].take_output().into_iter().map(|b| b & 0x7F).collect()
    }

    fn show_stopped(&mut self) {
        let pc = self.cpu.pc;
        let data = if let Some(p) = self.prom.as_ref().filter(|_| usize::from(pc) >= PROM_BASE) {
            p.get(usize::from(pc) - PROM_BASE).copied().unwrap_or(0xFF)
        } else if usize::from(pc) < self.ram_size {
            self.mem.get(usize::from(pc)).copied().unwrap_or(0xFF)
        } else {
            0xFF
        };
        self.lamps = Lamps {
            address: pc,
            data,
            status: Cycle::Fetch.status(false),
            inte: self.cpu.inte,
            wait: !self.running,
        };
    }

    fn step_with(&mut self, jam: Option<&[u8]>) -> u32 {
        let mut cards = Cards {
            mem: &mut self.mem,
            ram_top: self.ram_size,
            sio: &mut self.sio,
            sense: (self.switches >> 8) as u8,
            disk: &mut self.disk,
            prom: self.prom.as_deref(),
            lamps: &mut self.lamps,
            jam,
            jam_pos: 0,
        };
        let n = self.cpu.step(&mut cards);
        self.lamps.inte = self.cpu.inte;
        self.lamps.wait = !self.running;
        n
    }

    /// Operates a control switch. Switches other than STOP and RESET act
    /// only while the processor is stopped, as on the real panel.
    pub fn press(&mut self, s: Switch) {
        match s {
            Switch::Stop => self.running = false,
            Switch::Reset => {
                self.cpu.reset();
                for a in &mut self.sio {
                    a.write(false, 0x03);
                }
            }
            _ if self.running => return,
            Switch::Run => {
                self.running = true;
                self.lamps.wait = false;
                return;
            }
            Switch::SingleStep => {
                self.step_with(None);
            }
            Switch::Examine => {
                let [lo, hi] = self.switches.to_le_bytes();
                self.step_with(Some(&[0xC3, lo, hi]));
            }
            Switch::ExamineNext => {
                self.step_with(Some(&[0x00]));
            }
            Switch::Deposit => self.deposit(),
            Switch::DepositNext => {
                self.step_with(Some(&[0x00]));
                self.deposit();
            }
        }
        if !self.running {
            self.show_stopped();
        }
    }

    fn deposit(&mut self) {
        let a = usize::from(self.cpu.pc);
        if a < self.ram_size
            && let Some(m) = self.mem.get_mut(a)
        {
            *m = self.switches as u8;
        }
    }

    /// Runs for up to `cycles` T-states while the RUN switch is on; returns
    /// the T-states run. A halted CPU with interrupts off just waits.
    pub fn run(&mut self, cycles: u64) -> u64 {
        let mut done = 0u64;
        while self.running && done < cycles {
            if self.cpu.halted && !self.cpu.inte {
                self.lamps.status = Cycle::HaltAck.status(false);
                return done;
            }
            done += u64::from(self.step_with(None));
        }
        if !self.running {
            self.show_stopped();
        }
        done
    }

    /// Keys a program in through the front panel, as a person would:
    /// EXAMINE `addr`, DEPOSIT the first byte, DEPOSIT NEXT the others.
    /// Leaves the processor stopped at `addr`.
    pub fn key_in(&mut self, addr: u16, bytes: &[u8]) {
        self.press(Switch::Stop);
        self.switches = addr;
        self.press(Switch::Examine);
        for (i, &b) in bytes.iter().enumerate() {
            self.switches = u16::from(b);
            self.press(if i == 0 { Switch::Deposit } else { Switch::DepositNext });
        }
        self.switches = addr;
        self.press(Switch::Examine);
    }
}

/// Reads an Intel HEX file into `(address, bytes)` records.
///
/// # Errors
/// A malformed line or a bad checksum, with its line number.
pub fn parse_intel_hex(text: &str) -> Result<Vec<(u16, Vec<u8>)>, String> {
    let mut out = Vec::new();
    for (n, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let Some(hex) = line.strip_prefix(':') else {
            return Err(format!("line {}: a record starts with ':'", n + 1));
        };
        if hex.len() % 2 != 0 || hex.len() < 10 {
            return Err(format!("line {}: too short", n + 1));
        }
        let bytes: Vec<u8> = (0..hex.len() / 2)
            .map(|i| u8::from_str_radix(hex.get(2 * i..2 * i + 2).unwrap_or("zz"), 16))
            .collect::<Result<_, _>>()
            .map_err(|_| format!("line {}: not hex", n + 1))?;
        let sum = bytes.iter().fold(0u8, |s, &b| s.wrapping_add(b));
        if sum != 0 {
            return Err(format!("line {}: bad checksum", n + 1));
        }
        let len = usize::from(bytes.first().copied().unwrap_or(0));
        let addr = u16::from_be_bytes([bytes.get(1).copied().unwrap_or(0), bytes.get(2).copied().unwrap_or(0)]);
        let kind = bytes.get(3).copied().unwrap_or(0);
        let data = bytes
            .get(4..4 + len)
            .ok_or_else(|| format!("line {}: length does not match", n + 1))?;
        match kind {
            0 if !data.is_empty() => out.push((addr, data.to_vec())),
            0 => {}
            1 => break,
            _ => {}
        }
        if len == 0 && kind == 0 {
            // The ":0000000000" end marker some tools write.
            break;
        }
    }
    Ok(out)
}

/// The bytes of a HEX file laid out from its lowest address, gaps filled with 0.
///
/// # Errors
/// As [`parse_intel_hex`], or records more than 64 KiB apart.
pub fn hex_image(text: &str) -> Result<(u16, Vec<u8>), String> {
    let recs = parse_intel_hex(text)?;
    let start = recs.iter().map(|(a, _)| *a).min().ok_or("no data records")?;
    let end = recs
        .iter()
        .map(|(a, d)| usize::from(*a) + d.len())
        .max()
        .unwrap_or(usize::from(start));
    let mut img = vec![0u8; end - usize::from(start)];
    for (a, d) in recs {
        let off = usize::from(a - start);
        if let Some(dst) = img.get_mut(off..off + d.len()) {
            dst.copy_from_slice(&d);
        }
    }
    Ok((start, img))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panel_examines_deposits_and_runs() {
        let mut m = Altair::default();
        // MVI A,'!'; OUT 11h; HLT, keyed in at 0100h.
        m.key_in(0x0100, &[0x3E, b'!', 0xD3, 0x11, 0x76]);
        assert_eq!(m.lamps().address, 0x0100);
        assert_eq!(m.lamps().data, 0x3E);
        assert!(m.lamps().wait);
        m.press(Switch::ExamineNext);
        assert_eq!((m.lamps().address, m.lamps().data), (0x0101, b'!'));
        m.switches = 0x0100;
        m.press(Switch::Examine);
        m.press(Switch::Run);
        m.run(1000);
        assert_eq!(m.take_output(), b"!");
        assert!(m.cpu.halted);
        m.press(Switch::Stop);
        m.press(Switch::Reset);
        assert_eq!(m.lamps().address, 0);
    }

    #[test]
    fn sense_switches_and_hex() {
        let mut m = Altair::default();
        m.key_in(0, &[0xDB, 0xFF, 0xD3, 0x11, 0x76]); // IN 0FFh; OUT 11h; HLT
        m.switches = 0x4100; // A14 and A8 up: sense = 41h, address 0
        m.press(Switch::Run);
        m.run(100);
        assert_eq!(m.take_output(), b"A");
        let (start, img) = hex_image(":0300000001020300F7\n:00000001FF\n").expect("hex");
        assert_eq!((start, img), (0, vec![1, 2, 3]));
        assert!(parse_intel_hex(":0300000001020301F7").is_err());
    }
}
