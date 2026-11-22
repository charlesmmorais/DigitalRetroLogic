//! DBL's B8 computer (`examples/dbl/b8.dbl`) on the DRL compiled engine,
//! against the reference model of its specification (from DBL's tests).
//! Programs are keyed in through the front panel: EXAMINE, DEPOSIT, RUN, STEP.
//!
//! In DBL the RAM and terminal are clocked by `NOT(CLK)`, because a
//! zero-delay engine without two-phase updates lets them see the registers'
//! new values. The same tests run on a copy clocked by `CLK` itself.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use drl_core::{ChipDef, Library, Logic, flatten};
use drl_engine_compiled::{Init, Options, Sim};

const FILES: [&str; 5] = ["gates", "wide", "arithmetic", "storage", "b8"];

fn library(same_edge: bool) -> Library {
    let texts: Vec<String> = FILES
        .iter()
        .map(|f| {
            let path = format!("{}/../../examples/dbl/{f}.dbl", env!("CARGO_MANIFEST_DIR"));
            let t = std::fs::read_to_string(path).expect("example file");
            if same_edge && *f == "b8" {
                assert!(t.contains("nclk = NOT(CLK)"));
                t.replace("nclk = NOT(CLK)", "nclk = CLK")
            } else {
                t
            }
        })
        .collect();
    let refs: Vec<&str> = texts.iter().map(String::as_str).collect();
    drl_import::dbl_library(&refs).unwrap_or_else(|e| panic!("{e:?}"))
}

/// The B8 as specified: two-byte instructions, accumulator, Z and C flags.
#[derive(Clone, Debug)]
struct Model {
    mem: Vec<u8>,
    a: u8,
    pc: u8,
    z: bool,
    c: bool,
    out: u8,
    halted: bool,
}

impl Model {
    fn new(mem: &[u8]) -> Model {
        let mut m = vec![0; 256];
        m[..mem.len()].copy_from_slice(mem);
        Model {
            mem: m,
            a: 0,
            pc: 0,
            z: false,
            c: false,
            out: 0,
            halted: false,
        }
    }

    fn step(&mut self, sw: u8) {
        if self.halted {
            return;
        }
        let op = self.mem[self.pc as usize] >> 4;
        let arg = self.mem[self.pc.wrapping_add(1) as usize];
        self.pc = self.pc.wrapping_add(2);
        let m = self.mem[arg as usize];
        let load = |s: &mut Model, v: u8, c: bool| {
            s.a = v;
            s.z = v == 0;
            s.c = c;
        };
        match op {
            0x1 => load(self, m, false),
            0x2 => self.mem[arg as usize] = self.a,
            0x3 => {
                let (v, c) = self.a.overflowing_add(m);
                load(self, v, c)
            }
            0x4 => {
                let (v, c) = self.a.overflowing_sub(m);
                load(self, v, c)
            }
            0x5 => load(self, self.a & m, false),
            0x6 => load(self, self.a | m, false),
            0x7 => load(self, self.a ^ m, false),
            0x8 => load(self, arg, false),
            0x9 => {
                let (v, c) = self.a.overflowing_add(arg);
                load(self, v, c)
            }
            0xA => self.pc = arg,
            0xB if self.z => self.pc = arg,
            0xC if self.c => self.pc = arg,
            0xD => self.out = self.a,
            0xE => load(self, sw, false),
            0xF => self.halted = true,
            _ => {}
        }
    }
}

struct Panel {
    sim: Sim,
    chip: ChipDef,
}

impl Panel {
    fn new(lib: &Library) -> Panel {
        let chip = lib.get("B8_SYS").expect("B8_SYS").clone();
        let nl = flatten(lib, &chip).expect("flatten");
        let sim = Sim::new(
            nl,
            Options {
                init: Init::Zero,
                seed: 1,
            },
        );
        let mut p = Panel { sim, chip };
        p.press("RESET");
        p
    }

    fn set(&mut self, name: &str, v: u64) {
        let i = self.sim.input_index(name).expect("input");
        let w = self.chip.inputs[i].width;
        self.sim.set_input(i, Logic::known(v, w));
    }

    fn cycle(&mut self) {
        for c in [0, 1, 0] {
            self.set("CLK", c);
            assert!(self.sim.settle(), "B8_SYS did not settle");
        }
    }

