//! Designs built into boards: what is packed into which ICs, the pins the
//! wires reach, the KiCad netlist, the bill of materials and the checks.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use drl_core::Library;
use drl_format::{Dialect, compile};
use drl_hw::erc::Severity;
use drl_hw::pack::{Comp, CompKind};
use drl_hw::{Build, Family, Options, bom, build, kicad, with_ttl};

fn lib(src: &str) -> Library {
    let mut lib = with_ttl(&Library::new()).expect("ttl74");
    for c in compile(src, &lib, Dialect::Drl).unwrap_or_else(|e| panic!("{e:?}")) {
        lib.insert(c);
    }
    lib
}

fn ics(b: &Build) -> Vec<String> {
    let mut v: Vec<String> = b
        .board
        .comps
        .iter()
        .filter(|c| matches!(c.kind, CompKind::Ic { .. }))
        .map(|c| c.value.clone())
        .collect();
    v.sort();
    v
}

fn comp<'a>(b: &'a Build, value: &str) -> &'a Comp {
    b.board.comps.iter().find(|c| c.value == value).expect(value)
}

/// The wire name on pin `n` of `c`.
fn net(b: &Build, c: &Comp, n: u32) -> String {
    let w = c.pins.iter().find(|p| p.0 == n).and_then(|p| p.2).expect("pin");
    b.board.flat.name(w)
}

const GATES: &str = "
chip T
  in A, B, C
  out S, CO, N, X
  S = XOR(A, B)
  CO = AND(A, B)
  N = NAND(A, B, C)
  X = OR(A, B, C)
end
";

#[test]
fn loose_gates_go_into_quad_and_triple_packages() {
    let b = build(&lib(GATES), "T", &Options::default()).expect("build");
    // An OR of three: two OR2 in one 74LS32.
    assert_eq!(ics(&b), ["74LS08", "74LS10", "74LS32", "74LS86"]);
    let caps = b.board.comps.iter().filter(|c| c.value == "100nF").count();
    assert_eq!(caps, 4, "one decoupling capacitor per IC");
    let x = comp(&b, "74LS86");
    assert_eq!(
        (net(&b, x, 1), net(&b, x, 2), net(&b, x, 3)),
        ("A".into(), "B".into(), "S".into())
    );
    assert_eq!(net(&b, x, 7), "GND");
    assert_eq!(net(&b, x, 14), "VCC");
    // The three unused XORs have their inputs grounded and outputs open.
    for p in [4, 5, 9, 10, 12, 13] {
        assert_eq!(net(&b, x, p), "GND", "pin {p}");
    }
    assert!(x.pins.iter().find(|p| p.0 == 6).expect("pin 6").2.is_none());
    let n = comp(&b, "74LS10");
    assert_eq!(net(&b, n, 12), "N", "the first NAND3 is pins 1, 2, 13 -> 12");
    let j = comp(&b, "Conn_01x09");
    assert_eq!(j.pins.len(), 2 + 3 + 4);
    assert!(b.findings.is_empty(), "{:?}", b.findings);
}

#[test]
fn flip_flops_sharing_a_clock_fill_a_273_and_spill_into_a_74() {
    let src = "
chip R9
  in D:9, CLK
  out Q:9
  Q = DFF(D, CLK)
end
";
    let b = build(&lib(src), "R9", &Options::default()).expect("build");
    assert_eq!(ics(&b), ["74LS273", "74LS74"]);
    let r = comp(&b, "74LS273");
    assert_eq!(net(&b, r, 11), "CLK");
    assert_eq!(net(&b, r, 1), "VCC", "CLR_N tied high");
    assert_eq!(net(&b, r, 3), "D[0]");
    assert_eq!(net(&b, r, 2), "Q[0]");
    let f = comp(&b, "74LS74");
    assert_eq!(net(&b, f, 3), "CLK");
    assert_eq!((net(&b, f, 1), net(&b, f, 4)), ("VCC".into(), "VCC".into()));
}

#[test]
fn a_placed_part_keeps_its_pinout_and_takes_its_family() {
    let src = "
chip CNT
  in CLK, CLR_N
  out Q:4, RCO
  c = SN74LS161(0, CLK, CLR_N, 1, 1, 1)
  Q = c.Q
  RCO = c.RCO
end
";
    let opts = Options {
        family: Family::Hct,
        ..Options::default()
    };
    let b = build(&lib(src), "CNT", &opts).expect("build");
    assert_eq!(ics(&b), ["74HCT161"]);
    let u = comp(&b, "74HCT161");
    assert_eq!(u.path.as_deref(), Some("c"));
    let want = [
        (1, "CLR_N"),
        (2, "CLK"),
        (3, "GND"),
        (7, "VCC"),
        (9, "VCC"),
        (14, "Q[0]"),
        (11, "Q[3]"),
        (15, "RCO"),
        (8, "GND"),
        (16, "VCC"),
    ];
    for (p, n) in want {
        assert_eq!(net(&b, u, p), n, "pin {p}");
    }
}

