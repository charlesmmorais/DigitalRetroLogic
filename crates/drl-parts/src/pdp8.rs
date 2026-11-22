//! The DEC PDP-8/E as an instruction-set simulator.
//!
//! Twelve-bit words; the accumulator AC with its link L, the MQ; memory of
//! up to 32K words in fields of 4K (the KM8-E memory extension: CDF, CIF,
//! RDF, RIF, RIB, RMF, the instruction and data fields and the save field
//! of an interrupt); the six memory-reference instructions with indirect
//! addressing, page zero or the current page and the autoindex registers
//! 0010-0017; the three groups of operate micro-instructions as the 8/E
//! sequences them (BSW, and the MQ instructions of group 3; the KE8-E's
//! arithmetic is not fitted); the interrupt system (ION after the next
//! instruction, CIF holding interrupts off until JMP or JMS); and the
//! KL8-E console teletype on devices 03 and 04.

use std::collections::VecDeque;

/// Words of memory, at most.
pub const MAX_WORDS: usize = 32 * 1024;
/// Time of one memory cycle of the 8/E, nanoseconds.
pub const CYCLE_NS: u64 = 1200;

/// The KL8-E: keyboard/reader (device 03) and printer/punch (device 04).
#[derive(Clone, Debug)]
pub struct Teletype {
    /// Keys and tape waiting to be read.
    pub input: VecDeque<u8>,
    /// What the printer printed (7-bit ASCII).
    pub output: Vec<u8>,
    key: u8,
    key_flag: bool,
    print_flag: bool,
    /// Interrupt enable (KIE; on at power-up).
    pub interrupts: bool,
    /// Instructions until the character being printed is done.
    print_busy: u32,
    /// Instructions a character takes to print.
    pub print_time: u32,
    /// Instructions between two keys read from `input` (an ASR-33 sends ten
    /// characters a second; programs that read by interrupt need a gap).
    pub key_interval: u32,
    key_wait: u32,
}

impl Default for Teletype {
    fn default() -> Self {
        Teletype {
            input: VecDeque::new(),
            output: Vec::new(),
            key: 0,
            key_flag: false,
            print_flag: false,
            interrupts: true,
            print_busy: 0,
            print_time: 50,
            key_interval: 2000,
            key_wait: 0,
        }
    }
}

impl Teletype {
    /// Advances one instruction: finishes printing, reads the next key.
    fn tick(&mut self) {
        if self.print_busy > 0 {
            self.print_busy -= 1;
            if self.print_busy == 0 {
                self.print_flag = true;
            }
        }
        if self.key_wait > 0 {
            self.key_wait -= 1;
        } else if !self.key_flag
            && let Some(k) = self.input.pop_front()
        {
            self.key = k;
            self.key_flag = true;
            self.key_wait = self.key_interval;
        }
    }

    fn print(&mut self, ac: u16) {
        self.output.push((ac & 0x7F) as u8);
        self.print_flag = false;
        self.print_busy = self.print_time.max(1);
    }

    fn request(&self) -> bool {
        self.interrupts && (self.key_flag || self.print_flag)
    }
}

/// The CPU, its memory and its console.
#[derive(Clone, Debug)]
pub struct Pdp8 {
    /// Memory, 12-bit words.
    pub mem: Vec<u16>,
    /// Link (bit 12) and accumulator (bits 0-11).
    pub lac: u16,
    /// Multiplier quotient.
    pub mq: u16,
    /// Program counter (within the instruction field).
    pub pc: u16,
    /// Instruction field (0-7).
    pub if_: u16,
    /// Instruction buffer: the field a CIF sets for the next JMP or JMS.
    pub ib: u16,
    /// Data field.
    pub df: u16,
    /// Save field: IF and DF at the last interrupt (`IF << 3 | DF`).
    pub sf: u16,
    /// Interrupts on.
    pub ion: bool,
    ion_delay: bool,
    /// A CIF holds interrupts off until a JMP or JMS.
    cif_pending: bool,
    /// The greater-than flag (GTF, RTF).
    pub gtf: bool,
    /// The switch register.
    pub sr: u16,
    /// Stopped by HLT (or not started).
    pub halted: bool,
    /// The console teletype.
    pub tty: Teletype,
    /// Memory cycles run.
    pub cycles: u64,
    /// Instructions run.
    pub instructions: u64,
    /// The last instruction ran was not a known one.
    pub unknown: Option<u16>,
}

impl Pdp8 {
    /// A PDP-8/E with `words` of memory (rounded to fields of 4K), halted.
    pub fn new(words: usize) -> Pdp8 {
        let words = words.clamp(4096, MAX_WORDS).div_ceil(4096) * 4096;
        Pdp8 {
            mem: vec![0; words],
            lac: 0,
            mq: 0,
            pc: 0,
            if_: 0,
            ib: 0,
            df: 0,
            sf: 0,
            ion: false,
            ion_delay: false,
            cif_pending: false,
            gtf: false,
            sr: 0,
            halted: true,
            tty: Teletype::default(),
            cycles: 0,
            instructions: 0,
            unknown: None,
        }
    }

