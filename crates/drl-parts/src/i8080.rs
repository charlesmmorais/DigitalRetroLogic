//! Intel 8080: instruction-set simulator (the `txn` view of the part).
//!
//! It runs one instruction at a time against a [`Bus`] (memory and I/O
//! ports) and counts T-states as the 8080 datasheet gives them, so timing
//! loops run at the right speed. It is the reference the lower views of the
//! 8080 (pin level, gate level) are checked against, and it is itself
//! checked by the 8080 test programs CPUDIAG and 8080EXER.
//!
//! Flags follow the real 8080, including the details 8080EXER checks: the
//! auxiliary carry of `ANA` (OR of bit 3 of the operands), of subtraction
//! (no borrow from bit 4) and of `INR`/`DCR`; bit 1 of the flag byte reads 1,
//! bits 3 and 5 read 0. Undocumented opcodes do what they do on the chip:
//! `08 10 18 20 28 30 38` are `NOP`, `CB` is `JMP`, `D9` is `RET`,
//! `DD ED FD` are `CALL`.

/// Memory and I/O as the 8080 sees them.
pub trait Bus {
    /// Reads a byte of memory.
    fn read(&mut self, addr: u16) -> u8;
    /// Writes a byte of memory.
    fn write(&mut self, addr: u16, value: u8);
    /// `IN port`.
    fn input(&mut self, port: u8) -> u8;
    /// `OUT port`.
    fn output(&mut self, port: u8, value: u8);

    /// Reads an opcode (an M1 fetch cycle). Defaults to [`Bus::read`].
    fn fetch(&mut self, addr: u16) -> u8 {
        self.read(addr)
    }

    /// Reads a byte of the stack (`POP`, `RET`, `XTHL`). Defaults to [`Bus::read`].
    fn read_stack(&mut self, addr: u16) -> u8 {
        self.read(addr)
    }

    /// Writes a byte of the stack (`PUSH`, `CALL`, `RST`, `XTHL`). Defaults to [`Bus::write`].
    fn write_stack(&mut self, addr: u16, value: u8) {
        self.write(addr, value);
    }
}

/// The five 8080 flags.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Flags {
    /// Sign (bit 7 of the result).
    pub s: bool,
    /// Zero.
    pub z: bool,
    /// Auxiliary carry (from bit 3).
    pub ac: bool,
    /// Parity (even).
    pub p: bool,
    /// Carry.
    pub cy: bool,
}

impl Flags {
    /// As the 8080 pushes them: `S Z 0 AC 0 P 1 CY`.
    pub fn to_byte(self) -> u8 {
        u8::from(self.s) << 7
            | u8::from(self.z) << 6
            | u8::from(self.ac) << 4
            | u8::from(self.p) << 2
            | 0x02
            | u8::from(self.cy)
    }

    /// From a byte popped into PSW.
    pub fn from_byte(b: u8) -> Flags {
        Flags {
            s: b & 0x80 != 0,
            z: b & 0x40 != 0,
            ac: b & 0x10 != 0,
            p: b & 0x04 != 0,
            cy: b & 0x01 != 0,
        }
    }
}