#[test]
fn the_kicad_netlist_lists_parts_and_nets() {
    let b = build(&lib(GATES), "T", &Options::default()).expect("build");
    let s = kicad::netlist(&b.board, "gates.drl");
    assert!(s.starts_with("(export (version \"E\")"));
    assert!(s.contains("(comp (ref \"U1\")"));
    assert!(s.contains("(footprint \"Package_DIP:DIP-14_W7.62mm\")"));
    assert!(s.contains("(name \"VCC\")"));
    assert!(s.contains("(node (ref \"J1\") (pin \"3\") (pinfunction \"A\"))"), "{s}");
    assert_eq!(s.matches('(').count(), s.matches(')').count());
}

#[test]
fn the_bill_of_materials_groups_and_prices() {
    let b = build(&lib(GATES), "T", &Options::default()).expect("build");
    let prices = bom::parse_prices("part,supplier,unit_price_usd,url\n74LS08,Shop,0.50,\n100nF,Shop,$0.05,\n");
    let lines = bom::bom(&b.board, &prices);
    assert_eq!(lines[0].value, "74LS08");
    let caps = lines.iter().find(|l| l.value == "100nF").expect("caps");
    assert_eq!((caps.quantity, caps.references.join(" ")), (4, "C1 C2 C3 C4".into()));
    let (sum, missing) = bom::total(&lines);
    assert!((sum - 0.70).abs() < 1e-9, "{sum}");
    assert_eq!(missing, 4, "74LS10, 74LS32, 74LS86 and the header have no price");
    assert_eq!(bom::to_csv(&lines).lines().count(), lines.len() + 1);
}

#[test]
fn an_ls_output_does_not_reach_an_hc_input() {
    let src = "
chip MIX
  in A, B, C
  out Y
  Y = AND(XOR(A, B), C)
end
";
    let mut opts = Options::default();
    opts.per_part.insert("74xx08".into(), Family::Hc);
    let b = build(&lib(src), "MIX", &opts).expect("build");
    let e: Vec<_> = b.findings.iter().filter(|f| f.severity == Severity::Error).collect();
    assert!(e.iter().any(|f| f.message.contains("2.70 V")), "{:?}", b.findings);
    opts.per_part.insert("74xx08".into(), Family::Hct);
    let b = build(&lib(src), "MIX", &opts).expect("build");
    assert!(b.findings.is_empty(), "HCT reads LS levels: {:?}", b.findings);
}

#[test]
fn cmos_inputs_must_not_float() {
    let src = "
chip OPEN
  in B
  out Z
  u = SN74LS00(_, B, 0, 0, 0, 0, 0, 0)
  Z = u.Y1
end
";
    let opts = Options {
        family: Family::Hc,
        ..Options::default()
    };
    let b = build(&lib(src), "OPEN", &opts).expect("build");
    assert!(
        b.findings
            .iter()
            .any(|f| f.severity == Severity::Error && f.message.contains("must not float")),
        "{:?}",
        b.findings
    );
    let b = build(&lib(src), "OPEN", &Options::default()).expect("build");
    assert!(
        b.findings
            .iter()
            .any(|f| f.severity == Severity::Warning && f.message.contains("float high")),
        "{:?}",
        b.findings
    );
}

#[test]
fn a_part_not_made_in_the_family_is_an_error() {
    let src = "
chip DEC
  in  CK
  out QA, QB, QC, QD
  u = SN74LS90(CK, u.QA, 0, 0, 0, 0)
  QA = u.QA
  QB = u.QB
  QC = u.QC
  QD = u.QD
end
";
    let opts = Options {
        family: Family::Hc,
        ..Options::default()
    };
    let b = build(&lib(src), "DEC", &opts).expect("build");
    assert!(
        b.findings
            .iter()
            .any(|f| f.severity == Severity::Error && f.message.contains("74HC90 is not made")),
        "{:?}",
        b.findings
    );
    let b = build(&lib(src), "DEC", &Options::default()).expect("build");
    assert!(b.findings.iter().all(|f| !f.message.contains("not made")));
}
