//! The second set of 74LS parts in `library/ttl74.drl`: combinational
//! parts against rules over all their inputs, sequential ones driven
//! through their data sheet function tables.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use drl_check::verify;
use drl_core::{Library, Logic};
use drl_engine_compiled::{Options, Sim};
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

/// A part on the compiled engine, driven pin by pin.
struct Part(Sim, Vec<u32>, Vec<u32>);

impl Part {
    fn new(lib: &Library, chip: &str) -> Part {
        let nl = drl_check::build(lib, lib.get(chip).expect("chip")).expect("build");
        let ins = nl.inputs.iter().map(|(p, _)| p.width).collect();
        let outs = nl.outputs.iter().map(|(p, _)| p.width).collect();
        Part(Sim::new(nl, Options::default()), ins, outs)
    }

    fn set(&mut self, pin: &str, v: u64) -> &mut Part {
        let i = self.0.input_index(pin).expect(pin);
        let w = self.1[i];
        self.0.set_input(i, Logic::known(v, w));
        self.0.settle();
        self
    }

    /// A rising then falling edge on `pin` (a pulse from low).
    fn pulse(&mut self, pin: &str) -> &mut Part {
        self.set(pin, 1).set(pin, 0)
    }

    fn get(&self, pin: &str) -> Option<u64> {
        let i = self.0.output_index(pin).expect(pin);
        let w = self.2[i];
        self.0.output(i).value(w)
    }

    fn is_z(&self, pin: &str) -> bool {
        let i = self.0.output_index(pin).expect(pin);
        self.0.output(i).z_mask() != 0
    }
}

#[test]
fn decoders_selectors_and_comparators() {
    let lib = library();
    holds(&lib, "SN74LS14", "Y1 + A1 == 1; Y6 + A6 == 1");
    holds(
        &lib,
        "SN74LS151",
        "Y == select(G_N, 0, bit(D, 4*C + 2*B + A)); W == 1 - Y",
    );
    holds(
        &lib,
        "SN74LS153",
        "Y1 == select(G1_N, 0, bit(C1, 2*B + A)); Y2 == select(G2_N, 0, bit(C2, 2*B + A))",
    );
    holds(
        &lib,
        "SN74LS42",
        "Y_N == 1023 - select((8*D + 4*C + 2*B + A < 10), 1 << (8*D + 4*C + 2*B + A), 0)",
    );
    holds(
        &lib,
        "SN74LS139",
        "Y1_N == 15 - select(G1_N, 0, 1 << (2*B1 + A1)); Y2_N == 15 - select(G2_N, 0, 1 << (2*B2 + A2))",
    );
    let hi = "((255 - I_N >= 2) + (255 - I_N >= 4) + (255 - I_N >= 8) + (255 - I_N >= 16) \
              + (255 - I_N >= 32) + (255 - I_N >= 64) + (255 - I_N >= 128))";
    holds(
        &lib,
        "SN74LS148",
        &format!(
            "A_N == select(EI_N, 7, 7 - {hi}); GS_N == select(EI_N, 1, (I_N == 255)); \
             EO_N == select(EI_N, 1, (I_N != 255))"
        ),
    );
    holds(
        &lib,
        "SN74LS85",
        "AGTB == ((A > B) | ((A == B) & !AEQB_IN & !ALTB_IN)); \
         ALTB == ((A < B) | ((A == B) & !AEQB_IN & !AGTB_IN)); AEQB == ((A == B) & AEQB_IN)",
    );
    holds(&lib, "SN74LS688", "PEQ_N == 1 - ((P == Q) & !G_N)");
    holds(&lib, "SN74LS280", "ODD == ones(D) % 2; EVEN == 1 - ODD");
}

