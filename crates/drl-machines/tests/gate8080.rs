//! The gate-level 8080 (the vm80a core, a replica of the 8080 from its die,
//! synthesised by Yosys and imported: `third_party/vm80a/vm80a_core.drl`)
//! against the pin-level 8080, instruction by instruction: the same bus
//! cycles (kind from the status byte, address, data) in the same order, in
//! the same number of T-states.
//!
//! Both run a CP/M test program from the same memory image
//! (`bios_image`: a BDOS that prints on port 1, a halt on warm boot).
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use std::path::PathBuf;

use drl_core::{Library, Logic, Model, flatten};
use drl_engine_compiled::{Options, Sim};
use drl_format::{Dialect, compile};
use drl_machines::cpm::{CONSOLE_PORT, bios_image};
use drl_parts::i8080_pins::{Access, Cycle, Executed, I8080};

/// One instruction seen on the bus.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Instr {
    accesses: Vec<Access>,
    states: u32,
}

fn cycle_of(status: u8) -> Option<Cycle> {
    Some(match status {
        0xA2 => Cycle::Fetch,
        0x82 => Cycle::Read,
        0x00 => Cycle::Write,
        0x86 => Cycle::StackRead,
        0x04 => Cycle::StackWrite,
        0x42 => Cycle::Input,
        0x10 => Cycle::Output,
        0x23 | 0x2B => Cycle::IntAck,
        _ => return None,
    })
}

// ------------------------------------------------------------------------
// The gate-level 8080
// ------------------------------------------------------------------------

struct Gate {
    sim: Sim,
    i: [usize; 8],
    o: [usize; 6],
    mem: Vec<u8>,
    printed: Vec<u8>,
    status: u8,
    cur: Option<Access>,
    instr: Option<Instr>,
    done: Vec<Instr>,
    tstates: u32,
    last_dbin: bool,
    last_wr: bool,
    halted: bool,
}

const CLK: usize = 0;
const F1: usize = 1;
const F2: usize = 2;
const RESET: usize = 3;
const DIN: usize = 4;

impl Gate {
    fn new(mem: Vec<u8>) -> Gate {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../third_party/vm80a/vm80a_core.drl");
        let src = std::fs::read_to_string(path).expect("vm80a_core.drl");
        let chips = compile(&src, &Library::new(), Dialect::Drl).unwrap_or_else(|e| panic!("{e:?}"));
        let nl = flatten(&Library::new(), &chips[0]).expect("flatten");
        let sim = Sim::new(nl, Options::default());
        let i = [
            "PIN_CLK",
            "PIN_F1",
            "PIN_F2",
            "PIN_RESET",
            "PIN_DIN",
            "PIN_READY",
            "PIN_HOLD",
            "PIN_INT",
        ]
        .map(|n| sim.input_index(n).unwrap_or_else(|| panic!("no input {n}")));
        let o = ["PIN_A", "PIN_DOUT", "PIN_SYNC", "PIN_DBIN", "PIN_WR_N", "PIN_DENA"]
            .map(|n| sim.output_index(n).unwrap_or_else(|| panic!("no output {n}")));
        let mut g = Gate {
            sim,
            i,
            o,
            mem,
            printed: Vec::new(),
            status: 0,
            cur: None,
            instr: None,
            done: Vec::new(),
            tstates: 0,
            last_dbin: false,
            last_wr: true,
            halted: false,
        };
        g.input(5, 1, 1); // READY
        g.input(6, 0, 1); // HOLD
        g.input(7, 0, 1); // INT
        g.input(DIN, 0xFF, 8);
        g.input(RESET, 1, 1);
        for _ in 0..16 {
            g.tstate();
        }
        g.input(RESET, 0, 1);
        g.done.clear();
        g.instr = None;
        g
    }

    fn input(&mut self, k: usize, v: u64, w: u32) {
        self.sim.set_input(self.i[k], Logic::known(v, w));
    }

    fn out(&self, k: usize, w: u32) -> Option<u64> {
        self.sim.output(self.o[k]).value(w)
    }

    /// One clock: low, then high (the core acts on the rising edge).
    fn clock(&mut self) {
        for level in [0, 1] {
            self.input(CLK, level, 1);
            assert!(self.sim.settle(), "did not settle");
            self.bus();
        }
    }

    /// One T-state, as the vm80a testbench makes it: a clock with F1, then
    /// a clock with F2.
    fn tstate(&mut self) {
        self.input(F1, 1, 1);
        self.clock();
        self.input(F1, 0, 1);
        self.input(F2, 1, 1);
        self.clock();
        self.input(F2, 0, 1);
        self.tstates += 1;
    }

