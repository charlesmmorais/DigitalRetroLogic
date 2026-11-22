//! The IMSAI 8080 at transaction level: the 8080 simulator on S-100 cards.
//!
//! | Card | What |
//! | --- | --- |
//! | MPU-A | 8080 at 2 MHz, and a 2 KiB monitor/boot ROM at D800h; with a ROM fitted, RESET and power-up start at D800h (its jump-start) |
//! | RAM | 64 KiB, under the ROM |
//! | SIO-2 | two 8251 USARTs; channel A at 02h (data) and 03h (status: bit 0 transmitter ready, bit 1 a key is waiting) is the console |
//! | FIF | the IMSAI floppy interface: see [`Fif`] |
//! | Front panel | address/data switches (A15-A8 are the programmed input, `IN 0FFh`), the programmed output lamps (`OUT 0FFh`, lit where a bit is 0) and the control switches, which work as the Altair's |
//!
//! Disks are 8" single density, IBM 3740: 77 tracks of 26 sectors of 128
//! bytes, one after the other (256 256 bytes), as z80pack's `imsaisim`
//! keeps them.

use std::collections::VecDeque;

use drl_parts::i8080::{Bus, Cpu};
use drl_parts::i8080_pins::Cycle;

use crate::altair::{Lamps, Switch};

/// The 8080's clock, in Hz.
pub const CLOCK_HZ: u64 = 2_000_000;
/// Where the MPU-A's ROM sits.
pub const ROM_BASE: usize = 0xD800;
/// Size of the ROM socket.
pub const ROM_SIZE: usize = 0x0800;
/// Console data port (SIO-2 channel A).
pub const CON_DATA: u8 = 0x02;
/// Console status port.
pub const CON_STATUS: u8 = 0x03;
/// The FIF's port.
pub const FIF_PORT: u8 = 0xFD;
/// Programmed input and output.
pub const PANEL_PORT: u8 = 0xFF;

/// Tracks of a disk.
pub const TRACKS: usize = 77;
/// Sectors of a track (numbered from 1).
pub const SECTORS: usize = 26;
/// Bytes of a sector.
pub const SECTOR_BYTES: usize = 128;
/// Bytes of a disk image.
pub const DISK_BYTES: usize = TRACKS * SECTORS * SECTOR_BYTES;

/// The IMSAI FIF floppy interface. The program writes a seven-byte disk
/// descriptor in memory (unit and command, result, track high, track,
/// sector, DMA address), gives the FIF its address (`OUT 0FDh` with
/// `10h + n`, then the address low and high), and starts it (`OUT 0FDh`
/// with `n`). The FIF reads or writes the sector by DMA and puts a result
/// code in the descriptor: 1 for success.
#[derive(Clone, Debug, Default)]
pub struct Fif {
    /// Drives A-D (unit bits 1, 2, 4, 8).
    pub drives: [Option<Vec<u8>>; 4],
    /// Drives written to.
    pub dirty: [bool; 4],
    descriptors: [u16; 16],
    state: u8,
    current: usize,
    /// Sectors moved so far.
    pub sectors: u64,
}

impl Fif {
    /// Puts a disk in drive `n` (0 = A).
    pub fn mount(&mut self, n: usize, mut image: Vec<u8>) {
        if image.len() < DISK_BYTES {
            image.resize(DISK_BYTES, 0xE5);
        }
        if let Some(d) = self.drives.get_mut(n) {
            *d = Some(image);
        }
    }

    fn out(&mut self, v: u8, mem: &mut [u8]) {
        match self.state {
            0 => match v & 0xF0 {
                0x00 => {
                    let at = self.descriptors[usize::from(v & 0x0F)];
                    self.execute(at, mem);
                }
                0x10 => {
                    self.current = usize::from(v & 0x0F);
                    self.state = 1;
                }
                _ => {} // reset, write protect, boot: nothing to do here
            },
            1 => {
                self.descriptors[self.current] = u16::from(v);
                self.state = 2;
            }
            _ => {
                self.descriptors[self.current] |= u16::from(v) << 8;
                self.state = 0;
            }
        }
    }

