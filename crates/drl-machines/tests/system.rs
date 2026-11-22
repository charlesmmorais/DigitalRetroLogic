//! `examples/drl/i8080_system.drl`: 8224 + 8080 + 8228 + RAM + terminal,
//! compiled from `.drl` and run on the compiled engine, with the CPU
//! checked instruction by instruction against the simulator.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use std::path::PathBuf;

use drl_core::{Library, flatten};
use drl_engine_compiled::{Options, Sim};
use drl_engine_event::EventSim;
use drl_format::{Dialect, compile};
use drl_machines::cpm::Ram;
use drl_parts::i8080::{Bus, Cpu};
use drl_parts::i8080_pins::{I8080, Recorder};

/// A boot loader at F040h (run once from RESET, then halt on warm boot), a
/// BDOS at F000h printing on port 1 (functions 2 and 9), and `program` at
/// 0100h.
fn image(program: &[u8]) -> Vec<u8> {
    let mut m = vec![0u8; 65536];
    m[0x100..0x100 + program.len()].copy_from_slice(program);
    m[0..3].copy_from_slice(&[0xC3, 0x40, 0xF0]); // JMP F040
    m[5..8].copy_from_slice(&[0xC3, 0x00, 0xF0]); // JMP F000 (CALL 5)
    #[rustfmt::skip]
    let bdos = [
        0x79,             // F000 MOV A,C
        0xFE, 0x02,       // F001 CPI 2
        0xCA, 0x14, 0xF0, // F003 JZ F014
        0xFE, 0x09,       // F006 CPI 9
        0xC0,             // F008 RNZ
        0x1A,             // F009 LDAX D
        0xFE, b'$',       // F00A CPI '$'
        0xC8,             // F00C RZ
        0xD3, 0x01,       // F00D OUT 1
        0x13,             // F00F INX D
        0xC3, 0x09, 0xF0, // F010 JMP F009
        0x00,             // F013
        0x7B,             // F014 MOV A,E
        0xD3, 0x01,       // F015 OUT 1
        0xC9,             // F017 RET
    ];
    m[0xF000..0xF000 + bdos.len()].copy_from_slice(&bdos);
    #[rustfmt::skip]
    let boot = [
        0x3A, 0x80, 0xF0, // F040 LDA F080 (booted already?)
        0xB7,             // F043 ORA A
        0xC2, 0x51, 0xF0, // F044 JNZ F051
        0x3C,             // F047 INR A
        0x32, 0x80, 0xF0, // F048 STA F080
        0x31, 0x00, 0xF0, // F04B LXI SP,F000
        0xC3, 0x00, 0x01, // F04E JMP 0100
        0x76,             // F051 HLT
    ];
    m[0xF040..0xF040 + boot.len()].copy_from_slice(&boot);
    m
}

/// What the test needs of an engine.
trait Engine {
    fn new(nl: drl_core::Netlist) -> Self;
    fn input_index(&self, name: &str) -> Option<usize>;
    fn set_input(&mut self, i: usize, v: drl_core::Logic);
    fn load_memory(&mut self, path: &str, offset: usize, words: &[u64]) -> bool;
    fn cpu(&mut self) -> &mut I8080;
    fn run_for(&mut self, ps: u64) -> bool;
    fn conflict_count(&self) -> u64;
    fn printed(&self) -> String;
    fn ram(&self, a: usize) -> Option<u64>;
}

macro_rules! engine {
    ($t:ty) => {
        impl Engine for $t {
            fn new(nl: drl_core::Netlist) -> Self {
                <$t>::new(nl, Options::default())
            }
            fn input_index(&self, name: &str) -> Option<usize> {
                <$t>::input_index(self, name)
            }
            fn set_input(&mut self, i: usize, v: drl_core::Logic) {
                <$t>::set_input(self, i, v)
            }
            fn load_memory(&mut self, path: &str, offset: usize, words: &[u64]) -> bool {
                <$t>::load_memory(self, path, offset, words)
            }
            fn cpu(&mut self) -> &mut I8080 {
                self.model_mut::<I8080>("cpu").expect("cpu")
            }
            fn run_for(&mut self, ps: u64) -> bool {
                <$t>::run_for(self, ps)
            }
            fn conflict_count(&self) -> u64 {
                <$t>::conflict_count(self)
            }
            fn printed(&self) -> String {
                String::from_utf8_lossy(<$t>::printed(self, "tty").expect("terminal")).into_owned()
            }
            fn ram(&self, a: usize) -> Option<u64> {
                self.memory("mem").and_then(|m| m.get(a)).and_then(|v| v.value(8))
            }
        }
    };
}