#[test]
fn the_ls181_logic_and_arithmetic() {
    // A pull-up on the open-collector A=B output, as on a board.
    let mut lib = library();
    let board = "
chip ALU
  in  A:4, B:4, S:4, M, CN
  out F:4, CN4, P_N, G_N, AEQB
  u = SN74LS181(A, B, S, M, CN)
  F = u.F
  CN4 = u.CN4
  P_N = u.P_N
  G_N = u.G_N
  AEQB = u.AEQB
  up = PULLUP() with width=1
  wire up -> AEQB
end
";
    for c in compile(board, &lib, Dialect::Drl).unwrap_or_else(|e| panic!("{e:?}")) {
        lib.insert(c);
    }
    // Logic (M high), active-high data, from the data sheet's table 1.
    let f = [
        "~A", "~(A | B)", "~A & B", "0", "~(A & B)", "~B", "A ^ B", "A & ~B", "~A | B", "~(A ^ B)", "B", "A & B", "15",
        "A | ~B", "A | B", "A",
    ];
    let mut logic = String::from("0");
    for (s, e) in f.iter().enumerate().rev() {
        logic = format!("select((S == {s}), wrap({e}, 4), {logic})");
    }
    holds(
        &lib,
        "ALU",
        &format!("((M == 0) | (F == {logic})) == 1; AEQB == (F == 15)"),
    );
    // Arithmetic (M low): carry in and out active low.
    let sum = "F + 16*(1 - CN4)";
    for (s, e) in [(0, "A"), (6, "A + 15 - B"), (9, "A + B"), (12, "A + A"), (15, "A + 15")] {
        holds(
            &lib,
            "ALU",
            &format!("((M == 1) | (S != {s}) | ({sum} == {e} + 1 - CN)) == 1"),
        );
    }
    // Group outputs: P_N low when all bits propagate (A plus B: A | B).
    holds(&lib, "ALU", "((M == 1) | (S != 9) | (P_N == 1 - ((A | B) == 15))) == 1");
}

#[test]
fn open_collector_and_three_state_outputs() {
    let lib = library();
    let mut p = Part::new(&lib, "SN74LS03");
    p.set("A1", 1).set("B1", 1);
    assert_eq!(p.get("Y1"), Some(0));
    p.set("B1", 0);
    assert!(p.is_z("Y1"), "a high output is left open");
    let mut p = Part::new(&lib, "SN74LS257");
    p.set("A", 0b1010).set("B", 0b0101).set("S", 0).set("G_N", 0);
    assert_eq!(p.get("Y"), Some(0b1010));
    p.set("S", 1);
    assert_eq!(p.get("Y"), Some(0b0101));
    p.set("G_N", 1);
    assert!(p.is_z("Y"));
    let mut p = Part::new(&lib, "SN74LS240");
    p.set("A1", 0b0011).set("A2", 0b1000).set("G1_N", 0).set("G2_N", 0);
    assert_eq!((p.get("Y1"), p.get("Y2")), (Some(0b1100), Some(0b0111)));
    p.set("G2_N", 1);
    assert!(p.is_z("Y2"));
    let mut p = Part::new(&lib, "SN74LS541");
    p.set("A", 0x5A).set("G1_N", 0).set("G2_N", 0);
    assert_eq!(p.get("Y"), Some(0x5A));
    p.set("G2_N", 1);
    assert!(p.is_z("Y"));
}

#[test]
fn jk_and_d_flip_flops() {
    let lib = library();
    // 109: J, K-bar; J=1 K_N=0 toggles; J=0 K_N=0 resets; J=1 K_N=1 sets.
    let mut p = Part::new(&lib, "SN74LS109");
    p.set("PRE1_N", 1).set("CLR1_N", 0).set("CLK1", 0);
    assert_eq!(p.get("Q1"), Some(0));
    p.set("CLR1_N", 1).set("J1", 1).set("K1_N", 0);
    for want in [1, 0, 1] {
        p.pulse("CLK1");
        assert_eq!(p.get("Q1"), Some(want), "toggle");
    }
    p.set("J1", 0).pulse("CLK1");
    assert_eq!(p.get("Q1"), Some(0), "reset");
    p.set("J1", 1).set("K1_N", 1).pulse("CLK1");
    assert_eq!(p.get("Q1"), Some(1), "set");
    p.set("J1", 0).pulse("CLK1");
    assert_eq!(p.get("Q1"), Some(1), "hold");
    // 112: falling edge.
    let mut p = Part::new(&lib, "SN74LS112");
    p.set("PRE2_N", 1).set("CLR2_N", 0).set("CLK2", 0).set("CLR2_N", 1);
    p.set("J2", 1).set("K2", 1).set("CLK2", 1);
    assert_eq!(p.get("Q2"), Some(0), "nothing on the rising edge");
    p.set("CLK2", 0);
    assert_eq!(p.get("Q2"), Some(1), "toggles on the falling edge");
    assert_eq!(p.get("Q2_N"), Some(0));
    // 174: six D flip-flops with clear.
    let mut p = Part::new(&lib, "SN74LS174");
    p.set("CLK", 0).set("CLR_N", 1).set("D", 0b101101).pulse("CLK");
    assert_eq!(p.get("Q"), Some(0b101101));
    p.set("CLR_N", 0);
    assert_eq!(p.get("Q"), Some(0));
    // 377: loads only while G_N is low.
    let mut p = Part::new(&lib, "SN74LS377");
    p.set("CLK", 0).set("G_N", 0).set("D", 0x3C).pulse("CLK");
    assert_eq!(p.get("Q"), Some(0x3C));
    p.set("G_N", 1).set("D", 0xFF).pulse("CLK");
    assert_eq!(p.get("Q"), Some(0x3C));
}