    fn out(&self, name: &str) -> u64 {
        let i = self.sim.output_index(name).expect("output");
        let w = self.chip.outputs[i].width;
        self.sim
            .output(i)
            .value(w)
            .unwrap_or_else(|| panic!("{name} is not 0/1: {:?}", self.sim.output(i)))
    }

    fn press(&mut self, button: &str) {
        self.set(button, 1);
        self.cycle();
        self.set(button, 0);
        self.cycle();
    }

    fn deposit(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.set("DATA_SW", u64::from(b));
            self.press("DEPOSIT");
        }
    }

    fn examine(&mut self, addr: u8) {
        self.set("ADDR_SW", u64::from(addr));
        self.press("EXAMINE");
    }

    fn load_and_run(&mut self, program: &[u8], sw: u8, max_cycles: usize) -> usize {
        self.examine(0);
        self.deposit(program);
        self.examine(0);
        self.set("DATA_SW", u64::from(sw));
        self.press("RUN");
        for n in 0..max_cycles {
            if self.out("RUNNING") == 0 {
                return n;
            }
            self.cycle();
        }
        max_cycles
    }

    fn state(&self) -> (u64, u64, u64, u64, u64) {
        (
            self.out("A"),
            self.out("PC"),
            self.out("OUT"),
            self.out("Z"),
            self.out("C"),
        )
    }
}

const SUM: [u8; 30] = [
    0x80, 0x00, 0x20, 0x40, 0x80, 0x0A, 0x20, 0x41, 0x10, 0x40, 0x30, 0x41, 0x20, 0x40, 0x10, 0x41, 0x90, 0xFF, 0x20,
    0x41, 0xB0, 0x18, 0xA0, 0x08, 0x10, 0x40, 0xD0, 0x00, 0xF0, 0x00,
];

const HELLO: [u8; 24] = [
    0x80, b'H', 0xD0, 0x00, 0x80, b'E', 0xD0, 0x00, 0x80, b'L', 0xD0, 0x00, 0xD0, 0x00, 0x80, b'O', 0xD0, 0x00, 0x80,
    b'!', 0xD0, 0x00, 0xF0, 0x00,
];

fn sum_program(same_edge: bool) {
    let lib = library(same_edge);
    let mut p = Panel::new(&lib);
    assert!(p.load_and_run(&SUM, 0, 2000) < 2000, "did not halt");
    let mut m = Model::new(&SUM);
    while !m.halted {
        m.step(0);
    }
    assert_eq!(p.out("OUT"), 55);
    assert_eq!(
        p.state(),
        (
            u64::from(m.a),
            u64::from(m.pc),
            u64::from(m.out),
            u64::from(m.z),
            u64::from(m.c)
        )
    );
    assert_eq!(p.sim.conflict_count(), 0);
}

fn hello(same_edge: bool) {
    let lib = library(same_edge);
    let mut p = Panel::new(&lib);
    assert!(p.load_and_run(&HELLO, 0, 500) < 500);
    assert_eq!(p.sim.printed("").expect("terminal"), b"HELLO!");
}

fn random_programs(same_edge: bool) {
    let lib = library(same_edge);
    let mut seed = 0x1234_5678_9abc_def0u64;
    let mut rand = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    for round in 0..4 {
        let mem: Vec<u8> = (0..256).map(|_| rand() as u8).collect();
        let sw = rand() as u8;
        let mut m = Model::new(&mem);
        let mut p = Panel::new(&lib);
        p.examine(0);
        p.deposit(&mem);
        p.examine(0);
        p.set("DATA_SW", u64::from(sw));
        for i in 0..40 {
            m.step(sw);
            p.press("STEP");
            for _ in 0..3 {
                p.cycle();
            }
            let want = (
                u64::from(m.a),
                u64::from(m.pc),
                u64::from(m.out),
                u64::from(m.z),
                u64::from(m.c),
            );
            assert_eq!(p.state(), want, "round {round}, instruction {i}");
            if m.halted {
                break;
            }
        }
    }
}

#[test]
fn sum_program_runs_as_in_dbl() {
    sum_program(false);
}

#[test]
fn sum_program_runs_with_memory_on_the_register_edge() {
    sum_program(true);
}

#[test]
fn hello_on_the_terminal() {
    hello(false);
    hello(true);
}

#[test]
fn random_programs_match_the_model() {
    random_programs(false);
}

#[test]
fn random_programs_match_the_model_without_not_clk() {
    random_programs(true);
}
