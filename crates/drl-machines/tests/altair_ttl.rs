//! The Altair 8800 with its front panel built from 74LS parts
//! (`examples/drl/altair.drl`, `ALTAIR_TTL`), operated through its switches
//! as a person would, with the lamps compared after every operation to the
//! transaction-level Altair doing the same. On the event-driven engine
//! (datasheet delays) the run must also be free of setup/hold violations
//! and bus conflicts.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use std::path::PathBuf;

use drl_core::{Library, Logic, Netlist, flatten};
use drl_engine_compiled::{Options, Sim};
use drl_engine_event::EventSim;
use drl_format::{Dialect, Unit, compile_units};
use drl_machines::altair::{Altair, Switch, hex_image};
use drl_parts::mc6850::Mc6850;

/// One 8224 clock period (9 x 55 555 ps).
const T: u64 = 499_995;

trait Engine {
    fn make(nl: Netlist) -> Self;
    fn input_index(&self, name: &str) -> Option<usize>;
    fn output_index(&self, name: &str) -> Option<usize>;
    fn set_input(&mut self, i: usize, v: Logic);
    fn output(&self, i: usize) -> Logic;
    fn run_for(&mut self, ps: u64) -> bool;
    fn time_ps(&self) -> u64;
    fn conflicts(&self) -> u64;
    fn violations(&self) -> String;
    fn console(&mut self) -> &mut Mc6850;
    fn load(&mut self, offset: usize, words: &[u64]) -> bool;
}

macro_rules! engine {
    ($t:ty, $v:expr) => {
        impl Engine for $t {
            fn make(nl: Netlist) -> Self {
                <$t>::new(nl, Options::default())
            }
            fn input_index(&self, name: &str) -> Option<usize> {
                <$t>::input_index(self, name)
            }
            fn output_index(&self, name: &str) -> Option<usize> {
                <$t>::output_index(self, name)
            }
            fn set_input(&mut self, i: usize, v: Logic) {
                <$t>::set_input(self, i, v)
            }
            fn output(&self, i: usize) -> Logic {
                <$t>::output(self, i)
            }
            fn run_for(&mut self, ps: u64) -> bool {
                <$t>::run_for(self, ps)
            }
            fn time_ps(&self) -> u64 {
                <$t>::time_ps(self)
            }
            fn conflicts(&self) -> u64 {
                <$t>::conflict_count(self)
            }
            fn violations(&self) -> String {
                $v(self)
            }
            fn console(&mut self) -> &mut Mc6850 {
                self.model_mut::<Mc6850>("sio.a").expect("console")
            }
            fn load(&mut self, offset: usize, words: &[u64]) -> bool {
                self.load_memory("mem.m", offset, words)
            }
        }
    };
}

engine!(Sim, |_: &Sim| String::new());
engine!(EventSim, |s: &EventSim| if s.violation_count() == 0 {
    String::new()
} else {
    format!("{} violations: {:?}", s.violation_count(), s.violations())
});

fn netlist() -> Netlist {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let lib_src = std::fs::read_to_string(root.join("library/ttl74.drl")).expect("library");
    let src = std::fs::read_to_string(root.join("examples/drl/altair.drl")).expect("altair");
    let units = [
        Unit {
            dialect: Dialect::Drl,
            text: &lib_src,
        },
        Unit {
            dialect: Dialect::Drl,
            text: &src,
        },
    ];
    let mut lib = Library::new();
    for r in compile_units(&units, &Library::new()) {
        assert!(r.errors.is_empty(), "{:?}", r.errors);
        for c in r.chips {
            lib.insert(c);
        }
    }
    let top = lib.get("ALTAIR_TTL").expect("ALTAIR_TTL").clone();
    flatten(&lib, &top).expect("flatten")
}

struct Panel<E: Engine> {
    sim: E,
}

impl<E: Engine> Panel<E> {
    fn power_up() -> Panel<E> {
        let mut sim = E::make(netlist());
        // Power-on clear from the start.
        let poc = sim.input_index("POC_N").expect("POC_N");
        sim.set_input(poc, Logic::bit(false));
        // RAM powers up unknown; clear it, as the transaction-level Altair's is.
        assert!(sim.load(0, &vec![0; 56 * 1024]));
        // Switches change at the start of a clock period (phi1 rising), well
        // before the phi2 edge that samples them.
        let skew = sim.time_ps() % T;
        if skew != 0 {
            assert!(sim.run_for(T - skew));
        }
        let mut p = Panel { sim };
        for n in [
            "RUN_SW", "STOP_SW", "STEP_SW", "EXAM_SW", "EXNX_SW", "DEP_SW", "DPNX_SW", "RESET_SW",
        ] {
            p.set(n, 0);
        }
        p.set("SW", 0);
        p.set("POC_N", 0);
        p.cycles(4);
        p.set("POC_N", 1);
        p.cycles(40);
        p
    }