#[test]
fn shift_registers() {
    let lib = library();
    // 164: A AND B shifts into QA.
    let mut p = Part::new(&lib, "SN74LS164");
    p.set("CLK", 0).set("CLR_N", 0).set("CLR_N", 1).set("B", 1);
    for bit in [1, 0, 1, 1] {
        p.set("A", bit).pulse("CLK");
    }
    assert_eq!(p.get("Q"), Some(0b1011), "first bit in is now in QD");
    p.set("B", 0).pulse("CLK");
    assert_eq!(p.get("Q"), Some(0b1_0110));
    // 165: parallel load, then shift out QH first.
    let mut p = Part::new(&lib, "SN74LS165");
    p.set("CLK", 0)
        .set("CLK_INH", 0)
        .set("SER", 0)
        .set("D", 0b1011_0010)
        .set("SH_LD_N", 0);
    assert_eq!(p.get("QH"), Some(1), "loads without a clock");
    p.set("SH_LD_N", 1);
    let mut out = 0;
    for _ in 0..8 {
        out = (out << 1) | p.get("QH").expect("QH");
        p.pulse("CLK");
    }
    assert_eq!(out, 0b1011_0010);
    // CLK_INH goes high while CLK is high, as the data sheet asks.
    p.set("CLK", 1).set("CLK_INH", 1).set("SH_LD_N", 0).set("SH_LD_N", 1);
    p.set("CLK", 0).set("CLK", 1);
    assert_eq!((p.get("QH"), p.get("QH_N")), (Some(1), Some(0)), "CLK_INH holds");
    // 194: load, shift right, shift left, hold.
    let mut p = Part::new(&lib, "SN74LS194");
    p.set("CLK", 0).set("CLR_N", 0).set("CLR_N", 1);
    p.set("D", 0b0110).set("S0", 1).set("S1", 1).pulse("CLK");
    assert_eq!(p.get("Q"), Some(0b0110));
    p.set("S1", 0).set("SR", 1).pulse("CLK");
    assert_eq!(p.get("Q"), Some(0b1101), "right: SR into QA, QA to QB");
    p.set("S0", 0).set("S1", 1).set("SL", 0).pulse("CLK");
    assert_eq!(p.get("Q"), Some(0b0110), "left: SL into QD, QB to QA");
    p.set("S1", 0).pulse("CLK");
    assert_eq!(p.get("Q"), Some(0b0110), "hold");
    // 595: shift eight bits in, then latch them to the outputs.
    let mut p = Part::new(&lib, "SN74LS595");
    p.set("SRCK", 0)
        .set("RCK", 0)
        .set("SRCLR_N", 0)
        .set("SRCLR_N", 1)
        .set("G_N", 0);
    for i in 0..8 {
        p.set("SER", (0xA6 >> (7 - i)) & 1).pulse("SRCK");
    }
    assert_eq!(p.get("QH2"), Some(1), "QH' is the last stage");
    p.pulse("RCK");
    assert_eq!(p.get("Q"), Some(0xA6), "first bit in is in QH");
    p.set("G_N", 1);
    assert!(p.is_z("Q"));
}

