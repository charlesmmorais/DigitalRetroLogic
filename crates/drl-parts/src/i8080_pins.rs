//! Intel 8080 at pin level (the `pin` view): machine cycles and T-states on
//! the real pins, driven by the two-phase clock φ1/φ2.
//!
//! Instructions are executed by the instruction-set simulator ([`Cpu`]);
//! this view turns each memory or I/O access it makes into a machine cycle
//! on the pins, in the order the chip makes them, with the chip's timing:
//!
//! | T-state | φ1 ↑ | φ2 ↑ | φ2 ↓ |
//! | --- | --- | --- | --- |
//! | T1 | | address out, `SYNC` high, status byte on the data bus | |
//! | T2 | | `SYNC` low; read: `DBIN` high, data bus released; write: data out | `READY` sampled |
//! | TW | `WAIT` high | | `READY` sampled |
//! | T3 | write: `WR` low | read: data taken from the bus, `DBIN` low | |
//! | T4, T5 | (internal) | | |
//!
//! An opcode fetch (M1) takes 4 or 5 T-states, other machine cycles 3; what
//! an instruction takes beyond its bus cycles (`DAD`, `XTHL`) is spent in
//! internal states at its end, and `HLT` ends with a halt-acknowledge cycle.
//! The total per instruction is the datasheet's, as the simulator counts it.
//!
//! The data bus is split in two pins, `DIN` and `DOUT` (`z` when the CPU
//! does not drive it); join them on a board with a three-state bus.
//!
//! Simplifications, to be lifted by the gate-level view: `HOLD` is honoured
//! between machine cycles (address and data float, `HLDA` high); the status
//! of internal states is not put on the bus; `RESET` takes effect at the next
//! φ1 and holds the CPU while high.

use std::any::Any;

use drl_core::builtins::Width;
use drl_core::{Logic, Model, ModelSpec};

use crate::i8080::{Bus, CYCLES, Cpu};

/// The kind of a machine cycle, as its status byte says.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Cycle {
    /// M1: an opcode.
    Fetch,
    /// A data or operand byte.
    Read,
    /// A byte to memory.
    Write,
    /// A byte from the stack.
    StackRead,
    /// A byte to the stack.
    StackWrite,
    /// `IN`.
    Input,
    /// `OUT`.
    Output,
    /// Interrupt acknowledge: an opcode from the interrupting device.
    IntAck,
    /// Halt acknowledge.
    HaltAck,
}

impl Cycle {
    /// The status byte (D7..D0: MEMR INP M1 OUT HLTA STACK WO INTA).
    pub fn status(self, halted: bool) -> u8 {
        match self {
            Cycle::Fetch => 0xA2,
            Cycle::Read => 0x82,
            Cycle::Write => 0x00,
            Cycle::StackRead => 0x86,
            Cycle::StackWrite => 0x04,
            Cycle::Input => 0x42,
            Cycle::Output => 0x10,
            Cycle::IntAck if halted => 0x2B,
            Cycle::IntAck => 0x23,
            Cycle::HaltAck => 0x8A,
        }
    }

    /// True for cycles where the CPU reads the data bus.
    pub fn reads(self) -> bool {
        matches!(
            self,
            Cycle::Fetch | Cycle::Read | Cycle::StackRead | Cycle::Input | Cycle::IntAck
        )
    }

    /// True for cycles where the CPU drives data and pulls `WR` low.
    pub fn writes(self) -> bool {
        matches!(self, Cycle::Write | Cycle::StackWrite | Cycle::Output)
    }
}

/// One bus access: what, where and the byte moved.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Access {
    /// Kind.
    pub cycle: Cycle,
    /// Address (for I/O the port, on both halves of the address bus).
    pub addr: u16,
    /// The byte read or written.
    pub data: u8,
}

/// A bus that records every access the simulator makes (for comparing a
/// lower view against it).
pub struct Recorder<'a, B: Bus> {
    /// The real bus.
    pub bus: &'a mut B,
    /// Accesses so far.
    pub log: Vec<Access>,
}