/// T-states of each opcode (conditional calls and returns: when not taken;
/// 6 more when taken).
#[rustfmt::skip]
pub const CYCLES: [u8; 256] = [
//  0   1   2   3   4   5   6   7   8   9   A   B   C   D   E   F
    4, 10,  7,  5,  5,  5,  7,  4,  4, 10,  7,  5,  5,  5,  7,  4, // 0
    4, 10,  7,  5,  5,  5,  7,  4,  4, 10,  7,  5,  5,  5,  7,  4, // 1
    4, 10, 16,  5,  5,  5,  7,  4,  4, 10, 16,  5,  5,  5,  7,  4, // 2
    4, 10, 13,  5, 10, 10, 10,  4,  4, 10, 13,  5,  5,  5,  7,  4, // 3
    5,  5,  5,  5,  5,  5,  7,  5,  5,  5,  5,  5,  5,  5,  7,  5, // 4
    5,  5,  5,  5,  5,  5,  7,  5,  5,  5,  5,  5,  5,  5,  7,  5, // 5
    5,  5,  5,  5,  5,  5,  7,  5,  5,  5,  5,  5,  5,  5,  7,  5, // 6
    7,  7,  7,  7,  7,  7,  7,  7,  5,  5,  5,  5,  5,  5,  7,  5, // 7
    4,  4,  4,  4,  4,  4,  7,  4,  4,  4,  4,  4,  4,  4,  7,  4, // 8
    4,  4,  4,  4,  4,  4,  7,  4,  4,  4,  4,  4,  4,  4,  7,  4, // 9
    4,  4,  4,  4,  4,  4,  7,  4,  4,  4,  4,  4,  4,  4,  7,  4, // A
    4,  4,  4,  4,  4,  4,  7,  4,  4,  4,  4,  4,  4,  4,  7,  4, // B
    5, 10, 10, 10, 11, 11,  7, 11,  5, 10, 10, 10, 11, 17,  7, 11, // C
    5, 10, 10, 10, 11, 11,  7, 11,  5, 10, 10, 10, 11, 17,  7, 11, // D
    5, 10, 10, 18, 11, 11,  7, 11,  5,  5, 10,  4, 11, 17,  7, 11, // E
    5, 10, 10,  4, 11, 11,  7, 11,  5,  5, 10,  4, 11, 17,  7, 11, // F
];

fn parity(v: u8) -> bool {
    v.count_ones().is_multiple_of(2)
}

/// The 8080's registers and state.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Cpu {
    /// Accumulator.
    pub a: u8,
    /// Register B.
    pub b: u8,
    /// Register C.
    pub c: u8,
    /// Register D.
    pub d: u8,
    /// Register E.
    pub e: u8,
    /// Register H.
    pub h: u8,
    /// Register L.
    pub l: u8,
    /// Stack pointer.
    pub sp: u16,
    /// Program counter.
    pub pc: u16,
    /// Flags.
    pub f: Flags,
    /// Interrupts enabled (`INTE`).
    pub inte: bool,
    /// Stopped by `HLT` (until an interrupt).
    pub halted: bool,
    /// T-states run since power-up.
    pub cycles: u64,
    /// Instructions run since power-up.
    pub instructions: u64,
    ei_pending: bool,
    irq: Option<u8>,
}

impl Cpu {
    /// A CPU as after `RESET`: PC 0, interrupts off, other registers 0.
    pub fn new() -> Cpu {
        Cpu::default()
    }

    /// `RESET`: PC to 0, interrupts off, out of `HLT` (registers kept, as on the chip).
    pub fn reset(&mut self) {
        self.pc = 0;
        self.inte = false;
        self.ei_pending = false;
        self.halted = false;
        self.irq = None;
    }

    /// BC.
    pub fn bc(&self) -> u16 {
        u16::from_be_bytes([self.b, self.c])
    }

    /// DE.
    pub fn de(&self) -> u16 {
        u16::from_be_bytes([self.d, self.e])
    }

    /// HL.
    pub fn hl(&self) -> u16 {
        u16::from_be_bytes([self.h, self.l])
    }

    /// A and the flags, as `PUSH PSW` stores them.
    pub fn psw(&self) -> u16 {
        u16::from_be_bytes([self.a, self.f.to_byte()])
    }

    fn set_bc(&mut self, v: u16) {
        [self.b, self.c] = v.to_be_bytes();
    }

    fn set_de(&mut self, v: u16) {
        [self.d, self.e] = v.to_be_bytes();
    }

    fn set_hl(&mut self, v: u16) {
        [self.h, self.l] = v.to_be_bytes();
    }

    /// Requests an interrupt: when interrupts are enabled, the CPU runs
    /// `opcode` (normally an `RST n` put on the bus by the interrupting
    /// device) instead of the next instruction. Returns false if interrupts
    /// are disabled (the request is dropped, as `INT` would be ignored).
    pub fn interrupt(&mut self, opcode: u8) -> bool {
        if self.inte && !self.ei_pending {
            self.irq = Some(opcode);
            true
        } else {
            false
        }
    }

