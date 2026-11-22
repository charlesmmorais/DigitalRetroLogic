//! The MOS 6502 (NMOS) as an instruction-set simulator, cycle by cycle.
//!
//! The 6502 uses the bus on every clock cycle, reading when it has nothing
//! to read (the "dummy" accesses of the data sheets and of 64doc). This
//! simulator makes exactly those accesses, in order, so one bus access is
//! one cycle and a run can be compared with the transistor-level 6502
//! access by access. Decimal mode follows the NMOS chip (N, V and Z from
//! the binary result where the NMOS part gives them so). Undocumented
//! opcodes halt the simulator ([`Mos6502::jammed`]).

/// What the 6502 is connected to: one access per cycle.
pub trait Bus {
    /// A read cycle (R/W high).
    fn read(&mut self, addr: u16) -> u8;
    /// A write cycle (R/W low).
    fn write(&mut self, addr: u16, value: u8);
}

/// Status flags, as bits of P.
pub mod flag {
    /// Carry.
    pub const C: u8 = 0x01;
    /// Zero.
    pub const Z: u8 = 0x02;
    /// Interrupt disable.
    pub const I: u8 = 0x04;
    /// Decimal mode.
    pub const D: u8 = 0x08;
    /// Break (only in the copy pushed by BRK and PHP).
    pub const B: u8 = 0x10;
    /// Always 1 when pushed.
    pub const U: u8 = 0x20;
    /// Overflow.
    pub const V: u8 = 0x40;
    /// Negative.
    pub const N: u8 = 0x80;
}

/// The CPU's registers and interrupt lines.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mos6502 {
    /// Accumulator.
    pub a: u8,
    /// Index X.
    pub x: u8,
    /// Index Y.
    pub y: u8,
    /// Stack pointer (the stack is page 1).
    pub s: u8,
    /// Status (B and bit 5 are not stored).
    pub p: u8,
    /// Program counter.
    pub pc: u16,
    /// Cycles run.
    pub cycles: u64,
    /// IRQ line held low (level).
    pub irq: bool,
    /// NMI line: a falling edge is latched.
    pub nmi: bool,
    nmi_last: bool,
    nmi_pending: bool,
    /// An undocumented opcode stopped the CPU.
    pub jammed: Option<u8>,
}

impl Default for Mos6502 {
    fn default() -> Self {
        Mos6502::new()
    }
}

/// A bus that counts cycles.
struct Cycles<'a, B: Bus> {
    bus: &'a mut B,
    n: u64,
}

impl<B: Bus> Cycles<'_, B> {
    fn r(&mut self, a: u16) -> u8 {
        self.n += 1;
        self.bus.read(a)
    }
    fn w(&mut self, a: u16, v: u8) {
        self.n += 1;
        self.bus.write(a, v);
    }
}

/// How an instruction reaches its operand.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Imm,
    Zp,
    ZpX,
    ZpY,
    Abs,
    AbsX,
    AbsY,
    IndX,
    IndY,
}

/// What an instruction does with its operand.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Read,
    Write,
    Rmw,
}

impl Mos6502 {
    /// A CPU before reset.
    pub fn new() -> Mos6502 {
        Mos6502 {
            a: 0,
            x: 0,
            y: 0,
            s: 0xFD,
            p: flag::I | flag::U,
            pc: 0,
            cycles: 0,
            irq: false,
            nmi: false,
            nmi_last: false,
            nmi_pending: false,
            jammed: None,
        }
    }

    /// P as pushed by PHP and BRK (B and bit 5 set) or by an interrupt.
    fn pushed_p(&self, brk: bool) -> u8 {
        self.p | flag::U | if brk { flag::B } else { 0 }
    }

    fn set_nz(&mut self, v: u8) {
        self.p &= !(flag::N | flag::Z);
        if v == 0 {
            self.p |= flag::Z;
        }
        self.p |= v & flag::N;
    }