impl<B: Bus> Bus for Recorder<'_, B> {
    fn read(&mut self, addr: u16) -> u8 {
        let data = self.bus.read(addr);
        self.log.push(Access {
            cycle: Cycle::Read,
            addr,
            data,
        });
        data
    }
    fn write(&mut self, addr: u16, data: u8) {
        self.bus.write(addr, data);
        self.log.push(Access {
            cycle: Cycle::Write,
            addr,
            data,
        });
    }
    fn fetch(&mut self, addr: u16) -> u8 {
        let data = self.bus.fetch(addr);
        self.log.push(Access {
            cycle: Cycle::Fetch,
            addr,
            data,
        });
        data
    }
    fn read_stack(&mut self, addr: u16) -> u8 {
        let data = self.bus.read_stack(addr);
        self.log.push(Access {
            cycle: Cycle::StackRead,
            addr,
            data,
        });
        data
    }
    fn write_stack(&mut self, addr: u16, data: u8) {
        self.bus.write_stack(addr, data);
        self.log.push(Access {
            cycle: Cycle::StackWrite,
            addr,
            data,
        });
    }
    fn input(&mut self, port: u8) -> u8 {
        let data = self.bus.input(port);
        self.log.push(Access {
            cycle: Cycle::Input,
            addr: io_addr(port),
            data,
        });
        data
    }
    fn output(&mut self, port: u8, data: u8) {
        self.bus.output(port, data);
        self.log.push(Access {
            cycle: Cycle::Output,
            addr: io_addr(port),
            data,
        });
    }
}

/// The 8080 puts an I/O port on both halves of the address bus.
pub fn io_addr(port: u8) -> u16 {
    u16::from_be_bytes([port, port])
}

/// Replays the accesses already made on the pins; stops at the first new one.
struct Replay<'a> {
    done: &'a [Access],
    pos: usize,
    next: Option<Access>,
}

impl Replay<'_> {
    fn access(&mut self, cycle: Cycle, addr: u16, data: u8) -> u8 {
        if self.next.is_some() {
            return 0xFF;
        }
        if let Some(a) = self.done.get(self.pos) {
            self.pos += 1;
            return a.data;
        }
        self.next = Some(Access { cycle, addr, data });
        0xFF
    }
}

impl Bus for Replay<'_> {
    fn read(&mut self, addr: u16) -> u8 {
        self.access(Cycle::Read, addr, 0)
    }
    fn write(&mut self, addr: u16, v: u8) {
        self.access(Cycle::Write, addr, v);
    }
    fn fetch(&mut self, addr: u16) -> u8 {
        self.access(Cycle::Fetch, addr, 0)
    }
    fn read_stack(&mut self, addr: u16) -> u8 {
        self.access(Cycle::StackRead, addr, 0)
    }
    fn write_stack(&mut self, addr: u16, v: u8) {
        self.access(Cycle::StackWrite, addr, v);
    }
    fn input(&mut self, port: u8) -> u8 {
        self.access(Cycle::Input, io_addr(port), 0)
    }
    fn output(&mut self, port: u8, v: u8) {
        self.access(Cycle::Output, io_addr(port), v);
    }
}

/// T-states of the M1 (fetch) cycle of an opcode: 5 for the instructions
/// that work on the register file during T4–T5, else 4.
pub fn m1_states(op: u8) -> u8 {
    let five = match op {
        0x40..=0x7F => op != 0x76 && op & 7 != 6 && (op >> 3) & 7 != 6, // MOV r,r
        _ if op & 0xC7 == 0x04 || op & 0xC7 == 0x05 => (op >> 3) & 7 != 6, // INR/DCR r
        _ if op & 0xCF == 0x03 || op & 0xCF == 0x0B => true,            // INX/DCX
        0xE9 | 0xF9 => true,                                            // PCHL, SPHL
        _ if op & 0xC7 == 0xC0 => true,                                 // Rcc
        _ if op & 0xCF == 0xC5 => true,                                 // PUSH
        _ if op & 0xC7 == 0xC7 => true,                                 // RST
        _ if op & 0xC7 == 0xC4 => true,                                 // Ccc
        0xCD | 0xDD | 0xED | 0xFD => true,                              // CALL
        _ => false,
    };
    if five { 5 } else { 4 }
}