    /// True if an interrupt would be taken before the next instruction.
    pub fn accepts_interrupt(&self) -> bool {
        self.inte && !self.ei_pending
    }

    /// Runs `opcode` as the next instruction, as if an interrupting device
    /// had put it on the bus (no check of `INTE`: the caller did it).
    pub fn inject(&mut self, opcode: u8) {
        self.irq = Some(opcode);
    }

    /// Runs one instruction (or one `HLT` wait of 4 states); returns its T-states.
    pub fn step<B: Bus>(&mut self, bus: &mut B) -> u32 {
        let enable_after = std::mem::take(&mut self.ei_pending);
        let op = match self.irq.take() {
            Some(op) => {
                self.inte = false;
                self.halted = false;
                op
            }
            None if self.halted => {
                self.cycles += 4;
                return 4;
            }
            None => {
                let op = bus.fetch(self.pc);
                self.pc = self.pc.wrapping_add(1);
                op
            }
        };
        let n = self.execute(bus, op);
        if enable_after {
            self.inte = true;
        }
        self.cycles += u64::from(n);
        self.instructions += 1;
        n
    }

    fn fetch_byte<B: Bus>(&mut self, bus: &mut B) -> u8 {
        let v = bus.read(self.pc);
        self.pc = self.pc.wrapping_add(1);
        v
    }

    fn fetch_word<B: Bus>(&mut self, bus: &mut B) -> u16 {
        let lo = self.fetch_byte(bus);
        let hi = self.fetch_byte(bus);
        u16::from_le_bytes([lo, hi])
    }

    fn read_word<B: Bus>(bus: &mut B, addr: u16) -> u16 {
        u16::from_le_bytes([bus.read(addr), bus.read(addr.wrapping_add(1))])
    }

    fn write_word<B: Bus>(bus: &mut B, addr: u16, v: u16) {
        let [lo, hi] = v.to_le_bytes();
        bus.write(addr, lo);
        bus.write(addr.wrapping_add(1), hi);
    }

    /// Pushes high byte first, as the 8080 does (SP-1 then SP-2).
    fn push<B: Bus>(&mut self, bus: &mut B, v: u16) {
        let [lo, hi] = v.to_le_bytes();
        self.sp = self.sp.wrapping_sub(1);
        bus.write_stack(self.sp, hi);
        self.sp = self.sp.wrapping_sub(1);
        bus.write_stack(self.sp, lo);
    }

    fn pop<B: Bus>(&mut self, bus: &mut B) -> u16 {
        let lo = bus.read_stack(self.sp);
        let hi = bus.read_stack(self.sp.wrapping_add(1));
        self.sp = self.sp.wrapping_add(2);
        u16::from_le_bytes([lo, hi])
    }

    /// Register `r` by its 3-bit code (B C D E H L M A).
    fn reg<B: Bus>(&mut self, bus: &mut B, r: u8) -> u8 {
        match r & 7 {
            0 => self.b,
            1 => self.c,
            2 => self.d,
            3 => self.e,
            4 => self.h,
            5 => self.l,
            6 => bus.read(self.hl()),
            _ => self.a,
        }
    }

    fn set_reg<B: Bus>(&mut self, bus: &mut B, r: u8, v: u8) {
        match r & 7 {
            0 => self.b = v,
            1 => self.c = v,
            2 => self.d = v,
            3 => self.e = v,
            4 => self.h = v,
            5 => self.l = v,
            6 => bus.write(self.hl(), v),
            _ => self.a = v,
        }
    }

    /// Register pair by its 2-bit code (BC DE HL SP).
    fn pair(&self, p: u8) -> u16 {
        match p & 3 {
            0 => self.bc(),
            1 => self.de(),
            2 => self.hl(),
            _ => self.sp,
        }
    }