engine!(Sim);
engine!(EventSim);

fn system<E: Engine>() -> E {
    let path = format!("{}/../../examples/drl/i8080_system.drl", env!("CARGO_MANIFEST_DIR"));
    let src = std::fs::read_to_string(path).expect("example");
    let chips = compile(&src, &Library::new(), Dialect::Drl).unwrap_or_else(|e| panic!("{e:?}"));
    let lib = Library::new();
    let nl = flatten(&lib, &chips[0]).expect("flatten");
    let mut sim = E::new(nl);
    let i = sim.input_index("RESIN_N").expect("RESIN_N");
    sim.set_input(i, drl_core::Logic::bit(true));
    sim
}

/// Runs `program` on the `.drl` system for up to `max_ms` simulated
/// milliseconds, checking every instruction against the simulator; returns
/// the terminal's text.
fn run(program: &[u8], max_ms: u64) -> String {
    let compiled = run_on::<Sim>(program, max_ms);
    let event = run_on::<EventSim>(program, max_ms);
    assert_eq!(compiled, event, "both engines print the same");
    compiled
}

fn run_on<E: Engine>(program: &[u8], max_ms: u64) -> String {
    let mem = image(program);
    let mut sim = system::<E>();
    let words: Vec<u64> = mem.iter().map(|&b| u64::from(b)).collect();
    assert!(sim.load_memory("mem", 0, &words));
    sim.cpu().record = true;
    let mut reference = Ram(mem);
    let mut ref_cpu = Cpu::new();
    let mut checked = 0u64;
    for _ in 0..max_ms * 10 {
        assert!(sim.run_for(100_000_000), "the system did not settle"); // 0.1 ms
        let done = sim.cpu().take_executed();
        for e in done {
            let pc = ref_cpu.pc;
            let mut rec = Recorder {
                bus: &mut reference,
                log: Vec::new(),
            };
            let states = ref_cpu.step(&mut rec);
            assert_eq!(e.accesses, rec.log, "instruction {checked} at {pc:04X}");
            assert_eq!(e.states, states, "T-states of instruction {checked} at {pc:04X}");
            assert_eq!((e.cpu.pc, e.cpu.sp, e.cpu.a), (ref_cpu.pc, ref_cpu.sp, ref_cpu.a));
            checked += 1;
        }
        if sim.cpu().cpu().halted {
            break;
        }
    }
    assert!(checked > 0, "the CPU ran no instructions");
    assert_eq!(sim.conflict_count(), 0, "bus conflicts");
    let text = sim.printed();
    // The RAM saw every write the simulator made.
    for a in [0x0100usize, 0xF080] {
        assert_eq!(
            sim.ram(a),
            Some(u64::from(reference.read(a as u16))),
            "memory at {a:04X}"
        );
    }
    text
}

#[test]
fn hello_from_the_pins() {
    // MVI C,9; LXI D,msg; CALL 5; JMP 0; msg: "HELLO, 8080$"
    let mut p = vec![0x0E, 0x09, 0x11, 0x0B, 0x01, 0xCD, 0x05, 0x00, 0xC3, 0x00, 0x00];
    p.extend(b"HELLO, 8080$");
    assert_eq!(run(&p, 5), "HELLO, 8080");
}

fn test_program(name: &str) -> Option<Vec<u8>> {
    let dir = std::env::var_os("DRL_CPU_TESTS")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../media/cpu_tests"));
    std::fs::read(dir.join(name)).ok().or_else(|| {
        eprintln!("note: {name} not found; test skipped");
        None
    })
}

#[test]
fn cpudiag_on_the_drl_system() {
    if let Some(p) = test_program("TST8080.COM") {
        let out = run(&p, 20);
        assert!(out.contains("CPU IS OPERATIONAL"), "{out}");
    }
}

#[test]
fn preliminary_on_the_drl_system() {
    if let Some(p) = test_program("8080PRE.COM") {
        let out = run(&p, 20);
        assert!(out.contains("8080 Preliminary tests complete"), "{out}");
    }
}