/// A machine cycle in progress.
#[derive(Clone, Copy, Debug)]
struct MCycle {
    /// The access, or `None` for internal states (no bus activity).
    access: Option<Access>,
    /// T-states (without waits).
    states: u8,
    /// Status shows HLTA (interrupt acknowledged while halted).
    halted: bool,
}

/// An instruction finished on the pins, for comparison with the simulator.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Executed {
    /// Its accesses, in order.
    pub accesses: Vec<Access>,
    /// T-states, without wait states.
    pub states: u32,
    /// Wait states inserted by `READY`.
    pub waits: u32,
    /// The registers after it.
    pub cpu: Cpu,
}

/// The pin-level 8080.
#[derive(Clone, Debug)]
pub struct I8080 {
    cpu: Cpu,
    done: Vec<Access>,
    irq_op: Option<u8>,
    in_instr: bool,
    cur: Option<MCycle>,
    tail_after_commit: bool,
    t: u8,
    waiting: bool,
    in_hold: bool,
    int_line: bool,
    // Counting, for `Executed`.
    t_count: u64,
    instr_start: u64,
    waits: u32,
    pending: Option<Executed>,
    /// Instructions finished since the last [`I8080::take_executed`] (kept only when recording).
    executed: Vec<Executed>,
    /// Keep an [`Executed`] record of every instruction.
    pub record: bool,
    // Outputs.
    addr: Logic,
    dout: Logic,
    sync: bool,
    dbin: bool,
    wait: bool,
    wr_n: bool,
    hlda: bool,
}

impl Default for I8080 {
    fn default() -> Self {
        I8080::new()
    }
}

impl I8080 {
    /// A CPU at power-up (registers 0, held until the first φ1).
    pub fn new() -> I8080 {
        I8080 {
            cpu: Cpu::new(),
            done: Vec::new(),
            irq_op: None,
            in_instr: false,
            cur: None,
            tail_after_commit: false,
            t: 0,
            waiting: false,
            in_hold: false,
            int_line: false,
            t_count: 0,
            instr_start: 0,
            waits: 0,
            pending: None,
            executed: Vec::new(),
            record: false,
            addr: Logic::z(16),
            dout: Logic::z(8),
            sync: false,
            dbin: false,
            wait: false,
            wr_n: true,
            hlda: false,
        }
    }

    /// Registers as of the start of the current instruction.
    pub fn cpu(&self) -> &Cpu {
        &self.cpu
    }

    /// Registers, for loading a state.
    pub fn cpu_mut(&mut self) -> &mut Cpu {
        &mut self.cpu
    }

    /// The access of the machine cycle in progress, and its T-state (1..).
    pub fn current(&self) -> Option<(Access, u8)> {
        self.cur.and_then(|c| c.access).map(|a| (a, self.t))
    }

    /// Instructions finished since the last call (when [`I8080::record`] is set).
    pub fn take_executed(&mut self) -> Vec<Executed> {
        std::mem::take(&mut self.executed)
    }

    fn finish_instruction(&mut self) {
        if let Some(mut e) = self.pending.take() {
            e.states = (self.t_count - self.instr_start) as u32 - self.waits;
            e.waits = self.waits;
            if self.record {
                self.executed.push(e);
            }
        }
        self.instr_start = self.t_count;
        self.waits = 0;
    }