    fn set_pair(&mut self, p: u8, v: u16) {
        match p & 3 {
            0 => self.set_bc(v),
            1 => self.set_de(v),
            2 => self.set_hl(v),
            _ => self.sp = v,
        }
    }

    fn zsp(&mut self, v: u8) {
        self.f.z = v == 0;
        self.f.s = v & 0x80 != 0;
        self.f.p = parity(v);
    }

    /// `a + b + carry`, setting every flag.
    fn add(&mut self, a: u8, b: u8, carry: bool) -> u8 {
        let sum = u16::from(a) + u16::from(b) + u16::from(carry);
        let r = sum as u8;
        let carries = sum ^ u16::from(a) ^ u16::from(b);
        self.f.cy = carries & 0x100 != 0;
        self.f.ac = carries & 0x10 != 0;
        self.zsp(r);
        r
    }

    /// `a - b - borrow`, as the 8080 does it: `a + !b + !borrow`, carry inverted.
    fn sub(&mut self, a: u8, b: u8, borrow: bool) -> u8 {
        let r = self.add(a, !b, !borrow);
        self.f.cy = !self.f.cy;
        r
    }

    /// The ALU operation `op` (ADD ADC SUB SBB ANA XRA ORA CMP) on A and `v`.
    fn alu(&mut self, op: u8, v: u8) {
        let a = self.a;
        match op & 7 {
            0 => self.a = self.add(a, v, false),
            1 => {
                let c = self.f.cy;
                self.a = self.add(a, v, c);
            }
            2 => self.a = self.sub(a, v, false),
            3 => {
                let c = self.f.cy;
                self.a = self.sub(a, v, c);
            }
            4 => {
                self.a = a & v;
                self.f.cy = false;
                self.f.ac = (a | v) & 0x08 != 0;
                self.zsp(self.a);
            }
            5 => {
                self.a = a ^ v;
                self.f.cy = false;
                self.f.ac = false;
                self.zsp(self.a);
            }
            6 => {
                self.a = a | v;
                self.f.cy = false;
                self.f.ac = false;
                self.zsp(self.a);
            }
            _ => {
                self.sub(a, v, false);
            }
        }
    }

    /// Condition `cc` (NZ Z NC C PO PE P M).
    fn cond(&self, cc: u8) -> bool {
        match cc & 7 {
            0 => !self.f.z,
            1 => self.f.z,
            2 => !self.f.cy,
            3 => self.f.cy,
            4 => !self.f.p,
            5 => self.f.p,
            6 => !self.f.s,
            _ => self.f.s,
        }
    }

    fn daa(&mut self) {
        let a = self.a;
        let (lo, hi) = (a & 0x0F, a >> 4);
        let mut correction = 0u8;
        let mut cy = self.f.cy;
        if self.f.ac || lo > 9 {
            correction |= 0x06;
        }
        if self.f.cy || hi > 9 || (hi >= 9 && lo > 9) {
            correction |= 0x60;
            cy = true;
        }
        self.a = self.add(a, correction, false);
        self.f.cy = cy;
    }