    fn flag(&self, f: u8) -> bool {
        self.p & f != 0
    }

    fn set(&mut self, f: u8, on: bool) {
        if on {
            self.p |= f;
        } else {
            self.p &= !f;
        }
    }

    /// The reset sequence: 7 cycles, three stack reads, then the vector at
    /// FFFC.
    pub fn reset<B: Bus>(&mut self, bus: &mut B) {
        let mut c = Cycles { bus, n: 0 };
        c.r(self.pc);
        c.r(self.pc);
        for _ in 0..3 {
            c.r(0x100 | u16::from(self.s));
            self.s = self.s.wrapping_sub(1);
        }
        self.p |= flag::I;
        let lo = c.r(0xFFFC);
        let hi = c.r(0xFFFD);
        self.pc = u16::from_le_bytes([lo, hi]);
        self.jammed = None;
        self.cycles += c.n;
    }

    /// Runs one instruction (or takes an interrupt). Returns its cycles.
    pub fn step<B: Bus>(&mut self, bus: &mut B) -> u32 {
        if self.jammed.is_some() {
            return 0;
        }
        if self.nmi && !self.nmi_last {
            self.nmi_pending = true;
        }
        self.nmi_last = self.nmi;
        let mut c = Cycles { bus, n: 0 };
        if self.nmi_pending {
            self.nmi_pending = false;
            self.interrupt(&mut c, 0xFFFA);
        } else if self.irq && !self.flag(flag::I) {
            self.interrupt(&mut c, 0xFFFE);
        } else {
            let op = c.r(self.pc);
            self.pc = self.pc.wrapping_add(1);
            self.execute(&mut c, op);
        }
        self.cycles += c.n;
        c.n as u32
    }

    fn push<B: Bus>(&mut self, c: &mut Cycles<'_, B>, v: u8) {
        c.w(0x100 | u16::from(self.s), v);
        self.s = self.s.wrapping_sub(1);
    }

    fn pull<B: Bus>(&mut self, c: &mut Cycles<'_, B>) -> u8 {
        self.s = self.s.wrapping_add(1);
        c.r(0x100 | u16::from(self.s))
    }

    fn interrupt<B: Bus>(&mut self, c: &mut Cycles<'_, B>, vector: u16) {
        c.r(self.pc);
        c.r(self.pc);
        let [lo, hi] = self.pc.to_le_bytes();
        self.push(c, hi);
        self.push(c, lo);
        let p = self.pushed_p(false);
        self.push(c, p);
        self.p |= flag::I;
        let lo = c.r(vector);
        let hi = c.r(vector + 1);
        self.pc = u16::from_le_bytes([lo, hi]);
    }

    fn fetch<B: Bus>(&mut self, c: &mut Cycles<'_, B>) -> u8 {
        let v = c.r(self.pc);
        self.pc = self.pc.wrapping_add(1);
        v
    }

    /// The effective address of a memory operand, with the dummy reads of
    /// the addressing mode. `Imm` gives the address of the operand byte.
    fn address<B: Bus>(&mut self, c: &mut Cycles<'_, B>, mode: Mode, kind: Kind) -> u16 {
        match mode {
            Mode::Imm => {
                let a = self.pc;
                self.pc = self.pc.wrapping_add(1);
                a
            }
            Mode::Zp => u16::from(self.fetch(c)),
            Mode::ZpX | Mode::ZpY => {
                let base = self.fetch(c);
                c.r(u16::from(base));
                let i = if mode == Mode::ZpX { self.x } else { self.y };
                u16::from(base.wrapping_add(i))
            }
            Mode::Abs => {
                let lo = self.fetch(c);
                let hi = self.fetch(c);
                u16::from_le_bytes([lo, hi])
            }
            Mode::AbsX | Mode::AbsY => {
                let lo = self.fetch(c);
                let hi = self.fetch(c);
                let i = if mode == Mode::AbsX { self.x } else { self.y };
                self.indexed(c, lo, hi, i, kind)
            }
            Mode::IndX => {
                let ptr = self.fetch(c);
                c.r(u16::from(ptr));
                let p = ptr.wrapping_add(self.x);
                let lo = c.r(u16::from(p));
                let hi = c.r(u16::from(p.wrapping_add(1)));
                u16::from_le_bytes([lo, hi])
            }
            Mode::IndY => {
                let ptr = self.fetch(c);
                let lo = c.r(u16::from(ptr));
                let hi = c.r(u16::from(ptr.wrapping_add(1)));
                self.indexed(c, lo, hi, self.y, kind)
            }
        }
    }