    /// Watches the bus and answers it like memory and I/O.
    fn bus(&mut self) {
        let a = self.out(0, 16).unwrap_or(0) as u16;
        let sync = self.out(2, 1) == Some(1);
        let dbin = self.out(3, 1) == Some(1);
        let wr = self.out(4, 1) == Some(1);
        let dena = self.out(5, 1) == Some(1);
        if sync && dena {
            let st = self.out(1, 8).unwrap_or(0) as u8;
            if self.cur.is_none() || st != self.status {
                self.status = st;
                self.cur = cycle_of(st).map(|cycle| Access {
                    cycle,
                    addr: a,
                    data: 0,
                });
                if st & 0x08 != 0 {
                    self.halted = true;
                }
                if st & 0x20 != 0 {
                    // M1: a new instruction starts.
                    if let Some(mut i) = self.instr.take() {
                        i.states = self.tstates - i.states;
                        self.done.push(i);
                    }
                    self.instr = Some(Instr {
                        accesses: Vec::new(),
                        states: self.tstates,
                    });
                }
            }
        }
        if dbin {
            let v = match self.cur.map(|c| c.cycle) {
                Some(Cycle::Input) => 0xFF,
                _ => self.mem[usize::from(a)],
            };
            self.input(DIN, u64::from(v), 8);
            if let Some(c) = self.cur.as_mut() {
                c.data = v;
            }
        }
        if self.last_dbin && !dbin {
            self.finish();
        }
        if !wr && self.last_wr {
            let v = self.out(1, 8).unwrap_or(0) as u8;
            if let Some(c) = self.cur.as_mut() {
                c.data = v;
                match c.cycle {
                    Cycle::Output if a as u8 == CONSOLE_PORT => self.printed.push(v),
                    Cycle::Output => {}
                    _ => self.mem[usize::from(a)] = v,
                }
            }
        }
        if wr && !self.last_wr {
            self.finish();
        }
        self.last_dbin = dbin;
        self.last_wr = wr;
    }

    fn finish(&mut self) {
        if let (Some(c), Some(i)) = (self.cur.take(), self.instr.as_mut()) {
            i.accesses.push(c);
        }
    }
}

// ------------------------------------------------------------------------
// The pin-level 8080 on the same image
// ------------------------------------------------------------------------

struct Pins {
    cpu: I8080,
    ins: Vec<Logic>,
    outs: Vec<Logic>,
    mem: Vec<u8>,
    status: u8,
    last_wr: bool,
}

impl Pins {
    fn new(mem: Vec<u8>) -> Pins {
        let mut cpu = I8080::new();
        cpu.record = true;
        let mut ins = vec![Logic::bit(false); 7];
        ins[3] = Logic::bit(true); // READY
        Pins {
            cpu,
            ins,
            outs: vec![Logic::z(1); 8],
            mem,
            status: 0,
            last_wr: true,
        }
    }

    /// Runs T-states until an instruction finishes.
    fn next(&mut self) -> Executed {
        loop {
            self.ins[0] = Logic::bit(true);
            self.cpu.clock(0, true, &self.ins);
            self.cpu.eval(&self.ins, &mut self.outs);
            let wr = self.outs[5].is_high();
            if self.last_wr && !wr {
                let a = self.outs[0].value(16).unwrap_or(0) as usize;
                let d = self.outs[1].value(8).unwrap_or(0) as u8;
                if self.status & 0x10 == 0 {
                    self.mem[a] = d;
                }
            }
            self.last_wr = wr;
            self.ins[0] = Logic::bit(false);
            self.cpu.clock(0, false, &self.ins);
            self.ins[1] = Logic::bit(true);
            self.cpu.clock(1, true, &self.ins);
            self.cpu.eval(&self.ins, &mut self.outs);
            if self.outs[2].is_high() {
                self.status = self.outs[1].value(8).unwrap_or(0) as u8;
            }
            if self.outs[3].is_high() {
                let a = self.outs[0].value(16).unwrap_or(0) as usize;
                let v = if self.status & 0x40 != 0 { 0xFF } else { self.mem[a] };
                self.ins[6] = Logic::known(u64::from(v), 8);
            }
            self.ins[1] = Logic::bit(false);
            self.cpu.clock(1, false, &self.ins);
            if let Some(e) = self.cpu.take_executed().pop() {
                return e;
            }
        }
    }
}

// ------------------------------------------------------------------------
// The comparison
// ------------------------------------------------------------------------

/// Runs `program` on both until the gate-level CPU halts; returns what it printed.
fn compare(program: &[u8], max_instructions: usize) -> String {
    let image = bios_image(program);
    let mut gate = Gate::new(image.clone());
    let mut pins = Pins::new(image);
    let mut n = 0usize;
    while !gate.halted && n < max_instructions {
        gate.tstate();
        for g in std::mem::take(&mut gate.done) {
            let p = pins.next();
            let want = Instr {
                accesses: p.accesses.clone(),
                states: p.states,
            };
            assert_eq!(
                g, want,
                "instruction {n}: gate level (left) and pin level (right) differ"
            );
            n += 1;
        }
    }
    assert!(n > 0, "no instruction ran");
    println!("{n} instructions identical on the gate-level and pin-level 8080");
    String::from_utf8_lossy(&gate.printed).into_owned()
}

#[test]
fn hello_on_the_gate_level_8080() {
    // MVI C,9; LXI D,msg; CALL 5; JMP 0; msg: "HELLO, GATES$"
    let mut p = vec![0x0E, 0x09, 0x11, 0x0B, 0x01, 0xCD, 0x05, 0x00, 0xC3, 0x00, 0x00];
    p.extend(b"HELLO, GATES$");
    assert_eq!(compare(&p, 10_000), "HELLO, GATES");
}

fn test_program(name: &str) -> Option<Vec<u8>> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../media/cpu_tests");
    std::fs::read(dir.join(name)).ok().or_else(|| {
        eprintln!("note: {name} not found; test skipped");
        None
    })
}

#[test]
fn cpudiag_on_the_gate_level_8080() {
    if let Some(p) = test_program("TST8080.COM") {
        let out = compare(&p, 1_000_000);
        assert!(out.contains("CPU IS OPERATIONAL"), "{out}");
    }
}

#[test]
fn preliminary_on_the_gate_level_8080() {
    if let Some(p) = test_program("8080PRE.COM") {
        let out = compare(&p, 1_000_000);
        assert!(out.contains("8080 Preliminary tests complete"), "{out}");
    }
}
