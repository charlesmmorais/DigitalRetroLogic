//! Logisim-evolution circuits, written by hand as Logisim saves them,
//! imported and simulated.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use drl_core::{Library, Logic, flatten};
use drl_engine_compiled::{Options, Sim};
use drl_format::{Dialect, compile};
use drl_import::logisim::to_drl;

fn project(circuits: &str) -> String {
    format!(
        r##"<?xml version="1.0" encoding="UTF-8" standalone="no"?>
<project source="3.8.0" version="1.0">
  <lib desc="#Wiring" name="0"/>
  <lib desc="#Gates" name="1"/>
  <lib desc="#Memory" name="4"/>
  <lib desc="#Base" name="8"/>
  <main name="main"/>
{circuits}
</project>"##
    )
}

/// A half adder. Wires meet end to side at (120,80) and (130,120); the
/// wire from A crosses the one from B at (120,120) without meeting it.
const HALF: &str = r##"
  <circuit name="half">
    <a name="appearance" val="logisim_evolution"/>
    <comp lib="0" loc="(100,80)" name="Pin"><a name="label" val="A"/></comp>
    <comp lib="0" loc="(100,120)" name="Pin"><a name="label" val="B"/></comp>
    <comp lib="0" loc="(300,100)" name="Pin">
      <a name="facing" val="west"/><a name="type" val="output"/><a name="label" val="C"/>
    </comp>
    <comp lib="0" loc="(300,200)" name="Pin">
      <a name="facing" val="west"/><a name="type" val="output"/><a name="label" val="S"/>
    </comp>
    <comp lib="1" loc="(200,100)" name="AND Gate"/>
    <comp lib="1" loc="(200,200)" name="XOR Gate"/>
    <comp lib="8" loc="(150,40)" name="Text"><a name="text" val="half adder"/></comp>
    <wire from="(100,80)" to="(150,80)"/>
    <wire from="(120,80)" to="(120,180)"/>
    <wire from="(120,180)" to="(140,180)"/>
    <wire from="(100,120)" to="(150,120)"/>
    <wire from="(130,120)" to="(130,220)"/>
    <wire from="(130,220)" to="(140,220)"/>
    <wire from="(200,100)" to="(300,100)"/>
    <wire from="(200,200)" to="(300,200)"/>
  </circuit>"##;

struct Chip {
    sim: Sim,
}

impl Chip {
    fn new(drl: &str, top: &str) -> Chip {
        let chips = compile(drl, &Library::new(), Dialect::Drl).unwrap_or_else(|e| panic!("{e:?}\n{drl}"));
        let mut lib = Library::new();
        for c in chips {
            lib.insert(c);
        }
        let def = lib.get(top).expect("top chip").clone();
        let nl = flatten(&lib, &def).unwrap_or_else(|e| panic!("{e:?}\n{drl}"));
        Chip {
            sim: Sim::new(nl, Options::default()),
        }
    }

    fn set(&mut self, name: &str, v: u64, w: u32) {
        let i = self.sim.input_index(name).unwrap_or_else(|| panic!("no input {name}"));
        self.sim.set_input(i, Logic::known(v, w));
        assert!(self.sim.settle());
    }

    fn get(&self, name: &str) -> Logic {
        let i = self
            .sim
            .output_index(name)
            .unwrap_or_else(|| panic!("no output {name}"));
        self.sim.output(i)
    }

    fn val(&self, name: &str, w: u32) -> Option<u64> {
        self.get(name).value(w)
    }
}

#[test]
fn half_adder() {
    let r = to_drl(&project(HALF), Some("half")).expect("import");
    assert_eq!(r.top, "HALF");
    assert!(r.warnings.is_empty(), "{:?}", r.warnings);
    let mut c = Chip::new(&r.drl, "HALF");
    for a in 0..2 {
        for b in 0..2 {
            c.set("A", a, 1);
            c.set("B", b, 1);
            assert_eq!(c.val("S", 1), Some(a ^ b), "{}", r.drl);
            assert_eq!(c.val("C", 1), Some(a & b), "{}", r.drl);
        }
    }
}