    /// Adds an index to `hi:lo`: the CPU first reads with the low byte
    /// added and the high byte not yet carried; reads skip that cycle when
    /// no page is crossed.
    fn indexed<B: Bus>(&mut self, c: &mut Cycles<'_, B>, lo: u8, hi: u8, i: u8, kind: Kind) -> u16 {
        let (l, carry) = lo.overflowing_add(i);
        let addr = u16::from_le_bytes([lo, hi]).wrapping_add(u16::from(i));
        if carry || kind != Kind::Read {
            c.r(u16::from_le_bytes([l, hi]));
        }
        addr
    }

    fn read_op<B: Bus>(&mut self, c: &mut Cycles<'_, B>, mode: Mode) -> u8 {
        let a = self.address(c, mode, Kind::Read);
        c.r(a)
    }

    fn write_op<B: Bus>(&mut self, c: &mut Cycles<'_, B>, mode: Mode, v: u8) {
        let a = self.address(c, mode, Kind::Write);
        c.w(a, v);
    }

    /// Read, write the old value back (as the NMOS chip does), write the new.
    fn rmw<B: Bus>(&mut self, c: &mut Cycles<'_, B>, mode: Mode, f: impl FnOnce(&mut Self, u8) -> u8) {
        let a = self.address(c, mode, Kind::Rmw);
        let v = c.r(a);
        c.w(a, v);
        let n = f(self, v);
        c.w(a, n);
    }

    fn adc(&mut self, b: u8) {
        let a = self.a;
        let carry = u16::from(self.flag(flag::C));
        let bin = u16::from(a) + u16::from(b) + carry;
        if self.flag(flag::D) {
            let mut lo = u16::from(a & 0x0F) + u16::from(b & 0x0F) + carry;
            if lo >= 0x0A {
                lo = ((lo + 6) & 0x0F) + 0x10;
            }
            let mut r = u16::from(a & 0xF0) + u16::from(b & 0xF0) + lo;
            // N and V come from the result before the high digit is adjusted.
            let n = r as u8 & 0x80 != 0;
            let v = (!(a ^ b) & (a ^ r as u8)) & 0x80 != 0;
            if r >= 0xA0 {
                r += 0x60;
            }
            self.set(flag::C, r >= 0x100);
            self.set(flag::Z, bin as u8 == 0);
            self.set(flag::N, n);
            self.set(flag::V, v);
            self.a = r as u8;
        } else {
            let r = bin as u8;
            self.set(flag::C, bin > 0xFF);
            self.set(flag::V, (!(a ^ b) & (a ^ r)) & 0x80 != 0);
            self.a = r;
            self.set_nz(r);
        }
    }

    fn sbc(&mut self, b: u8) {
        let a = self.a;
        let borrow = i16::from(!self.flag(flag::C));
        let bin = i16::from(a) - i16::from(b) - borrow;
        let r = bin as u8;
        // The flags come from the binary subtraction on the NMOS chip.
        self.set(flag::C, bin >= 0);
        self.set(flag::V, ((a ^ b) & (a ^ r)) & 0x80 != 0);
        self.set_nz(r);
        if self.flag(flag::D) {
            let mut lo = i16::from(a & 0x0F) - i16::from(b & 0x0F) - borrow;
            if lo < 0 {
                lo = ((lo - 6) & 0x0F) - 0x10;
            }
            let mut d = i16::from(a & 0xF0) - i16::from(b & 0xF0) + lo;
            if d < 0 {
                d -= 0x60;
            }
            self.a = d as u8;
        } else {
            self.a = r;
        }
    }