    fn execute(&mut self, at: u16, mem: &mut [u8]) {
        let get = |mem: &[u8], k: u16| mem[usize::from(at.wrapping_add(k))];
        let unit_cmd = get(mem, 0);
        let result_at = usize::from(at.wrapping_add(1));
        let result = |mem: &mut [u8], r: u8| mem[result_at] = r;
        if get(mem, 1) != 0 {
            return result(mem, 0xC1);
        }
        if get(mem, 2) != 0 {
            return result(mem, 0xC8);
        }
        let drive = match unit_cmd & 0x0F {
            1 => 0,
            2 => 1,
            4 => 2,
            8 => 3,
            0 => return result(mem, 0xC2),
            _ => return result(mem, 0xC3),
        };
        let (track, sector) = (usize::from(get(mem, 3)), usize::from(get(mem, 4)));
        let dma = u16::from_le_bytes([get(mem, 5), get(mem, 6)]);
        let Some(disk) = self.drives[drive].as_mut() else {
            return result(mem, 0xA1);
        };
        let cmd = unit_cmd >> 4;
        if track >= TRACKS {
            return result(mem, 0xC5);
        }
        if cmd != 3 && (sector == 0 || sector > SECTORS) {
            return result(mem, 0xC6);
        }
        let off = (track * SECTORS + sector.saturating_sub(1)) * SECTOR_BYTES;
        match cmd {
            1 => {
                for i in 0..SECTOR_BYTES {
                    disk[off + i] = mem[usize::from(dma.wrapping_add(i as u16))];
                }
                self.dirty[drive] = true;
            }
            2 | 4 => {
                for i in 0..SECTOR_BYTES {
                    let v = disk[off + i];
                    let a = usize::from(dma.wrapping_add(i as u16));
                    if cmd == 2 {
                        mem[a] = v;
                    } else if mem[a] != v {
                        return result(mem, 0xC7);
                    }
                }
            }
            3 => {
                let t = track * SECTORS * SECTOR_BYTES;
                disk[t..t + SECTORS * SECTOR_BYTES].fill(0xE5);
                self.dirty[drive] = true;
            }
            _ => return result(mem, 0xC4),
        }
        self.sectors += 1;
        result(mem, 1);
    }
}

/// The SIO-2's console channel: an 8251 with a terminal on it.
#[derive(Clone, Debug, Default)]
struct Usart {
    rx: VecDeque<u8>,
    tx: Vec<u8>,
}

struct Cards<'a> {
    mem: &'a mut [u8],
    rom: Option<&'a [u8]>,
    con: &'a mut Usart,
    fif: &'a mut Fif,
    switches: u16,
    leds: &'a mut u8,
    lamps: &'a mut Lamps,
    jam: Option<&'a [u8]>,
    jam_pos: usize,
}

impl Cards<'_> {
    fn mem_read(&self, addr: u16) -> u8 {
        let a = usize::from(addr);
        match self.rom {
            Some(r) if (ROM_BASE..ROM_BASE + ROM_SIZE).contains(&a) => r.get(a - ROM_BASE).copied().unwrap_or(0xFF),
            _ => self.mem[a],
        }
    }

    fn jammed(&mut self) -> Option<u8> {
        let v = self.jam?.get(self.jam_pos).copied();
        self.jam_pos += 1;
        v
    }

    fn lamp(&mut self, cycle: Cycle, addr: u16, data: u8) {
        self.lamps.address = addr;
        self.lamps.data = data;
        self.lamps.status = cycle.status(false);
    }
}

impl Bus for Cards<'_> {
    fn read(&mut self, addr: u16) -> u8 {
        let v = self.jammed().unwrap_or_else(|| self.mem_read(addr));
        self.lamp(Cycle::Read, addr, v);
        v
    }

    fn fetch(&mut self, addr: u16) -> u8 {
        let v = self.jammed().unwrap_or_else(|| self.mem_read(addr));
        self.lamp(Cycle::Fetch, addr, v);
        v
    }

    fn write(&mut self, addr: u16, v: u8) {
        let a = usize::from(addr);
        let in_rom = self.rom.is_some() && (ROM_BASE..ROM_BASE + ROM_SIZE).contains(&a);
        if !in_rom {
            self.mem[a] = v;
        }
        self.lamp(Cycle::Write, addr, v);
    }

    fn input(&mut self, port: u8) -> u8 {
        let v = match port {
            CON_DATA => self.con.rx.pop_front().unwrap_or(0),
            CON_STATUS => 0x01 | if self.con.rx.is_empty() { 0 } else { 0x02 },
            PANEL_PORT => (self.switches >> 8) as u8,
            _ => 0xFF,
        };
        self.lamp(Cycle::Input, u16::from_be_bytes([port, port]), v);
        v
    }

    fn output(&mut self, port: u8, v: u8) {
        match port {
            CON_DATA => self.con.tx.push(v & 0x7F),
            FIF_PORT => self.fif.out(v, self.mem),
            PANEL_PORT => *self.leds = v,
            _ => {}
        }
        self.lamp(Cycle::Output, u16::from_be_bytes([port, port]), v);
    }
}