/// The half adder as a subcircuit (default Logisim-evolution box: A, B on
/// the left at (-70,0), (-70,20); C, S on the right at (0,0), (0,20)); a
/// tunnel; a constant; pins touching ports without wires.
const MAIN_SUB: &str = r##"
  <circuit name="main">
    <a name="appearance" val="logisim_evolution"/>
    <comp loc="(400,300)" name="half"/>
    <comp lib="0" loc="(330,300)" name="Pin"><a name="label" val="P"/></comp>
    <comp lib="0" loc="(300,320)" name="Pin"><a name="label" val="Q"/></comp>
    <wire from="(300,320)" to="(330,320)"/>
    <comp lib="0" loc="(400,300)" name="Tunnel"><a name="facing" val="west"/><a name="label" val="carry"/></comp>
    <comp lib="0" loc="(500,400)" name="Tunnel"><a name="label" val="carry"/></comp>
    <comp lib="0" loc="(500,400)" name="Pin">
      <a name="facing" val="west"/><a name="type" val="output"/><a name="label" val="COUT"/>
    </comp>
    <wire from="(400,320)" to="(450,320)"/>
    <comp lib="0" loc="(450,320)" name="Pin">
      <a name="facing" val="west"/><a name="type" val="output"/><a name="label" val="SUM"/>
    </comp>
    <comp lib="0" loc="(200,500)" name="Constant"><a name="width" val="3"/><a name="value" val="0x5"/></comp>
    <wire from="(200,500)" to="(250,500)"/>
    <comp lib="0" loc="(250,500)" name="Pin">
      <a name="facing" val="west"/><a name="type" val="output"/><a name="width" val="3"/><a name="label" val="FIVE"/>
    </comp>
  </circuit>"##;

#[test]
fn subcircuit_tunnel_and_constant() {
    let r = to_drl(&project(&format!("{MAIN_SUB}{HALF}")), None).expect("import");
    assert_eq!(r.top, "MAIN");
    assert_eq!(r.chips, ["HALF", "MAIN"]);
    let mut c = Chip::new(&r.drl, "MAIN");
    assert_eq!(c.val("FIVE", 3), Some(5));
    for p in 0..2 {
        for q in 0..2 {
            c.set("P", p, 1);
            c.set("Q", q, 1);
            assert_eq!(c.val("SUM", 1), Some(p ^ q), "{}", r.drl);
            assert_eq!(c.val("COUT", 1), Some(p & q), "{}", r.drl);
        }
    }
}

/// A 4-bit input split into bits (ends at (140,60)..(140,90)), bit 0
/// inverted, joined again by a splitter whose bits 0 and 3 are swapped.
const BUS: &str = r##"
  <circuit name="bus">
    <comp lib="0" loc="(100,100)" name="Pin"><a name="width" val="4"/><a name="label" val="X"/></comp>
    <wire from="(100,100)" to="(120,100)"/>
    <comp lib="0" loc="(120,100)" name="Splitter"><a name="fanout" val="4"/><a name="incoming" val="4"/></comp>
    <wire from="(140,60)" to="(170,60)"/>
    <comp lib="1" loc="(200,60)" name="NOT Gate"/>
    <wire from="(200,60)" to="(320,60)"/>
    <wire from="(140,70)" to="(320,70)"/>
    <wire from="(140,80)" to="(320,80)"/>
    <wire from="(140,90)" to="(320,90)"/>
    <comp lib="0" loc="(300,100)" name="Splitter">
      <a name="fanout" val="4"/><a name="incoming" val="4"/>
      <a name="bit0" val="3"/><a name="bit3" val="0"/>
    </comp>
    <wire from="(280,100)" to="(300,100)"/>
    <comp lib="0" loc="(280,100)" name="Pin">
      <a name="facing" val="west"/><a name="type" val="output"/><a name="width" val="4"/><a name="label" val="Y"/>
    </comp>
  </circuit>"##;