    #[allow(clippy::too_many_lines)]
    fn execute<B: Bus>(&mut self, bus: &mut B, op: u8) -> u32 {
        let mut extra = 0u32;
        match op {
            // NOP and its undocumented copies.
            0x00 | 0x08 | 0x10 | 0x18 | 0x20 | 0x28 | 0x30 | 0x38 => {}
            // LXI
            0x01 | 0x11 | 0x21 | 0x31 => {
                let v = self.fetch_word(bus);
                self.set_pair(op >> 4, v);
            }
            0x02 => bus.write(self.bc(), self.a),
            0x12 => bus.write(self.de(), self.a),
            0x0A => self.a = bus.read(self.bc()),
            0x1A => self.a = bus.read(self.de()),
            0x22 => {
                let addr = self.fetch_word(bus);
                Cpu::write_word(bus, addr, self.hl());
            }
            0x2A => {
                let addr = self.fetch_word(bus);
                let v = Cpu::read_word(bus, addr);
                self.set_hl(v);
            }
            0x32 => {
                let addr = self.fetch_word(bus);
                bus.write(addr, self.a);
            }
            0x3A => {
                let addr = self.fetch_word(bus);
                self.a = bus.read(addr);
            }
            // INX / DCX
            0x03 | 0x13 | 0x23 | 0x33 => {
                let p = op >> 4;
                self.set_pair(p, self.pair(p).wrapping_add(1));
            }
            0x0B | 0x1B | 0x2B | 0x3B => {
                let p = op >> 4;
                self.set_pair(p, self.pair(p).wrapping_sub(1));
            }
            // INR / DCR
            0x04 | 0x0C | 0x14 | 0x1C | 0x24 | 0x2C | 0x34 | 0x3C => {
                let r = op >> 3;
                let v = self.reg(bus, r).wrapping_add(1);
                self.f.ac = v & 0x0F == 0;
                self.zsp(v);
                self.set_reg(bus, r, v);
            }
            0x05 | 0x0D | 0x15 | 0x1D | 0x25 | 0x2D | 0x35 | 0x3D => {
                let r = op >> 3;
                let v = self.reg(bus, r).wrapping_sub(1);
                self.f.ac = v & 0x0F != 0x0F;
                self.zsp(v);
                self.set_reg(bus, r, v);
            }
            // MVI
            0x06 | 0x0E | 0x16 | 0x1E | 0x26 | 0x2E | 0x36 | 0x3E => {
                let v = self.fetch_byte(bus);
                self.set_reg(bus, op >> 3, v);
            }
            // DAD
            0x09 | 0x19 | 0x29 | 0x39 => {
                let r = u32::from(self.hl()) + u32::from(self.pair(op >> 4));
                self.f.cy = r > 0xFFFF;
                self.set_hl(r as u16);
            }
            // Rotates
            0x07 => {
                self.f.cy = self.a & 0x80 != 0;
                self.a = self.a.rotate_left(1);
            }
            0x0F => {
                self.f.cy = self.a & 1 != 0;
                self.a = self.a.rotate_right(1);
            }
            0x17 => {
                let c = self.f.cy;
                self.f.cy = self.a & 0x80 != 0;
                self.a = self.a << 1 | u8::from(c);
            }
            0x1F => {
                let c = self.f.cy;
                self.f.cy = self.a & 1 != 0;
                self.a = self.a >> 1 | u8::from(c) << 7;
            }
            0x27 => self.daa(),
            0x2F => self.a = !self.a,
            0x37 => self.f.cy = true,
            0x3F => self.f.cy = !self.f.cy,
            0x76 => self.halted = true,
            // MOV
            0x40..=0x7F => {
                let v = self.reg(bus, op);
                self.set_reg(bus, op >> 3, v);
            }
            // ALU with a register
            0x80..=0xBF => {
                let v = self.reg(bus, op);
                self.alu(op >> 3, v);
            }
            // ALU with an immediate
            0xC6 | 0xCE | 0xD6 | 0xDE | 0xE6 | 0xEE | 0xF6 | 0xFE => {
                let v = self.fetch_byte(bus);
                self.alu(op >> 3, v);
            }
            // Rcc
            0xC0 | 0xC8 | 0xD0 | 0xD8 | 0xE0 | 0xE8 | 0xF0 | 0xF8 => {
                if self.cond(op >> 3) {
                    self.pc = self.pop(bus);
                    extra = 6;
                }
            }
            // POP
            0xC1 | 0xD1 | 0xE1 => {
                let v = self.pop(bus);
                self.set_pair(op >> 4, v);
            }
            0xF1 => {
                let [a, f] = self.pop(bus).to_be_bytes();
                self.a = a;
                self.f = Flags::from_byte(f);
            }
            // PUSH
            0xC5 | 0xD5 | 0xE5 => {
                let v = self.pair(op >> 4);
                self.push(bus, v);
            }
            0xF5 => {
                let v = self.psw();
                self.push(bus, v);
            }
            // Jcc / JMP
            0xC2 | 0xCA | 0xD2 | 0xDA | 0xE2 | 0xEA | 0xF2 | 0xFA => {
                let addr = self.fetch_word(bus);
                if self.cond(op >> 3) {
                    self.pc = addr;
                }
            }
            0xC3 | 0xCB => self.pc = self.fetch_word(bus),
            // Ccc / CALL
            0xC4 | 0xCC | 0xD4 | 0xDC | 0xE4 | 0xEC | 0xF4 | 0xFC => {
                let addr = self.fetch_word(bus);
                if self.cond(op >> 3) {
                    let pc = self.pc;
                    self.push(bus, pc);
                    self.pc = addr;
                    extra = 6;
                }
            }
            0xCD | 0xDD | 0xED | 0xFD => {
                let addr = self.fetch_word(bus);
                let pc = self.pc;
                self.push(bus, pc);
                self.pc = addr;
            }
            0xC9 | 0xD9 => self.pc = self.pop(bus),
            // RST
            0xC7 | 0xCF | 0xD7 | 0xDF | 0xE7 | 0xEF | 0xF7 | 0xFF => {
                let pc = self.pc;
                self.push(bus, pc);
                self.pc = u16::from(op & 0x38);
            }
            0xD3 => {
                let port = self.fetch_byte(bus);
                bus.output(port, self.a);
            }
            0xDB => {
                let port = self.fetch_byte(bus);
                self.a = bus.input(port);
            }
            0xE3 => {
                // Reads SP, SP+1, then writes SP+1 (H), SP (L), as the chip does.
                let lo = bus.read_stack(self.sp);
                let hi = bus.read_stack(self.sp.wrapping_add(1));
                bus.write_stack(self.sp.wrapping_add(1), self.h);
                bus.write_stack(self.sp, self.l);
                self.set_hl(u16::from_le_bytes([lo, hi]));
            }
            0xE9 => self.pc = self.hl(),
            0xEB => {
                let (de, hl) = (self.de(), self.hl());
                self.set_de(hl);
                self.set_hl(de);
            }
            0xF3 => {
                self.inte = false;
                self.ei_pending = false;
            }
            0xFB => self.ei_pending = true,
            0xF9 => self.sp = self.hl(),
        }
        u32::from(CYCLES[usize::from(op)]) + extra
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Ram {
        mem: Vec<u8>,
        out: Vec<(u8, u8)>,
    }

    impl Bus for Ram {
        fn read(&mut self, a: u16) -> u8 {
            self.mem[usize::from(a)]
        }
        fn write(&mut self, a: u16, v: u8) {
            self.mem[usize::from(a)] = v;
        }
        fn input(&mut self, port: u8) -> u8 {
            port ^ 0xFF
        }
        fn output(&mut self, port: u8, v: u8) {
            self.out.push((port, v));
        }
    }

    fn run(program: &[u8], steps: usize) -> (Cpu, Ram) {
        let mut ram = Ram {
            mem: vec![0; 65536],
            out: Vec::new(),
        };
        ram.mem[..program.len()].copy_from_slice(program);
        let mut cpu = Cpu::new();
        for _ in 0..steps {
            cpu.step(&mut ram);
        }
        (cpu, ram)
    }

    #[test]
    fn add_sets_carry_aux_and_parity() {
        // MVI A,0x8F; ADI 0x71 -> 0x00, CY AC Z P
        let (cpu, _) = run(&[0x3E, 0x8F, 0xC6, 0x71], 2);
        assert_eq!(cpu.a, 0);
        assert_eq!(
            cpu.f,
            Flags {
                s: false,
                z: true,
                ac: true,
                p: true,
                cy: true
            }
        );
        assert_eq!(cpu.f.to_byte(), 0x57);
    }

    #[test]
    fn subtract_borrows_and_compare_keeps_a() {
        // MVI A,0x3E; SUI 0x3E -> 0, no borrow, AC set (no borrow from bit 4)
        let (cpu, _) = run(&[0x3E, 0x3E, 0xD6, 0x3E], 2);
        assert_eq!((cpu.a, cpu.f.z, cpu.f.cy, cpu.f.ac), (0, true, false, true));
        // MVI A,5; CPI 6 -> borrow, A unchanged
        let (cpu, _) = run(&[0x3E, 0x05, 0xFE, 0x06], 2);
        assert_eq!((cpu.a, cpu.f.cy, cpu.f.s), (5, true, true));
    }

    #[test]
    fn daa_adjusts_bcd() {
        // MVI A,0x9B; DAA -> 0x01 with carry (Intel manual example)
        let (cpu, _) = run(&[0x3E, 0x9B, 0x27], 2);
        assert_eq!((cpu.a, cpu.f.cy, cpu.f.ac), (0x01, true, true));
        // 0x38 + 0x45 = 0x7D -> DAA -> 0x83
        let (cpu, _) = run(&[0x3E, 0x38, 0xC6, 0x45, 0x27], 3);
        assert_eq!((cpu.a, cpu.f.cy), (0x83, false));
    }

    #[test]
    fn ana_aux_carry_is_the_or_of_bit_3() {
        // MVI A,0x08; ANI 0x00 -> 0, AC=1 on the 8080
        let (cpu, _) = run(&[0x3E, 0x08, 0xE6, 0x00], 2);
        assert_eq!((cpu.a, cpu.f.ac, cpu.f.cy), (0, true, false));
    }

    #[test]
    fn stack_calls_and_psw() {
        // LXI SP,0x100; MVI A,0x12; STC; PUSH PSW; POP B; CALL 0x20; HLT ... 0x20: RET
        let mut p = vec![0x31, 0x00, 0x01, 0x3E, 0x12, 0x37, 0xF5, 0xC1, 0xCD, 0x20, 0x00, 0x76];
        p.resize(0x20, 0);
        p.push(0xC9);
        let (cpu, _) = run(&p, 8);
        assert_eq!(cpu.bc(), 0x1203, "A and flags S Z 0 AC 0 P 1 CY");
        assert_eq!(cpu.sp, 0x100);
        assert!(cpu.halted);
        assert_eq!(cpu.pc, 0x0C);
    }

    #[test]
    fn cycle_counts() {
        // NOP(4) MVI(7) MOV M,A(7) JMP(10) -> at 0: then CALL not taken? use CNZ with Z set.
        let (cpu, _) = run(&[0x00, 0x3E, 0x00, 0xB7, 0xC4, 0x00, 0x00, 0xCC, 0x20, 0x00], 5);
        // NOP 4, MVI 7, ORA A 4 (Z=1), CNZ not taken 11, CZ taken 17
        assert_eq!(cpu.cycles, 4 + 7 + 4 + 11 + 17);
    }

    #[test]
    fn io_and_interrupts() {
        // EI; NOP; HLT  -- interrupt RST 1 after EI's delay
        let mut p = vec![0x31, 0x00, 0x10, 0xFB, 0x00, 0x76];
        p.resize(8, 0);
        p.extend([0x3E, 0x42, 0xD3, 0x07, 0x76]); // at 8: MVI A,42h; OUT 7; HLT
        let mut ram = Ram {
            mem: vec![0; 65536],
            out: Vec::new(),
        };
        ram.mem[..p.len()].copy_from_slice(&p);
        let mut cpu = Cpu::new();
        cpu.step(&mut ram); // LXI
        cpu.step(&mut ram); // EI
        assert!(!cpu.interrupt(0xCF), "EI takes effect after the next instruction");
        cpu.step(&mut ram); // NOP
        cpu.step(&mut ram); // HLT
        assert!(cpu.halted);
        assert!(cpu.interrupt(0xCF));
        for _ in 0..3 {
            cpu.step(&mut ram);
        }
        assert_eq!(ram.out, vec![(7, 0x42)]);
        assert!(!cpu.inte, "an interrupt disables interrupts");
    }
}
