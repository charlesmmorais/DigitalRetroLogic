//! `library/ttl74.drl`: every part's logic over all its inputs, the
//! flip-flops' preset and clear, and the datasheet delays and setup times
//! on the event engine.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use std::collections::BTreeMap;

use drl_check::{Case, run_cases, verify};
use drl_core::{Library, Logic, flatten};
use drl_engine_compiled::Options;
use drl_engine_event::EventSim;
use drl_format::{Dialect, compile};

fn library() -> Library {
    let path = format!("{}/../../library/ttl74.drl", env!("CARGO_MANIFEST_DIR"));
    let src = std::fs::read_to_string(path).expect("library");
    let mut lib = Library::new();
    for c in compile(&src, &lib, Dialect::Drl).unwrap_or_else(|e| panic!("{e:?}")) {
        lib.insert(c);
    }
    lib
}

fn holds(lib: &Library, chip: &str, rule: &str) {
    let r = verify(lib, lib.get(chip).expect("chip"), rule, 3, Options::default()).expect("verify");
    assert_eq!((r.failed, r.passed), (0, r.combinations), "{chip}: {:?}", r.failures);
}

#[test]
fn gates_decoders_and_multiplexers() {
    let lib = library();
    holds(&lib, "SN74LS00", "Y1 == 1 - (A1 & B1); Y4 == 1 - (A4 & B4)");
    holds(&lib, "SN74LS02", "Y2 == 1 - (A2 | B2)");
    holds(&lib, "SN74LS04", "Y1 + A1 == 1; Y6 + A6 == 1");
    holds(&lib, "SN74LS08", "Y3 == A3 & B3");
    holds(&lib, "SN74LS10", "Y1 == 1 - (A1 & B1 & C1)");
    holds(&lib, "SN74LS20", "Y2 == 1 - (A2 & B2 & C2 & D2)");
    holds(&lib, "SN74LS30", "Y == 1 - (A & B & C & D & E & F & G & H)");
    holds(&lib, "SN74LS32", "Y1 == A1 | B1");
    holds(&lib, "SN74LS86", "Y4 == A4 ^ B4");
    let en = "(G1 & (1 - G2A_N) & (1 - G2B_N))";
    let n = "(4*C + 2*B + A)";
    holds(
        &lib,
        "SN74LS138",
        &format!("Y0_N == 1 - ({en} & ({n} == 0)); Y5_N == 1 - ({en} & ({n} == 5)); Y7_N == 1 - ({en} & ({n} == 7))"),
    );
    holds(&lib, "SN74LS157", "Y == select(G_N, 0, select(S, B, A))");
    // The LS244 passes its inputs when enabled and floats (z) when not.
    let cases = vec![
        case(
            &[("A1", 0b1010), ("G1_N", 0), ("A2", 0b0110), ("G2_N", 0)],
            &[("Y1", 0b1010), ("Y2", 0b0110)],
        ),
        case(&[("G2_N", 1)], &[("Y1", 0b1010)]),
    ];
    let r = run_cases(
        &lib,
        lib.get("SN74LS244").expect("chip"),
        &cases,
        None,
        Options::default(),
    )
    .expect("run");
    assert_eq!(r.failed, 0, "{:?}", r.results);
    let last = r.results.iter().find(|c| c.index == 1).expect("case 1");
    assert_eq!(last.outputs["Y2"], None, "disabled outputs float");
}

fn case(ins: &[(&str, u64)], exp: &[(&str, u64)]) -> Case {
    Case {
        inputs: ins
            .iter()
            .map(|(k, v)| ((*k).to_string(), *v))
            .collect::<BTreeMap<_, _>>(),
        expect: exp.iter().map(|(k, v)| ((*k).to_string(), *v)).collect(),
        repeat: None,
    }
}

#[test]
fn flip_flops_preset_clear_and_clock() {
    let lib = library();
    let cases = vec![
        case(&[("PRE1_N", 1), ("CLR1_N", 0)], &[("Q1", 0), ("Q1_N", 1)]),
        case(&[("CLR1_N", 1), ("D1", 1)], &[("Q1", 1), ("Q1_N", 0)]),
        case(&[("D1", 0), ("PRE1_N", 0)], &[("Q1", 1)]),
        case(&[("PRE1_N", 0), ("CLR1_N", 0)], &[("Q1", 1), ("Q1_N", 1)]),
        case(&[("PRE1_N", 1), ("CLR1_N", 1), ("D1", 0)], &[("Q1", 0)]),
    ];
    let r = run_cases(
        &lib,
        lib.get("SN74LS74").expect("chip"),
        &cases,
        Some("CLK1"),
        Options::default(),
    )
    .expect("run");
    assert_eq!(r.failed, 0, "{:?}", r.results);
    let cases = vec![
        case(&[("CLR_N", 0)], &[("Q", 0), ("Q_N", 15)]),
        case(&[("CLR_N", 1), ("D", 0b1010)], &[("Q", 0b1010), ("Q_N", 0b0101)]),
    ];
    let r = run_cases(
        &lib,
        lib.get("SN74LS175").expect("chip"),
        &cases,
        Some("CLK"),
        Options::default(),
    )
    .expect("run");
    assert_eq!(r.failed, 0, "{:?}", r.results);
}

fn event_sim(lib: &Library, chip: &str) -> EventSim {
    let nl = flatten(lib, lib.get(chip).expect("chip")).expect("flatten");
    EventSim::new(nl, Options::default())
}