    fn set(&mut self, name: &str, v: u64) {
        let i = self.sim.input_index(name).unwrap_or_else(|| panic!("no input {name}"));
        let w = if name == "SW" { 16 } else { 1 };
        self.sim.set_input(i, Logic::known(v, w));
    }

    fn out(&self, name: &str) -> Option<u64> {
        let i = self
            .sim
            .output_index(name)
            .unwrap_or_else(|| panic!("no output {name}"));
        let w = match name {
            "A" => 16,
            "DI" | "DO" => 8,
            _ => 1,
        };
        self.sim.output(i).value(w)
    }

    fn cycles(&mut self, n: u64) {
        assert!(self.sim.run_for(n * T), "did not settle");
    }

    /// Presses a switch for four clock periods, then waits for the panel
    /// and the CPU to finish.
    fn press(&mut self, name: &str) {
        self.set(name, 1);
        self.cycles(4);
        self.set(name, 0);
        self.cycles(40);
    }

    /// Address and data lamps.
    fn lamps(&self) -> (Option<u64>, Option<u64>) {
        (self.out("A"), self.out("DI"))
    }
}

/// Does the same thing on both machines and compares the lamps.
fn both<E: Engine>(p: &mut Panel<E>, m: &mut Altair, switches: Option<u16>, name: &str, sw: Switch, what: &str) {
    if let Some(s) = switches {
        p.set("SW", u64::from(s));
        m.switches = s;
    }
    p.press(name);
    m.press(sw);
    let l = m.lamps();
    assert_eq!(
        p.lamps(),
        (Some(u64::from(l.address)), Some(u64::from(l.data))),
        "lamps after {what}"
    );
}

fn key_in_and_run<E: Engine>() {
    let mut p = Panel::<E>::power_up();
    let mut m = Altair::default();
    assert_eq!(p.out("PWAIT"), Some(1), "stopped at power-up");
    assert_eq!(p.out("RUNNING"), Some(0));
    assert_eq!(p.out("A"), Some(0), "waiting at the first fetch");

    // MVI A,'A'; OUT 11h; MVI A,'B'; OUT 11h; HLT keyed in at 0100h.
    let program = [0x3E, b'A', 0xD3, 0x11, 0x3E, b'B', 0xD3, 0x11, 0x76];
    both(&mut p, &mut m, Some(0x0100), "EXAM_SW", Switch::Examine, "EXAMINE 0100");
    for (i, &b) in program.iter().enumerate() {
        let (name, sw) = if i == 0 {
            ("DEP_SW", Switch::Deposit)
        } else {
            ("DPNX_SW", Switch::DepositNext)
        };
        both(
            &mut p,
            &mut m,
            Some(u16::from(b)),
            name,
            sw,
            &format!("depositing byte {i}"),
        );
    }
    // Look at it again.
    both(
        &mut p,
        &mut m,
        Some(0x0100),
        "EXAM_SW",
        Switch::Examine,
        "EXAMINE 0100 again",
    );
    both(&mut p, &mut m, None, "EXNX_SW", Switch::ExamineNext, "EXAMINE NEXT");
    // Single step through the first two instructions.
    both(
        &mut p,
        &mut m,
        Some(0x0100),
        "EXAM_SW",
        Switch::Examine,
        "EXAMINE before stepping",
    );
    both(&mut p, &mut m, None, "STEP_SW", Switch::SingleStep, "SINGLE STEP (MVI)");
    both(&mut p, &mut m, None, "STEP_SW", Switch::SingleStep, "SINGLE STEP (OUT)");
    assert_eq!(p.sim.console().acia.take_output(), b"A");
    // RUN to the end.
    p.press("RUN_SW");
    assert_eq!(p.out("RUNNING"), Some(1));
    p.cycles(100);
    assert_eq!(p.sim.console().acia.take_output(), b"B");
    assert_eq!(p.out("SHLTA"), Some(1), "halted");
    p.press("STOP_SW");
    assert_eq!(p.out("RUNNING"), Some(0));
    assert_eq!(p.sim.conflicts(), 0, "bus conflicts");
    assert_eq!(p.sim.violations(), "", "timing");
}