#[test]
fn ripple_and_synchronous_counters() {
    let lib = library();
    // 90 as a BCD counter: QA into CKB.
    let mut p = Part::new(&lib, "SN74LS90");
    p.set("CKA", 1).set("CKB", 1).set("R9_1", 0).set("R9_2", 0);
    p.set("R0_1", 1).set("R0_2", 1).set("R0_1", 0);
    let bcd = |p: &Part| {
        p.get("QA").unwrap() + 2 * p.get("QB").unwrap() + 4 * p.get("QC").unwrap() + 8 * p.get("QD").unwrap()
    };
    assert_eq!(bcd(&p), 0);
    for n in 1..=12u64 {
        p.set("CKA", 0);
        let qa = p.get("QA").unwrap();
        p.set("CKB", qa).set("CKA", 1);
        assert_eq!(bcd(&p), n % 10, "count {n}");
    }
    p.set("R9_1", 1).set("R9_2", 1);
    assert_eq!(bcd(&p), 9, "set to nine");
    // 93: divide by 8 on CKB.
    let mut p = Part::new(&lib, "SN74LS93");
    p.set("CKB", 1)
        .set("CKA", 1)
        .set("R0_1", 1)
        .set("R0_2", 1)
        .set("R0_2", 0);
    for n in 1..=9u64 {
        p.set("CKB", 0).set("CKB", 1);
        let v = p.get("QB").unwrap() + 2 * p.get("QC").unwrap() + 4 * p.get("QD").unwrap();
        assert_eq!(v, n % 8);
    }
    // 163: clear is synchronous.
    let mut p = Part::new(&lib, "SN74LS163");
    p.set("CLK", 0)
        .set("CLR_N", 0)
        .set("LOAD_N", 1)
        .set("ENP", 1)
        .set("ENT", 1)
        .set("D", 9);
    assert_ne!(p.get("Q"), Some(0), "no clock yet: Q is unknown");
    p.pulse("CLK");
    assert_eq!(p.get("Q"), Some(0));
    p.set("CLR_N", 1);
    for n in 1..=16u64 {
        p.pulse("CLK");
        assert_eq!(p.get("Q"), Some(n % 16));
    }
    p.set("LOAD_N", 0).pulse("CLK");
    assert_eq!(p.get("Q"), Some(9));
    // 191: up and down, asynchronous load, MAX/MIN.
    let mut p = Part::new(&lib, "SN74LS191");
    p.set("CLK", 0)
        .set("CTEN_N", 0)
        .set("DU", 0)
        .set("D", 13)
        .set("LOAD_N", 0)
        .set("LOAD_N", 1);
    assert_eq!(p.get("Q"), Some(13));
    p.pulse("CLK").pulse("CLK");
    assert_eq!(
        (p.get("Q"), p.get("MAXMIN"), p.get("RCO_N")),
        (Some(15), Some(1), Some(0))
    );
    p.pulse("CLK");
    assert_eq!((p.get("Q"), p.get("MAXMIN")), (Some(0), Some(0)));
    p.set("DU", 1);
    assert_eq!(p.get("MAXMIN"), Some(1), "0 counting down");
    p.pulse("CLK");
    assert_eq!(p.get("Q"), Some(15));
    p.set("CTEN_N", 1).pulse("CLK");
    assert_eq!(p.get("Q"), Some(15), "disabled");
    // 193: two clocks.
    let mut p = Part::new(&lib, "SN74LS193");
    p.set("UP", 1)
        .set("DOWN", 1)
        .set("LOAD_N", 1)
        .set("CLR", 1)
        .set("CLR", 0);
    assert_eq!(p.get("Q"), Some(0));
    assert_eq!(p.get("BO_N"), Some(1));
    p.set("DOWN", 0);
    assert_eq!(p.get("BO_N"), Some(0), "borrow while DOWN is low at 0");
    p.set("DOWN", 1);
    assert_eq!(p.get("Q"), Some(15), "counts down on DOWN rising");
    for n in 0..3u64 {
        p.set("UP", 0).set("UP", 1);
        assert_eq!(p.get("Q"), Some(n));
    }
    p.set("D", 6).set("LOAD_N", 0).set("LOAD_N", 1);
    assert_eq!(p.get("Q"), Some(6));
    // 393: falling edge, clear high.
    let mut p = Part::new(&lib, "SN74LS393");
    p.set("A1", 1).set("CLR1", 1).set("CLR1", 0);
    for n in 1..=17u64 {
        p.set("A1", 0).set("A1", 1);
        assert_eq!(p.get("Q1"), Some(n % 16));
    }
}

#[test]
fn the_ls670_register_file() {
    let lib = library();
    let mut p = Part::new(&lib, "SN74LS670");
    p.set("GW_N", 1).set("GR_N", 0);
    for (w, v) in [(0, 3), (1, 10), (2, 5), (3, 12)] {
        p.set("WA", w & 1)
            .set("WB", w >> 1)
            .set("D", v)
            .set("GW_N", 0)
            .set("GW_N", 1);
    }
    p.set("D", 0);
    for (r, v) in [(0, 3), (1, 10), (2, 5), (3, 12)] {
        p.set("RA", r & 1).set("RB", r >> 1);
        assert_eq!(p.get("Q"), Some(v), "word {r}");
    }
    p.set("GR_N", 1);
    assert!(p.is_z("Q"));
}