#[test]
fn splitters() {
    let r = to_drl(&project(BUS), Some("bus")).expect("import");
    let mut c = Chip::new(&r.drl, "BUS");
    for x in 0..16u64 {
        c.set("X", x, 4);
        let v = x ^ 1;
        let want = (v & 0b0110) | ((v & 1) << 3) | ((v >> 3) & 1);
        assert_eq!(c.val("Y", 4), Some(want), "x={x}\n{}", r.drl);
    }
}

/// Two controlled buffers on one wire, and a D flip-flop with reset
/// (Logisim-evolution look: D (-10,10), CLK (-10,50), Q (50,10), QN
/// (50,50), Reset (20,60), Preset (20,0)).
const SEQ: &str = r##"
  <circuit name="seq">
    <comp lib="1" loc="(200,100)" name="Controlled Buffer"/>
    <comp lib="1" loc="(200,200)" name="Controlled Buffer"/>
    <comp lib="0" loc="(180,100)" name="Pin"><a name="label" val="D1"/></comp>
    <comp lib="0" loc="(190,110)" name="Pin"><a name="facing" val="north"/><a name="label" val="E1"/></comp>
    <comp lib="0" loc="(180,200)" name="Pin"><a name="label" val="D2"/></comp>
    <comp lib="0" loc="(190,210)" name="Pin"><a name="facing" val="north"/><a name="label" val="E2"/></comp>
    <wire from="(200,100)" to="(250,100)"/>
    <wire from="(200,200)" to="(250,200)"/>
    <wire from="(250,100)" to="(250,200)"/>
    <wire from="(250,100)" to="(300,100)"/>
    <comp lib="0" loc="(300,100)" name="Pin">
      <a name="facing" val="west"/><a name="type" val="output"/><a name="label" val="BUS"/>
    </comp>
    <comp lib="4" loc="(400,300)" name="D Flip-Flop"><a name="appearance" val="logisim_evolution"/></comp>
    <comp lib="0" loc="(390,310)" name="Pin"><a name="label" val="D"/></comp>
    <comp lib="0" loc="(390,350)" name="Pin"><a name="label" val="CLK"/></comp>
    <comp lib="0" loc="(420,360)" name="Pin"><a name="facing" val="north"/><a name="label" val="CLR"/></comp>
    <comp lib="0" loc="(450,310)" name="Pin">
      <a name="facing" val="west"/><a name="type" val="output"/><a name="label" val="Q"/>
    </comp>
    <comp lib="0" loc="(450,350)" name="Pin">
      <a name="facing" val="west"/><a name="type" val="output"/><a name="label" val="QN"/>
    </comp>
  </circuit>"##;

#[test]
fn three_state_bus_and_flip_flop() {
    let r = to_drl(&project(SEQ), Some("seq")).expect("import");
    let mut c = Chip::new(&r.drl, "SEQ");
    c.set("E1", 0, 1);
    c.set("E2", 0, 1);
    assert!(c.get("BUS").z_mask() & 1 == 1, "{}", r.drl);
    c.set("D1", 1, 1);
    c.set("E1", 1, 1);
    assert_eq!(c.val("BUS", 1), Some(1));
    c.set("E1", 0, 1);
    c.set("D2", 0, 1);
    c.set("E2", 1, 1);
    assert_eq!(c.val("BUS", 1), Some(0));

    c.set("CLR", 0, 1);
    c.set("CLK", 0, 1);
    c.set("D", 1, 1);
    c.set("CLK", 1, 1);
    assert_eq!(c.val("Q", 1), Some(1), "{}", r.drl);
    assert_eq!(c.val("QN", 1), Some(0));
    c.set("D", 0, 1);
    assert_eq!(c.val("Q", 1), Some(1));
    c.set("CLR", 1, 1);
    assert_eq!(c.val("Q", 1), Some(0));
}