    fn cmp(&mut self, reg: u8, v: u8) {
        let r = reg.wrapping_sub(v);
        self.set(flag::C, reg >= v);
        self.set_nz(r);
    }

    fn asl(&mut self, v: u8) -> u8 {
        self.set(flag::C, v & 0x80 != 0);
        let r = v << 1;
        self.set_nz(r);
        r
    }

    fn lsr(&mut self, v: u8) -> u8 {
        self.set(flag::C, v & 1 != 0);
        let r = v >> 1;
        self.set_nz(r);
        r
    }

    fn rol(&mut self, v: u8) -> u8 {
        let c = u8::from(self.flag(flag::C));
        self.set(flag::C, v & 0x80 != 0);
        let r = (v << 1) | c;
        self.set_nz(r);
        r
    }

    fn ror(&mut self, v: u8) -> u8 {
        let c = if self.flag(flag::C) { 0x80 } else { 0 };
        self.set(flag::C, v & 1 != 0);
        let r = (v >> 1) | c;
        self.set_nz(r);
        r
    }

    fn branch<B: Bus>(&mut self, c: &mut Cycles<'_, B>, taken: bool) {
        let off = self.fetch(c) as i8;
        if !taken {
            return;
        }
        c.r(self.pc);
        let target = self.pc.wrapping_add(off as u16);
        if target & 0xFF00 != self.pc & 0xFF00 {
            c.r((self.pc & 0xFF00) | (target & 0x00FF));
        }
        self.pc = target;
    }

    /// The operand mode of the regular ALU group (`aaabbbcc` with cc = 01).
    fn group1_mode(op: u8) -> Mode {
        match (op >> 2) & 7 {
            0 => Mode::IndX,
            1 => Mode::Zp,
            2 => Mode::Imm,
            3 => Mode::Abs,
            4 => Mode::IndY,
            5 => Mode::ZpX,
            6 => Mode::AbsY,
            _ => Mode::AbsX,
        }
    }