    /// The accumulator.
    pub fn ac(&self) -> u16 {
        self.lac & 0o7777
    }

    /// The link.
    pub fn link(&self) -> bool {
        self.lac & 0o10000 != 0
    }

    /// Reads a word (field, address); outside memory reads 0.
    pub fn read(&self, field: u16, addr: u16) -> u16 {
        self.mem
            .get(usize::from(field & 7) << 12 | usize::from(addr & 0o7777))
            .copied()
            .unwrap_or(0)
    }

    /// Writes a word; outside memory is lost.
    pub fn write(&mut self, field: u16, addr: u16, v: u16) {
        if let Some(m) = self
            .mem
            .get_mut(usize::from(field & 7) << 12 | usize::from(addr & 0o7777))
        {
            *m = v & 0o7777;
        }
    }

    /// The CLEAR key / CAF: device flags and interrupts off, AC and L 0.
    pub fn clear(&mut self) {
        self.lac = 0;
        self.ion = false;
        self.ion_delay = false;
        self.cif_pending = false;
        self.gtf = false;
        let input = std::mem::take(&mut self.tty.input);
        let output = std::mem::take(&mut self.tty.output);
        self.tty = Teletype {
            input,
            output,
            ..Teletype::default()
        };
    }

    /// Runs one instruction (or takes an interrupt). Returns its memory cycles.
    pub fn step(&mut self) -> u32 {
        self.tty.tick();
        if self.ion && !self.ion_delay && !self.cif_pending && self.tty.request() {
            self.sf = (self.if_ << 3) | self.df;
            self.if_ = 0;
            self.ib = 0;
            self.df = 0;
            self.write(0, 0, self.pc);
            self.pc = 1;
            self.ion = false;
            self.cycles += 1;
            return 1;
        }
        self.ion_delay = false;
        let ir = self.read(self.if_, self.pc);
        let here = self.pc;
        self.pc = (self.pc + 1) & 0o7777;
        self.instructions += 1;
        let mut cycles = 1u32;
        let op = ir >> 9;
        if op < 6 {
            // The operand address: page zero or the current page.
            let mut ma = if ir & 0o200 != 0 { here & 0o7600 } else { 0 } | (ir & 0o177);
            let mut field = self.if_;
            if ir & 0o400 != 0 {
                cycles += 1;
                if ma & 0o7770 == 0o0010 {
                    let v = (self.read(self.if_, ma) + 1) & 0o7777;
                    self.write(self.if_, ma, v);
                }
                ma = self.read(self.if_, ma);
                field = if op >= 4 { self.ib } else { self.df };
            } else if op >= 4 {
                field = self.ib;
            }
            match op {
                0 => {
                    cycles += 1;
                    self.lac &= self.read(field, ma) | 0o10000;
                }
                1 => {
                    cycles += 1;
                    self.lac = (self.lac + self.read(field, ma)) & 0o17777;
                }
                2 => {
                    cycles += 1;
                    let v = (self.read(field, ma) + 1) & 0o7777;
                    self.write(field, ma, v);
                    if v == 0 {
                        self.pc = (self.pc + 1) & 0o7777;
                    }
                }
                3 => {
                    cycles += 1;
                    self.write(field, ma, self.lac & 0o7777);
                    self.lac &= 0o10000;
                }
                4 => {
                    cycles += 1;
                    self.if_ = self.ib;
                    self.cif_pending = false;
                    self.write(self.if_, ma, self.pc);
                    self.pc = (ma + 1) & 0o7777;
                }
                _ => {
                    self.if_ = self.ib;
                    self.cif_pending = false;
                    self.pc = ma;
                }
            }
        } else if op == 6 {
            self.iot(ir);
        } else if ir & 0o400 == 0 {
            self.group1(ir);
        } else if ir & 1 == 0 {
            self.group2(ir);
        } else {
            self.group3(ir);
        }
        self.cycles += u64::from(cycles);
        cycles
    }