/// An IMSAI 8080.
#[derive(Clone, Debug)]
pub struct Imsai {
    /// The 8080.
    pub cpu: Cpu,
    /// 64 KiB of RAM.
    pub mem: Vec<u8>,
    /// The MPU-A's ROM at D800h.
    pub rom: Option<Vec<u8>>,
    /// The floppy interface.
    pub fif: Fif,
    /// The 16 address/data switches (up = 1).
    pub switches: u16,
    /// The programmed output byte (a lamp is lit where its bit is 0).
    pub leds: u8,
    con: Usart,
    running: bool,
    lamps: Lamps,
}

impl Default for Imsai {
    fn default() -> Self {
        Imsai::new(None)
    }
}

impl Imsai {
    /// An IMSAI with `rom` in the MPU-A's socket, stopped at power-up.
    pub fn new(rom: Option<Vec<u8>>) -> Imsai {
        let mut m = Imsai {
            cpu: Cpu::new(),
            mem: vec![0; 0x10000],
            rom: rom.map(|mut r| {
                r.resize(ROM_SIZE, 0xFF);
                r
            }),
            fif: Fif::default(),
            switches: 0,
            leds: 0xFF,
            con: Usart::default(),
            running: false,
            lamps: Lamps::default(),
        };
        m.press(Switch::Reset);
        m
    }

    /// True while running.
    pub fn running(&self) -> bool {
        self.running
    }

    /// The lamps.
    pub fn lamps(&self) -> Lamps {
        self.lamps
    }

    /// Keys for the console.
    pub fn type_bytes(&mut self, bytes: &[u8]) {
        self.con.rx.extend(bytes.iter().copied());
    }

    /// Keys typed but not read yet.
    pub fn keys_waiting(&self) -> usize {
        self.con.rx.len()
    }

    /// What the console printed since the last call.
    pub fn take_output(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.con.tx)
    }

    fn step_with(&mut self, jam: Option<&[u8]>) -> u32 {
        let mut cards = Cards {
            mem: &mut self.mem,
            rom: self.rom.as_deref(),
            con: &mut self.con,
            fif: &mut self.fif,
            switches: self.switches,
            leds: &mut self.leds,
            lamps: &mut self.lamps,
            jam,
            jam_pos: 0,
        };
        let n = self.cpu.step(&mut cards);
        self.lamps.inte = self.cpu.inte;
        self.lamps.wait = !self.running;
        n
    }

    fn show_stopped(&mut self) {
        let pc = self.cpu.pc;
        let a = usize::from(pc);
        let data = match &self.rom {
            Some(r) if (ROM_BASE..ROM_BASE + ROM_SIZE).contains(&a) => r[a - ROM_BASE],
            _ => self.mem[a],
        };
        self.lamps = Lamps {
            address: pc,
            data,
            status: Cycle::Fetch.status(false),
            inte: self.cpu.inte,
            wait: !self.running,
        };
    }

    /// Operates a control switch (as on the Altair: only STOP and RESET act
    /// while running).
    pub fn press(&mut self, s: Switch) {
        match s {
            Switch::Stop => self.running = false,
            Switch::Reset => {
                self.cpu.reset();
                if self.rom.is_some() {
                    self.cpu.pc = ROM_BASE as u16;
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
        let in_rom = self.rom.is_some() && (ROM_BASE..ROM_BASE + ROM_SIZE).contains(&a);
        if !in_rom {
            self.mem[a] = self.switches as u8;
        }
    }

    /// Runs for up to `cycles` T-states while RUN is on; returns those run.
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
}