    #[allow(clippy::too_many_lines)]
    fn execute<B: Bus>(&mut self, c: &mut Cycles<'_, B>, op: u8) {
        use Mode::*;
        match op {
            // ---- ALU group: ORA AND EOR ADC STA LDA CMP SBC ----
            _ if op & 3 == 1 && op != 0x89 => {
                let mode = Self::group1_mode(op);
                match op >> 5 {
                    0 => {
                        let v = self.read_op(c, mode);
                        self.a |= v;
                        self.set_nz(self.a);
                    }
                    1 => {
                        let v = self.read_op(c, mode);
                        self.a &= v;
                        self.set_nz(self.a);
                    }
                    2 => {
                        let v = self.read_op(c, mode);
                        self.a ^= v;
                        self.set_nz(self.a);
                    }
                    3 => {
                        let v = self.read_op(c, mode);
                        self.adc(v);
                    }
                    4 => self.write_op(c, mode, self.a),
                    5 => {
                        self.a = self.read_op(c, mode);
                        self.set_nz(self.a);
                    }
                    6 => {
                        let v = self.read_op(c, mode);
                        self.cmp(self.a, v);
                    }
                    _ => {
                        let v = self.read_op(c, mode);
                        self.sbc(v);
                    }
                }
            }
            // ---- Shifts and INC/DEC on memory ----
            0x06 | 0x16 | 0x0E | 0x1E => self.rmw(c, rmw_mode(op), Self::asl),
            0x26 | 0x36 | 0x2E | 0x3E => self.rmw(c, rmw_mode(op), Self::rol),
            0x46 | 0x56 | 0x4E | 0x5E => self.rmw(c, rmw_mode(op), Self::lsr),
            0x66 | 0x76 | 0x6E | 0x7E => self.rmw(c, rmw_mode(op), Self::ror),
            0xC6 | 0xD6 | 0xCE | 0xDE => self.rmw(c, rmw_mode(op), |s, v| {
                let r = v.wrapping_sub(1);
                s.set_nz(r);
                r
            }),
            0xE6 | 0xF6 | 0xEE | 0xFE => self.rmw(c, rmw_mode(op), |s, v| {
                let r = v.wrapping_add(1);
                s.set_nz(r);
                r
            }),
            // ---- Accumulator shifts ----
            0x0A | 0x2A | 0x4A | 0x6A => {
                c.r(self.pc);
                self.a = match op {
                    0x0A => self.asl(self.a),
                    0x2A => self.rol(self.a),
                    0x4A => self.lsr(self.a),
                    _ => self.ror(self.a),
                };
            }
            // ---- Loads and stores of X and Y ----
            0xA2 | 0xA6 | 0xB6 | 0xAE | 0xBE => {
                let mode = match op {
                    0xA2 => Imm,
                    0xA6 => Zp,
                    0xB6 => ZpY,
                    0xAE => Abs,
                    _ => AbsY,
                };
                self.x = self.read_op(c, mode);
                self.set_nz(self.x);
            }
            0xA0 | 0xA4 | 0xB4 | 0xAC | 0xBC => {
                let mode = match op {
                    0xA0 => Imm,
                    0xA4 => Zp,
                    0xB4 => ZpX,
                    0xAC => Abs,
                    _ => AbsX,
                };
                self.y = self.read_op(c, mode);
                self.set_nz(self.y);
            }
            0x86 => self.write_op(c, Zp, self.x),
            0x96 => self.write_op(c, ZpY, self.x),
            0x8E => self.write_op(c, Abs, self.x),
            0x84 => self.write_op(c, Zp, self.y),
            0x94 => self.write_op(c, ZpX, self.y),
            0x8C => self.write_op(c, Abs, self.y),
            // ---- Compares of X and Y, BIT ----
            0xE0 | 0xE4 | 0xEC => {
                let v = self.read_op(c, cpx_mode(op));
                self.cmp(self.x, v);
            }
            0xC0 | 0xC4 | 0xCC => {
                let v = self.read_op(c, cpx_mode(op));
                self.cmp(self.y, v);
            }
            0x24 | 0x2C => {
                let v = self.read_op(c, if op == 0x24 { Zp } else { Abs });
                self.set(flag::Z, self.a & v == 0);
                self.set(flag::N, v & 0x80 != 0);
                self.set(flag::V, v & 0x40 != 0);
            }
            // ---- Branches ----
            0x10 => self.branch(c, !self.flag(flag::N)),
            0x30 => self.branch(c, self.flag(flag::N)),
            0x50 => self.branch(c, !self.flag(flag::V)),
            0x70 => self.branch(c, self.flag(flag::V)),
            0x90 => self.branch(c, !self.flag(flag::C)),
            0xB0 => self.branch(c, self.flag(flag::C)),
            0xD0 => self.branch(c, !self.flag(flag::Z)),
            0xF0 => self.branch(c, self.flag(flag::Z)),
            // ---- Jumps and subroutines ----
            0x4C => {
                let lo = self.fetch(c);
                let hi = c.r(self.pc);
                self.pc = u16::from_le_bytes([lo, hi]);
            }
            0x6C => {
                let lo = self.fetch(c);
                let hi = self.fetch(c);
                let ptr = u16::from_le_bytes([lo, hi]);
                let l = c.r(ptr);
                // The pointer's high byte is read from the same page.
                let h = c.r((ptr & 0xFF00) | (ptr.wrapping_add(1) & 0x00FF));
                self.pc = u16::from_le_bytes([l, h]);
            }
            0x20 => {
                let lo = self.fetch(c);
                c.r(0x100 | u16::from(self.s));
                let [pl, ph] = self.pc.to_le_bytes();
                self.push(c, ph);
                self.push(c, pl);
                let hi = c.r(self.pc);
                self.pc = u16::from_le_bytes([lo, hi]);
            }
            0x60 => {
                c.r(self.pc);
                c.r(0x100 | u16::from(self.s));
                let lo = self.pull(c);
                let hi = self.pull(c);
                self.pc = u16::from_le_bytes([lo, hi]);
                c.r(self.pc);
                self.pc = self.pc.wrapping_add(1);
            }
            0x40 => {
                c.r(self.pc);
                c.r(0x100 | u16::from(self.s));
                let p = self.pull(c);
                self.p = (p & !flag::B) | flag::U;
                let lo = self.pull(c);
                let hi = self.pull(c);
                self.pc = u16::from_le_bytes([lo, hi]);
            }
            0x00 => {
                c.r(self.pc);
                self.pc = self.pc.wrapping_add(1);
                let [lo, hi] = self.pc.to_le_bytes();
                self.push(c, hi);
                self.push(c, lo);
                let p = self.pushed_p(true);
                self.push(c, p);
                self.p |= flag::I;
                let l = c.r(0xFFFE);
                let h = c.r(0xFFFF);
                self.pc = u16::from_le_bytes([l, h]);
            }
            // ---- Stack ----
            0x48 | 0x08 => {
                c.r(self.pc);
                let v = if op == 0x48 { self.a } else { self.pushed_p(true) };
                self.push(c, v);
            }
            0x68 | 0x28 => {
                c.r(self.pc);
                c.r(0x100 | u16::from(self.s));
                let v = self.pull(c);
                if op == 0x68 {
                    self.a = v;
                    self.set_nz(v);
                } else {
                    self.p = (v & !flag::B) | flag::U;
                }
            }
            // ---- Implied, two cycles ----
            0x18 | 0x38 | 0x58 | 0x78 | 0xB8 | 0xD8 | 0xF8 | 0xAA | 0xA8 | 0x8A | 0x98 | 0xBA | 0x9A | 0xE8 | 0xC8
            | 0xCA | 0x88 | 0xEA => {
                c.r(self.pc);
                match op {
                    0x18 => self.set(flag::C, false),
                    0x38 => self.set(flag::C, true),
                    0x58 => self.set(flag::I, false),
                    0x78 => self.set(flag::I, true),
                    0xB8 => self.set(flag::V, false),
                    0xD8 => self.set(flag::D, false),
                    0xF8 => self.set(flag::D, true),
                    0xAA => {
                        self.x = self.a;
                        self.set_nz(self.x);
                    }
                    0xA8 => {
                        self.y = self.a;
                        self.set_nz(self.y);
                    }
                    0x8A => {
                        self.a = self.x;
                        self.set_nz(self.a);
                    }
                    0x98 => {
                        self.a = self.y;
                        self.set_nz(self.a);
                    }
                    0xBA => {
                        self.x = self.s;
                        self.set_nz(self.x);
                    }
                    0x9A => self.s = self.x,
                    0xE8 => {
                        self.x = self.x.wrapping_add(1);
                        self.set_nz(self.x);
                    }
                    0xC8 => {
                        self.y = self.y.wrapping_add(1);
                        self.set_nz(self.y);
                    }
                    0xCA => {
                        self.x = self.x.wrapping_sub(1);
                        self.set_nz(self.x);
                    }
                    0x88 => {
                        self.y = self.y.wrapping_sub(1);
                        self.set_nz(self.y);
                    }
                    _ => {}
                }
            }
            _ => {
                self.pc = self.pc.wrapping_sub(1);
                self.jammed = Some(op);
            }
        }
    }
}