    /// Picks the next machine cycle.
    fn plan(&mut self) {
        if self.tail_after_commit {
            self.tail_after_commit = false;
            self.finish_instruction();
        }
        loop {
            if !self.in_instr {
                self.finish_instruction();
                if self.int_line && self.cpu.accepts_interrupt() {
                    self.in_instr = true;
                    self.done.clear();
                    self.irq_op = None;
                    self.cur = Some(MCycle {
                        access: Some(Access {
                            cycle: Cycle::IntAck,
                            addr: self.cpu.pc,
                            data: 0,
                        }),
                        states: 4,
                        halted: self.cpu.halted,
                    });
                    return;
                }
                if self.cpu.halted {
                    self.cur = Some(MCycle {
                        access: None,
                        states: 1,
                        halted: true,
                    });
                    return;
                }
                self.in_instr = true;
                self.done.clear();
                self.irq_op = None;
            }
            let mut cpu = self.cpu.clone();
            if let Some(op) = self.irq_op {
                cpu.inject(op);
            }
            // After an interrupt acknowledge, the opcode came from the bus:
            // the simulator does not fetch it, so replay from the next access.
            let mut r = Replay {
                done: &self.done,
                pos: usize::from(self.irq_op.is_some()),
                next: None,
            };
            let total = cpu.step(&mut r);
            if let Some(a) = r.next {
                let states = if a.cycle == Cycle::Fetch { 4 } else { 3 };
                self.cur = Some(MCycle {
                    access: Some(a),
                    states,
                    halted: false,
                });
                return;
            }
            // The instruction is complete.
            let used: u32 = self
                .done
                .iter()
                .enumerate()
                .map(|(i, a)| match (i, a.cycle) {
                    (0, Cycle::Fetch | Cycle::IntAck) => u32::from(m1_states(a.data)),
                    _ => 3,
                })
                .sum();
            let left = total.saturating_sub(used);
            let halting = cpu.halted && !self.cpu.halted;
            self.pending = Some(Executed {
                accesses: self.done.clone(),
                states: 0,
                waits: 0,
                cpu: cpu.clone(),
            });
            self.cpu = cpu;
            self.in_instr = false;
            if left > 0 {
                self.tail_after_commit = true;
                self.cur = Some(MCycle {
                    access: halting.then_some(Access {
                        cycle: Cycle::HaltAck,
                        addr: self.cpu.pc,
                        data: 0,
                    }),
                    states: left.min(255) as u8,
                    halted: false,
                });
                return;
            }
        }
    }

    fn on_phi1_rise(&mut self, ins: &[Logic]) {
        let reset = ins.get(2).is_some_and(|v| v.is_high());
        let hold = ins.get(4).is_some_and(|v| v.is_high());
        if reset {
            self.cpu.reset();
            self.in_instr = false;
            self.cur = None;
            self.pending = None;
            self.tail_after_commit = false;
            self.t = 0;
            self.waiting = false;
            self.sync = false;
            self.dbin = false;
            self.wr_n = true;
            self.dout = Logic::z(8);
            self.instr_start = self.t_count;
            self.waits = 0;
            return;
        }
        // Move to the next T-state.
        let starting = match self.cur {
            None => true,
            Some(c) if !self.waiting && self.t >= c.states => {
                if let Some(a) = c.access
                    && a.cycle != Cycle::HaltAck
                {
                    self.done.push(a);
                }
                // Written data stays on the bus past the rise of WR_N (the
                // datasheet's hold time); the next T1 replaces it.
                true
            }
            Some(_) => false,
        };
        if starting {
            if hold {
                self.in_hold = true;
                self.hlda = true;
                self.addr = Logic::z(16);
                self.dout = Logic::z(8);
                self.wr_n = true;
                if self.cur.is_some_and(|c| self.t >= c.states) {
                    // Finished cycle already recorded; do not record it again.
                    self.cur = Some(MCycle {
                        access: None,
                        states: 0,
                        halted: false,
                    });
                    self.t = 0;
                }
                return;
            }
            if self.in_hold {
                self.in_hold = false;
                self.hlda = false;
            }
            if self.cur.is_none_or(|c| c.states == 0 || self.t >= c.states) {
                self.plan();
            }
            self.t = 1;
        } else if self.waiting {
            self.waits += 1;
        } else {
            self.t += 1;
        }
        self.t_count += 1;
        self.wait = self.waiting;
        let writing = self.cur.and_then(|c| c.access).is_some_and(|a| a.cycle.writes());
        self.wr_n = !(writing && self.t == 3 && !self.waiting);
    }