#[test]
fn ttl_panel_keys_in_and_runs_a_program_compiled_engine() {
    key_in_and_run::<Sim>();
}

#[test]
fn ttl_panel_keys_in_and_runs_a_program_event_engine_with_delays() {
    key_in_and_run::<EventSim>();
}

fn media(name: &str) -> Option<Vec<u8>> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../media/altair");
    std::fs::read(dir.join(name)).ok().or_else(|| {
        eprintln!("note: {name} not found; test skipped");
        None
    })
}

/// 8K BASIC through the TTL panel: the loader keyed in with DEPOSIT NEXT,
/// sense switches, RUN, the tape.
fn basic<E: Engine>() {
    let (Some(tape), Some(hex)) = (media("8K BASIC Ver 3-2.tap"), media("LDR8K32.HEX")) else {
        return;
    };
    let (start, boot) = hex_image(std::str::from_utf8(&hex).expect("text")).expect("hex");
    let mut p = Panel::<E>::power_up();
    p.set("SW", u64::from(start));
    p.press("EXAM_SW");
    for (i, &b) in boot.iter().enumerate() {
        p.set("SW", u64::from(b));
        p.press(if i == 0 { "DEP_SW" } else { "DPNX_SW" });
        assert_eq!(
            p.lamps(),
            (Some(u64::from(start) + i as u64), Some(u64::from(b))),
            "byte {i}"
        );
    }
    p.set("SW", u64::from(start));
    p.press("EXAM_SW");
    p.set("SW", 0x0C00);
    p.press("RUN_SW");
    assert!(p.sim.console().acia.receive(&tape));
    let mut screen = String::new();
    for _ in 0..2000 {
        p.cycles(2000); // 1 ms
        // BASIC marks the last letter of its messages with bit 7.
        let out: Vec<u8> = p
            .sim
            .console()
            .acia
            .take_output()
            .into_iter()
            .map(|b| b & 0x7F)
            .collect();
        screen.push_str(&String::from_utf8_lossy(&out));
        if screen.contains("MEMORY SIZE?") {
            break;
        }
    }
    assert!(screen.contains("MEMORY SIZE?"), "{screen}");
    assert_eq!(p.sim.conflicts(), 0);
    assert_eq!(p.sim.violations(), "");
}

#[test]
#[ignore = "long: cargo test --release -p drl-machines --test altair_ttl -- --include-ignored"]
fn basic_from_the_ttl_panel_compiled_engine() {
    basic::<Sim>();
}

#[test]
#[ignore = "very long: BASIC through the TTL panel with every gate delay"]
fn basic_from_the_ttl_panel_event_engine() {
    basic::<EventSim>();
}

#[test]
#[ignore = "debugging aid"]
fn debug_examine_on_the_event_engine() {
    use drl_core::trace::Recorder;
    let mut p = Panel::<EventSim>::power_up();
    let names = [
        "A",
        "DI",
        "cpu.PSYNC",
        "cpu.PDBIN",
        "cpu.PWAIT",
        "cpu.SM1",
        "panel.PRDY",
        "panel.PHANTOM_N",
        "panel.ff_st.Q1",
        "panel.ff_st.Q2",
        "panel.ff_go.Q1",
        "panel.ff_go.Q2",
        "panel.and_a.Y4",
        "panel.and_d.Y1",
        "panel.n3.Y2",
        "cpu.PHI2",
    ];
    let rec = Recorder::new(p.sim.netlist(), &names, 100_000).expect("probes");
    p.sim.attach_trace(rec);
    p.set("SW", 0x0100);
    p.press("EXAM_SW");
    let rec = p.sim.take_trace().expect("trace");
    std::fs::write(std::env::temp_dir().join("examine.vcd"), rec.to_vcd()).expect("write");
    for c in rec.changes().filter(|c| c.probe != 15) {
        println!(
            "{:>10.1} ns  {:<16} {}",
            c.time_ps as f64 / 1e3,
            names[c.probe],
            c.value.to_bits(rec.probes()[c.probe].width)
        );
    }
}