fn rmw_mode(op: u8) -> Mode {
    match (op >> 3) & 3 {
        0 => Mode::Zp,
        1 => Mode::Abs,
        2 => Mode::ZpX,
        _ => Mode::AbsX,
    }
}

fn cpx_mode(op: u8) -> Mode {
    match op & 0x0F {
        0x00 => Mode::Imm,
        0x04 => Mode::Zp,
        _ => Mode::Abs,
    }
}

/// Names of the documented opcodes, for traces (`None` for the others).
pub fn mnemonic(op: u8) -> Option<&'static str> {
    const ALU: [&str; 8] = ["ORA", "AND", "EOR", "ADC", "STA", "LDA", "CMP", "SBC"];
    Some(match op {
        _ if op & 3 == 1 && op != 0x89 => ALU[(op >> 5) as usize],
        0x00 => "BRK",
        0x20 => "JSR",
        0x40 => "RTI",
        0x60 => "RTS",
        0x4C | 0x6C => "JMP",
        0x10 => "BPL",
        0x30 => "BMI",
        0x50 => "BVC",
        0x70 => "BVS",
        0x90 => "BCC",
        0xB0 => "BCS",
        0xD0 => "BNE",
        0xF0 => "BEQ",
        0xEA => "NOP",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Mem(Vec<u8>, Vec<(u16, u8, bool)>);

    impl Bus for Mem {
        fn read(&mut self, a: u16) -> u8 {
            let v = self.0[usize::from(a)];
            self.1.push((a, v, true));
            v
        }
        fn write(&mut self, a: u16, v: u8) {
            self.0[usize::from(a)] = v;
            self.1.push((a, v, false));
        }
    }

    fn run(program: &[u8], steps: usize) -> (Mos6502, Mem) {
        let mut m = Mem(vec![0; 0x10000], Vec::new());
        m.0[0x0200..0x0200 + program.len()].copy_from_slice(program);
        m.0[0xFFFC] = 0x00;
        m.0[0xFFFD] = 0x02;
        let mut cpu = Mos6502::new();
        cpu.reset(&mut m);
        m.1.clear();
        for _ in 0..steps {
            cpu.step(&mut m);
        }
        (cpu, m)
    }

    #[test]
    fn cycle_counts_of_common_instructions() {
        // LDA #1 (2), STA $10 (3), LDA $1000,X across a page (5), JSR/RTS (6+6).
        let (cpu, _) = run(&[0xA9, 0x01, 0x85, 0x10], 2);
        assert_eq!(cpu.cycles - 7, 5);
        let (cpu, m) = run(&[0xA2, 0xFF, 0xBD, 0x01, 0x10], 2);
        assert_eq!(cpu.cycles - 7, 2 + 5);
        // The dummy read at 1000 (page not yet carried), then 1100.
        let reads: Vec<u16> = m.1.iter().map(|x| x.0).collect();
        assert_eq!(&reads[reads.len() - 2..], &[0x1000, 0x1100]);
        let (cpu, _) = run(&[0x20, 0x06, 0x02, 0xEA, 0xEA, 0xEA, 0x60], 2);
        assert_eq!(cpu.cycles - 7, 12);
        assert_eq!(cpu.pc, 0x0203);
    }

    #[test]
    fn decimal_mode() {
        // SED; CLC; LDA #$58; ADC #$46 -> $04, carry; SEC; LDA #$12; SBC #$21 -> $91, borrow.
        let (cpu, _) = run(&[0xF8, 0x18, 0xA9, 0x58, 0x69, 0x46], 4);
        assert_eq!((cpu.a, cpu.p & flag::C), (0x04, flag::C));
        let (cpu, _) = run(&[0xF8, 0x38, 0xA9, 0x12, 0xE9, 0x21], 4);
        assert_eq!((cpu.a, cpu.p & flag::C), (0x91, 0));
    }
}