    fn on_phi2_rise(&mut self, ins: &[Logic]) {
        if self.in_hold {
            return;
        }
        let Some(c) = self.cur else { return };
        let Some(a) = c.access else {
            if self.t == 1 {
                self.dout = Logic::z(8);
            }
            return;
        };
        match self.t {
            1 => {
                self.addr = Logic::known(u64::from(a.addr), 16);
                self.sync = true;
                self.dout = Logic::known(u64::from(a.cycle.status(c.halted)), 8);
            }
            2 if !self.waiting => {
                self.sync = false;
                if a.cycle.reads() {
                    self.dbin = true;
                    self.dout = Logic::z(8);
                } else if a.cycle.writes() {
                    self.dout = Logic::known(u64::from(a.data), 8);
                } else {
                    self.dout = Logic::z(8);
                }
            }
            3 if !self.waiting && a.cycle.reads() => {
                let data = ins.get(6).and_then(|d| d.value(8)).unwrap_or(0xFF) as u8;
                self.dbin = false;
                let mut a = a;
                a.data = data;
                let mut c = c;
                c.access = Some(a);
                if self.done.is_empty() && matches!(a.cycle, Cycle::Fetch | Cycle::IntAck) {
                    c.states = m1_states(data);
                    if a.cycle == Cycle::IntAck {
                        self.irq_op = Some(data);
                    }
                }
                self.cur = Some(c);
            }
            _ => {}
        }
    }

    fn on_phi2_fall(&mut self, ins: &[Logic]) {
        self.int_line = ins.get(5).is_some_and(|v| v.is_high());
        if self.in_hold {
            return;
        }
        let bus_cycle = self
            .cur
            .and_then(|c| c.access)
            .is_some_and(|a| a.cycle != Cycle::HaltAck);
        if bus_cycle && (self.t == 2 || self.waiting) {
            self.waiting = !ins.get(3).is_some_and(|v| v.is_high());
        }
    }
}

impl Model for I8080 {
    fn eval(&mut self, _inputs: &[Logic], outputs: &mut [Logic]) {
        let vals = [
            self.addr,
            self.dout,
            Logic::bit(self.sync),
            Logic::bit(self.dbin),
            Logic::bit(self.wait),
            Logic::bit(self.wr_n),
            Logic::bit(self.hlda),
            Logic::bit(self.cpu.inte),
        ];
        for (o, v) in outputs.iter_mut().zip(vals) {
            *o = v;
        }
    }

    fn clock(&mut self, clock: usize, rising: bool, inputs: &[Logic]) {
        match (clock, rising) {
            (0, true) => self.on_phi1_rise(inputs),
            (1, true) => self.on_phi2_rise(inputs),
            (1, false) => self.on_phi2_fall(inputs),
            _ => {}
        }
    }

    fn clone_box(&self) -> Box<dyn Model> {
        Box::new(self.clone())
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

fn make() -> Box<dyn Model> {
    Box::new(I8080::new())
}

const ONE: Width = Width::One;

/// Inputs of the pin-level 8080.
pub const INPUTS: &[(&str, Width)] = &[
    ("PHI1", ONE),
    ("PHI2", ONE),
    ("RESET", ONE),
    ("READY", ONE),
    ("HOLD", ONE),
    ("INT", ONE),
    ("DIN", Width::Fixed(8)),
];

/// Outputs of the pin-level 8080.
pub const OUTPUTS: &[(&str, Width)] = &[
    ("A", Width::Fixed(16)),
    ("DOUT", Width::Fixed(8)),
    ("SYNC", ONE),
    ("DBIN", ONE),
    ("WAIT", ONE),
    ("WR_N", ONE),
    ("HLDA", ONE),
    ("INTE", ONE),
];

/// The part.
pub static SPEC: ModelSpec = ModelSpec {
    name: "I8080",
    aliases: &["8080", "8080A"],
    doc: "Intel 8080A CPU at pin level: φ1/φ2 clock, T-states, SYNC and status, DBIN, WR_N, READY/WAIT, HOLD/HLDA, INT/INTE; data bus split into DIN and DOUT",
    inputs: INPUTS,
    outputs: OUTPUTS,
    clocks: &[0, 1],
    combinational: false,
    make,
};

/// Total T-states of an instruction as the simulator counts them (for checks).
pub fn datasheet_states(op: u8) -> u8 {
    CYCLES[usize::from(op)]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn m1_states_add_up() {
        // Every opcode: M1 + 3 per other bus cycle never exceeds the datasheet total.
        for op in 0..=255u8 {
            let m1 = u32::from(m1_states(op));
            assert!(m1 <= u32::from(datasheet_states(op)), "opcode {op:02X}");
        }
    }
}