/// A NAND with three inputs, the middle one negated, the last one left
/// unconnected (Logisim ignores it); facing west.
#[test]
fn gate_inputs_negation_and_facing() {
    // Size 50, 3 inputs, facing west: inputs at (+60,-20), (+70,0) negated, (+60,20).
    let circ = r##"
  <circuit name="g">
    <comp lib="1" loc="(200,100)" name="NAND Gate">
      <a name="facing" val="west"/><a name="inputs" val="3"/><a name="negate1" val="true"/>
    </comp>
    <comp lib="0" loc="(260,80)" name="Pin"><a name="facing" val="west"/><a name="label" val="A"/></comp>
    <comp lib="0" loc="(270,100)" name="Pin"><a name="facing" val="west"/><a name="label" val="B"/></comp>
    <comp lib="0" loc="(200,100)" name="Pin"><a name="type" val="output"/><a name="label" val="Y"/></comp>
  </circuit>"##;
    let r = to_drl(&project(circ), Some("g")).expect("import");
    let mut c = Chip::new(&r.drl, "G");
    for a in 0..2 {
        for b in 0..2 {
            c.set("A", a, 1);
            c.set("B", b, 1);
            assert_eq!(c.val("Y", 1), Some(1 ^ (a & (1 ^ b))), "a={a} b={b}\n{}", r.drl);
        }
    }
}

#[test]
fn errors_name_the_problem() {
    let ram = r##"<circuit name="m"><comp lib="4" loc="(100,100)" name="RAM"/></circuit>"##;
    let e = to_drl(&project(ram), Some("m")).expect_err("unsupported");
    assert!(e.contains("RAM"), "{e}");
    let clash = r##"<circuit name="w">
      <comp lib="0" loc="(100,100)" name="Pin"><a name="width" val="8"/></comp>
      <comp lib="0" loc="(150,100)" name="Pin"><a name="type" val="output"/></comp>
      <wire from="(100,100)" to="(150,100)"/></circuit>"##;
    let e = to_drl(&project(clash), Some("w")).expect_err("widths");
    assert!(e.contains("widths"), "{e}");
    let e = to_drl(&project(HALF), Some("nope")).expect_err("no circuit");
    assert!(e.contains("half"), "{e}");
}

/// The half adder placed at (400,300) with the classic box (30 by 30:
/// A, B at (-30,0), (-30,10); C, S at (0,0), (0,10)) and with a custom
/// appearance (A, B at (-40,0), (-40,20); C, S at (0,0), (0,20)).
#[test]
fn classic_and_custom_appearances() {
    let custom = r##"<a name="appearance" val="custom"/>
    <appear>
      <rect height="40" width="40" x="50" y="50" fill="none" stroke="#000000"/>
      <circ-port dir="in" pin="100,80" x="46" y="56" width="8" height="8"/>
      <circ-port dir="in" pin="100,120" x="50" y="80"/>
      <circ-port dir="out" pin="300,100" x="90" y="60"/>
      <circ-port dir="out" pin="300,200" x="90" y="80"/>
      <circ-anchor facing="east" x="90" y="60"/>
    </appear>"##;
    for (look, b_at) in [
        (r#"<a name="appearance" val="classic"/>"#, (370, 310)),
        (custom, (360, 320)),
    ] {
        let half = HALF.replace(r#"<a name="appearance" val="logisim_evolution"/>"#, look);
        let main = format!(
            r##"<circuit name="main">
    <comp loc="(400,300)" name="half"/>
    <comp lib="0" loc="({},300)" name="Pin"><a name="label" val="P"/></comp>
    <comp lib="0" loc="({},{})" name="Pin"><a name="label" val="Q"/></comp>
    <comp lib="0" loc="(400,300)" name="Pin"><a name="type" val="output"/><a name="label" val="CO"/></comp>
    <comp lib="0" loc="(400,{})" name="Pin"><a name="type" val="output"/><a name="label" val="SO"/></comp>
  </circuit>"##,
            b_at.0, b_at.0, b_at.1, b_at.1
        );
        let r = to_drl(&project(&format!("{main}{half}")), None).expect("import");
        assert!(r.warnings.is_empty(), "{:?}\n{}", r.warnings, r.drl);
        let mut c = Chip::new(&r.drl, "MAIN");
        for p in 0..2 {
            for q in 0..2 {
                c.set("P", p, 1);
                c.set("Q", q, 1);
                assert_eq!(c.val("SO", 1), Some(p ^ q), "{}", r.drl);
                assert_eq!(c.val("CO", 1), Some(p & q), "{}", r.drl);
            }
        }
    }
}