    fn group1(&mut self, ir: u16) {
        if ir & 0o200 != 0 {
            self.lac &= 0o10000;
        }
        if ir & 0o100 != 0 {
            self.lac &= 0o7777;
        }
        if ir & 0o40 != 0 {
            self.lac ^= 0o7777;
        }
        if ir & 0o20 != 0 {
            self.lac ^= 0o10000;
        }
        if ir & 1 != 0 {
            self.lac = (self.lac + 1) & 0o17777;
        }
        let l = self.lac;
        self.lac = match (ir >> 1) & 7 {
            0 => l,
            1 => (l & 0o10000) | ((l >> 6) & 0o77) | ((l & 0o77) << 6),
            2 => ((l << 1) | (l >> 12)) & 0o17777,
            3 => ((l << 2) | (l >> 11)) & 0o17777,
            4 => ((l >> 1) | (l << 12)) & 0o17777,
            5 => ((l >> 2) | (l << 11)) & 0o17777,
            // RAL RAR: the 8/E's AND path; RTL RTR: its address path.
            6 => l & (ir | 0o10000),
            _ => (l & 0o10000) | (self.pc.wrapping_sub(1) & 0o7600) | (ir & 0o177),
        };
    }

    fn group2(&mut self, ir: u16) {
        let ac = self.lac & 0o7777;
        let link = self.lac & 0o10000 != 0;
        let any = (ir & 0o100 != 0 && ac & 0o4000 != 0) || (ir & 0o40 != 0 && ac == 0) || (ir & 0o20 != 0 && link);
        // Bit 3 reverses the sense: skip when none of the conditions holds.
        let skip = if ir & 0o10 != 0 { !any } else { any };
        if skip {
            self.pc = (self.pc + 1) & 0o7777;
        }
        if ir & 0o200 != 0 {
            self.lac &= 0o10000;
        }
        if ir & 0o4 != 0 {
            self.lac |= self.sr & 0o7777;
        }
        if ir & 0o2 != 0 {
            self.halted = true;
        }
    }

    fn group3(&mut self, ir: u16) {
        let mq = self.mq;
        if ir & 0o200 != 0 {
            self.lac &= 0o10000;
        }
        if ir & 0o20 != 0 {
            self.mq = self.lac & 0o7777;
            self.lac &= 0o10000;
        }
        if ir & 0o100 != 0 {
            self.lac |= mq;
        }
    }

    fn skip_if(&mut self, c: bool) {
        if c {
            self.pc = (self.pc + 1) & 0o7777;
        }
    }

    fn iot(&mut self, ir: u16) {
        let device = (ir >> 3) & 0o77;
        let pulse = ir & 7;
        match device {
            0o00 => match pulse {
                0 => {
                    let on = self.ion;
                    self.skip_if(on);
                    self.ion = false;
                }
                1 => {
                    self.ion = true;
                    self.ion_delay = true;
                }
                2 => self.ion = false,
                3 => {
                    let r = self.tty.request();
                    self.skip_if(r);
                }
                4 => {
                    let l = self.lac & 0o10000;
                    self.lac = l
                        | (l >> 1)
                        | (u16::from(self.gtf) << 10)
                        | (u16::from(self.tty.request()) << 9)
                        | (u16::from(self.ion) << 7)
                        | self.sf;
                }
                5 => {
                    let ac = self.lac & 0o7777;
                    self.gtf = ac & 0o2000 != 0;
                    self.ib = (ac >> 3) & 7;
                    self.df = ac & 7;
                    self.lac = ((ac & 0o4000) << 1) | ac;
                    self.ion = true;
                    self.ion_delay = true;
                    self.cif_pending = true;
                }
                6 => {
                    let g = self.gtf;
                    self.skip_if(g);
                }
                _ => self.clear(),
            },
            0o20..=0o27 => {
                let f = (ir >> 3) & 7;
                match pulse {
                    // A field with no memory reads 0 and loses writes.
                    1 => self.df = f,
                    2 => {
                        self.ib = f;
                        self.cif_pending = true;
                    }
                    3 => {
                        self.df = f;
                        self.ib = f;
                        self.cif_pending = true;
                    }
                    4 => match device & 7 {
                        1 => self.lac |= self.df << 3,
                        2 => self.lac |= self.if_ << 3,
                        3 => self.lac |= self.sf,
                        4 => {
                            self.ib = (self.sf >> 3) & 7;
                            self.df = self.sf & 7;
                            self.cif_pending = true;
                        }
                        _ => {}
                    },
                    _ => self.unknown = Some(ir),
                }
            }
            0o03 => match pulse {
                0 => self.tty.key_flag = false,
                1 => {
                    let f = self.tty.key_flag;
                    self.skip_if(f);
                }
                2 => {
                    self.lac &= 0o10000;
                    self.tty.key_flag = false;
                }
                4 => self.lac |= u16::from(self.tty.key),
                5 => self.tty.interrupts = self.lac & 1 != 0,
                6 => {
                    self.lac = (self.lac & 0o10000) | u16::from(self.tty.key);
                    self.tty.key_flag = false;
                }
                _ => {}
            },
            0o04 => match pulse {
                0 => self.tty.print_flag = true,
                1 => {
                    let f = self.tty.print_flag;
                    self.skip_if(f);
                }
                2 => self.tty.print_flag = false,
                4 => {
                    let ac = self.lac;
                    self.tty.print(ac);
                }
                5 => {
                    let r = self.tty.request();
                    self.skip_if(r);
                }
                6 => {
                    let ac = self.lac;
                    self.tty.print(ac);
                }
                _ => {}
            },
            // Other devices are not fitted.
            _ => {}
        }
    }
}