/// Time from setting `input` to `value` until output `out` settles.
fn delay(s: &mut EventSim, input: &str, value: bool, out: &str) -> u64 {
    let i = s.input_index(input).expect("input");
    let o = s.output_index(out).expect("output");
    let before = s.output(o);
    let t0 = s.time_ps();
    s.set_input(i, Logic::bit(value));
    let mut t = t0;
    for _ in 0..1000 {
        s.run_for(1_000);
        if s.output(o) != before {
            t = s.time_ps() - t0;
            break;
        }
    }
    s.settle();
    t
}

#[test]
fn datasheet_delays_on_the_event_engine() {
    let lib = library();
    let mut s = event_sim(&lib, "SN74LS00");
    for p in ["A1", "B1"] {
        let i = s.input_index(p).expect("pin");
        s.set_input(i, Logic::bit(true));
    }
    s.settle();
    // B1 falls: Y1 rises after tPLH (9 ns); rises: Y1 falls after tPHL (10 ns).
    assert_eq!(delay(&mut s, "B1", false, "Y1"), 9_000);
    assert_eq!(delay(&mut s, "B1", true, "Y1"), 10_000);

    let mut d = event_sim(&lib, "SN74LS138");
    for (p, v) in [
        ("G1", true),
        ("G2A_N", false),
        ("G2B_N", false),
        ("A", false),
        ("B", false),
        ("C", false),
    ] {
        let i = d.input_index(p).expect("pin");
        d.set_input(i, Logic::bit(v));
    }
    d.settle();
    // A rises: Y1_N falls (27 ns), Y0_N rises (13 ns).
    assert_eq!(delay(&mut d, "A", true, "Y0_N"), 13_000);
    assert_eq!(d.output(d.output_index("Y1_N").expect("Y1_N")), Logic::bit(false));
}

#[test]
fn ls74_clock_to_output_and_setup() {
    let lib = library();
    let mut s = event_sim(&lib, "SN74LS74");
    for (p, v) in [("PRE1_N", true), ("CLR1_N", true), ("D1", true), ("CLK1", false)] {
        let i = s.input_index(p).expect("pin");
        s.set_input(i, Logic::bit(v));
    }
    s.run_for(100_000);
    // Clock rises with D held for 100 ns: Q1 rises after 13 ns, no violation.
    assert_eq!(delay(&mut s, "CLK1", true, "Q1"), 13_000);
    assert_eq!(s.violation_count(), 0);
    let clk = s.input_index("CLK1").expect("CLK1");
    s.set_input(clk, Logic::bit(false));
    s.run_for(100_000);
    // D falls 10 ns before the edge: the 20 ns setup time is violated.
    let d = s.input_index("D1").expect("D1");
    s.set_input(d, Logic::bit(false));
    s.run_for(10_000);
    assert_eq!(delay(&mut s, "CLK1", true, "Q1"), 25_000, "tPHL");
    assert_eq!(s.violation_count(), 1, "{:?}", s.violations());
    assert_eq!(s.violations()[0].kind, "setup");
}

#[test]
fn wider_gates_and_the_adder() {
    let lib = library();
    holds(&lib, "SN74LS11", "Y1 == A1 & B1 & C1; Y3 == A3 & B3 & C3");
    holds(&lib, "SN74LS21", "Y1 == A1 & B1 & C1 & D1");
    holds(&lib, "SN74LS27", "Y2 == 1 - (A2 | B2 | C2)");
    holds(&lib, "SN74LS283", "S + 16*C4 == A + B + C0");
}

#[test]
fn the_ls161_counts_loads_and_clears() {
    use drl_engine_compiled::Sim;
    let lib = library();
    let nl = drl_check::build(&lib, lib.get("SN74LS161").expect("chip")).expect("build");
    let mut s = Sim::new(nl, Options::default());
    let pin = |s: &Sim, n: &str| s.input_index(n).expect(n);
    let (d, clk, clr, load, enp, ent) = (
        pin(&s, "D"),
        pin(&s, "CLK"),
        pin(&s, "CLR_N"),
        pin(&s, "LOAD_N"),
        pin(&s, "ENP"),
        pin(&s, "ENT"),
    );
    let tick = |s: &mut Sim| {
        s.set_input(clk, Logic::bit(false));
        s.settle();
        s.set_input(clk, Logic::bit(true));
        s.settle();
    };
    let q = |s: &Sim| s.output(s.output_index("Q").expect("Q")).value(4);
    let rco = |s: &Sim| s.output(s.output_index("RCO").expect("RCO")).value(1);
    s.set_input(d, Logic::known(13, 4));
    s.set_input(clr, Logic::bit(false));
    s.set_input(load, Logic::bit(true));
    s.set_input(enp, Logic::bit(true));
    s.set_input(ent, Logic::bit(true));
    s.set_input(clk, Logic::bit(false));
    s.settle();
    assert_eq!(q(&s), Some(0), "clear is asynchronous");
    s.set_input(clr, Logic::bit(true));
    for n in 1..=17u64 {
        tick(&mut s);
        assert_eq!(q(&s), Some(n % 16));
        assert_eq!(rco(&s), Some(u64::from(n % 16 == 15)));
    }
    s.set_input(load, Logic::bit(false));
    tick(&mut s);
    assert_eq!(q(&s), Some(13), "synchronous load");
    s.set_input(load, Logic::bit(true));
    s.set_input(enp, Logic::bit(false));
    tick(&mut s);
    assert_eq!(q(&s), Some(13), "ENP low holds");
}