/// Loads a paper tape in DEC's BIN format (leader, origin and data frames,
/// field settings, a checksum word, trailer) into memory. Returns the
/// words loaded.
///
/// # Errors
/// A bad checksum, or a tape without data.
pub fn load_bin(m: &mut Pdp8, tape: &[u8]) -> Result<usize, String> {
    // Skip the leader.
    let mut i = tape.iter().position(|&b| b != 0o200).ok_or("blank tape")?;
    let mut field = 0u16;
    let mut origin = 0u16;
    let mut sum = 0u16;
    // Data words wait one frame: the last one before the trailer is the
    // checksum, not data.
    let mut pending: Option<(u16, u16, u16, u16)> = None; // (field, addr, word, bytes' sum)
    let mut loaded = 0usize;
    while i < tape.len() {
        let b = tape[i];
        if b == 0o200 {
            break; // trailer
        }
        if b & 0o300 == 0o300 {
            field = u16::from((b >> 3) & 7);
            i += 1;
            continue;
        }
        let Some(&b2) = tape.get(i + 1) else { break };
        let word = (u16::from(b & 0o77) << 6) | u16::from(b2 & 0o77);
        let bytes = u16::from(b) + u16::from(b2);
        if let Some((f, a, w, s)) = pending.take() {
            m.write(f, a, w);
            sum = sum.wrapping_add(s);
            loaded += 1;
        }
        if b & 0o100 != 0 {
            origin = word;
            sum = sum.wrapping_add(bytes);
        } else {
            pending = Some((field, origin, word, bytes));
            origin = (origin + 1) & 0o7777;
        }
        i += 2;
    }
    let Some((_, _, checksum, _)) = pending else {
        return Err("no checksum on the tape".into());
    };
    if sum & 0o7777 != checksum {
        return Err(format!(
            "checksum error: tape says {checksum:04o}, frames add to {:04o}",
            sum & 0o7777
        ));
    }
    if loaded == 0 {
        return Err("no data on the tape".into());
    }
    Ok(loaded)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(m: &mut Pdp8, max: usize) {
        m.halted = false;
        for _ in 0..max {
            if m.halted {
                return;
            }
            m.step();
        }
    }

    #[test]
    fn adds_and_skips_and_jumps() {
        let mut m = Pdp8::new(4096);
        // 200: CLA CLL; TAD 210; TAD 211; DCA 212; HLT  with 210=7777, 211=2.
        for (a, w) in [
            (0o200, 0o7300),
            (0o201, 0o1210),
            (0o202, 0o1211),
            (0o203, 0o3212),
            (0o204, 0o7402),
        ] {
            m.write(0, a, w);
        }
        m.write(0, 0o210, 0o7777);
        m.write(0, 0o211, 2);
        m.pc = 0o200;
        run(&mut m, 100);
        assert_eq!(m.read(0, 0o212), 1);
        assert!(m.link(), "the carry went into the link");
        assert_eq!(m.pc, 0o205);
    }

    #[test]
    fn prints_through_the_teletype() {
        let mut m = Pdp8::new(4096);
        // 200: TAD 7, TLS, TSF, JMP .-1, HLT; 7 holds 'A'.
        for (a, w) in [
            (0o200, 0o1007),
            (0o201, 0o6046),
            (0o202, 0o6041),
            (0o203, 0o5202),
            (0o204, 0o7402),
        ] {
            m.write(0, a, w);
        }
        m.write(0, 7, 0o301);
        m.pc = 0o200;
        run(&mut m, 1000);
        assert_eq!(m.tty.output, b"A");
        assert!(m.halted);
    }

    #[test]
    fn loads_a_bin_tape() {
        // Origin 0200; words 7300, 7402; checksum; trailer.
        let frames: Vec<u8> = vec![0o102, 0o000, 0o073, 0o000, 0o074, 0o002];
        let sum: u16 = frames.iter().map(|&b| u16::from(b)).sum::<u16>() & 0o7777;
        let mut tape = vec![0o200; 4];
        tape.extend(&frames);
        tape.push((sum >> 6) as u8 & 0o77);
        tape.push(sum as u8 & 0o77);
        tape.extend([0o200; 4]);
        let mut m = Pdp8::new(4096);
        assert_eq!(load_bin(&mut m, &tape), Ok(2));
        assert_eq!((m.read(0, 0o200), m.read(0, 0o201)), (0o7300, 0o7402));
    }
}
