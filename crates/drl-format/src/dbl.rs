//! The built-in chips of DigitalBinaryLogic (`.dbl` files), mapped onto DRL
//! primitives, so DBL circuits compile unchanged.

use drl_core::builtins::{GateKind, Kind, Spec, Width};

const ONE: Width = Width::One;
const fn f(n: u32) -> Width {
    Width::Fixed(n)
}

macro_rules! spec {
    ($name:literal, [$($alias:literal),*], $kind:expr, $ins:expr, $outs:expr, $w:expr, $a:expr, $doc:literal) => {
        Spec {
            name: $name,
            aliases: &[$($alias),*],
            kind: $kind,
            inputs: $ins,
            outputs: $outs,
            variadic: false,
            default_width: $w,
            default_addr: $a,
            fixed: true,
            doc: $doc,
        }
    };
}

/// DBL's built-ins.
pub static DBL: &[Spec] = &[
    spec!(
        "NAND",
        [],
        Kind::Gate(GateKind::Nand),
        &[("A", ONE), ("B", ONE)],
        &[("OUT", ONE)],
        1,
        0,
        "the only gate"
    ),
    spec!(
        "3-STATE BUFFER",
        ["TRISTATE"],
        Kind::Tristate,
        &[("IN", ONE), ("ENABLE", ONE)],
        &[("OUT", ONE)],
        1,
        0,
        "passes IN when ENABLE = 1"
    ),
    spec!(
        "3-STATE-4",
        ["TRISTATE4"],
        Kind::Tristate,
        &[("IN", Width::Data), ("ENABLE", ONE)],
        &[("OUT", Width::Data)],
        4,
        0,
        "4-bit three-state buffer"
    ),
    spec!(
        "3-STATE-8",
        ["TRISTATE8"],
        Kind::Tristate,
        &[("IN", Width::Data), ("ENABLE", ONE)],
        &[("OUT", Width::Data)],
        8,
        0,
        "8-bit three-state buffer"
    ),
    spec!(
        "3-STATE-12",
        ["TRISTATE12"],
        Kind::Tristate,
        &[("IN", Width::Data), ("ENABLE", ONE)],
        &[("OUT", Width::Data)],
        12,
        0,
        "12-bit three-state buffer"
    ),
    spec!(
        "3-STATE-16",
        ["TRISTATE16"],
        Kind::Tristate,
        &[("IN", Width::Data), ("ENABLE", ONE)],
        &[("OUT", Width::Data)],
        16,
        0,
        "16-bit three-state buffer"
    ),
    spec!("CLOCK", [], Kind::Clock, &[], &[("CLK", ONE)], 1, 0, "square wave"),
    spec!(
        "KEY",
        [],
        Kind::Zero,
        &[],
        &[("OUT", ONE)],
        1,
        0,
        "a key: 0 in simulation"
    ),
    spec!(
        "BUTTON",
        [],
        Kind::Zero,
        &[],
        &[("OUT", ONE)],
        1,
        0,
        "a button: 0 in simulation"
    ),
    spec!(
        "RAM-64K",
        ["RAM"],
        Kind::Ram,
        &[
            ("ADDRESS", Width::Addr),
            ("DATA", Width::Data),
            ("WRITE", ONE),
            ("RESET", ONE),
            ("CLOCK", ONE)
        ],
        &[("OUT", Width::Data)],
        8,
        16,
        "65536 bytes; writes when CLOCK rises"
    ),
    spec!(
        "ROM-64K",
        ["ROM"],
        Kind::Rom,
        &[("ADDRESS", Width::Addr)],
        &[("OUT", Width::Data)],
        8,
        16,
        "65536 bytes from data="
    ),
    spec!(
        "ROM 256×16",
        ["ROM16"],
        Kind::Rom,
        &[("ADDRESS", Width::Addr)],
        &[("OUT", Width::Data)],
        16,
        8,
        "256 words of 16 bits"
    ),
    spec!(
        "4-1BIT",
        [],
        Kind::Split,
        &[("IN", f(4))],
        &[("OUT 3", ONE), ("OUT 2", ONE), ("OUT 1", ONE), ("OUT 0", ONE)],
        4,
        0,
        "split"
    ),
    spec!(
        "8-1BIT",
        [],
        Kind::Split,
        &[("IN", f(8))],
        &[
            ("OUT 7", ONE),
            ("OUT 6", ONE),
            ("OUT 5", ONE),
            ("OUT 4", ONE),
            ("OUT 3", ONE),
            ("OUT 2", ONE),
            ("OUT 1", ONE),
            ("OUT 0", ONE)
        ],
        8,
        0,
        "split"
    ),
    spec!(
        "8-4BIT",
        [],
        Kind::Split,
        &[("IN", f(8))],
        &[("OUT 1", f(4)), ("OUT 0", f(4))],
        8,
        0,
        "split"
    ),
    spec!(
        "16-4BIT",
        [],
        Kind::Split,
        &[("IN", f(16))],
        &[("OUT 3", f(4)), ("OUT 2", f(4)), ("OUT 1", f(4)), ("OUT 0", f(4))],
        16,
        0,
        "split"
    ),
    spec!(
        "16-8BIT",
        [],
        Kind::Split,
        &[("IN", f(16))],
        &[("OUT 1", f(8)), ("OUT 0", f(8))],
        16,
        0,
        "split"
    ),
    spec!(
        "12-1BIT",
        [],
        Kind::Split,
        &[("IN", f(12))],
        &[
            ("OUT 11", ONE),
            ("OUT 10", ONE),
            ("OUT 9", ONE),
            ("OUT 8", ONE),
            ("OUT 7", ONE),
            ("OUT 6", ONE),
            ("OUT 5", ONE),
            ("OUT 4", ONE),
            ("OUT 3", ONE),
            ("OUT 2", ONE),
            ("OUT 1", ONE),
            ("OUT 0", ONE)
        ],
        12,
        0,
        "split"
    ),
    spec!(
        "12-4BIT",
        [],
        Kind::Split,
        &[("IN", f(12))],
        &[("OUT 2", f(4)), ("OUT 1", f(4)), ("OUT 0", f(4))],
        12,
        0,
        "split"
    ),
    spec!(
        "12-8BIT",
        [],
        Kind::Split,
        &[("IN", f(12))],
        &[("OUT 1", f(4)), ("OUT 0", f(8))],
        12,
        0,
        "split"
    ),
    spec!(
        "16-12BIT",
        [],
        Kind::Split,
        &[("IN", f(16))],
        &[("OUT 1", f(4)), ("OUT 0", f(12))],
        16,
        0,
        "split"
    ),
    spec!(
        "1-4BIT",
        [],
        Kind::Merge,
        &[("IN 3", ONE), ("IN 2", ONE), ("IN 1", ONE), ("IN 0", ONE)],
        &[("OUT", f(4))],
        4,
        0,
        "merge"
    ),
    spec!(
        "1-8BIT",
        [],
        Kind::Merge,
        &[
            ("IN 7", ONE),
            ("IN 6", ONE),
            ("IN 5", ONE),
            ("IN 4", ONE),
            ("IN 3", ONE),
            ("IN 2", ONE),
            ("IN 1", ONE),
            ("IN 0", ONE)
        ],
        &[("OUT", f(8))],
        8,
        0,
        "merge"
    ),
    spec!(
        "4-8BIT",
        [],
        Kind::Merge,
        &[("IN 1", f(4)), ("IN 0", f(4))],
        &[("OUT", f(8))],
        8,
        0,
        "merge"
    ),
    spec!(
        "4-16BIT",
        [],
        Kind::Merge,
        &[("IN 3", f(4)), ("IN 2", f(4)), ("IN 1", f(4)), ("IN 0", f(4))],
        &[("OUT", f(16))],
        16,
        0,
        "merge"
    ),
    spec!(
        "8-16BIT",
        [],
        Kind::Merge,
        &[("IN 1", f(8)), ("IN 0", f(8))],
        &[("OUT", f(16))],
        16,
        0,
        "merge"
    ),
    spec!(
        "1-12BIT",
        [],
        Kind::Merge,
        &[
            ("IN 11", ONE),
            ("IN 10", ONE),
            ("IN 9", ONE),
            ("IN 8", ONE),
            ("IN 7", ONE),
            ("IN 6", ONE),
            ("IN 5", ONE),
            ("IN 4", ONE),
            ("IN 3", ONE),
            ("IN 2", ONE),
            ("IN 1", ONE),
            ("IN 0", ONE)
        ],
        &[("OUT", f(12))],
        12,
        0,
        "merge"
    ),
    spec!(
        "4-12BIT",
        [],
        Kind::Merge,
        &[("IN 2", f(4)), ("IN 1", f(4)), ("IN 0", f(4))],
        &[("OUT", f(12))],
        12,
        0,
        "merge"
    ),
    spec!(
        "8-12BIT",
        [],
        Kind::Merge,
        &[("IN 1", f(4)), ("IN 0", f(8))],
        &[("OUT", f(12))],
        12,
        0,
        "merge"
    ),
    spec!(
        "12-16BIT",
        [],
        Kind::Merge,
        &[("IN 1", f(4)), ("IN 0", f(12))],
        &[("OUT", f(16))],
        16,
        0,
        "merge"
    ),
    spec!("LED", [], Kind::Sink, &[("IN", ONE)], &[], 1, 0, "lit at 1"),
    spec!(
        "7-SEGMENT",
        ["SEG7"],
        Kind::Sink,
        &[
            ("A", ONE),
            ("B", ONE),
            ("C", ONE),
            ("D", ONE),
            ("E", ONE),
            ("F", ONE),
            ("G", ONE)
        ],
        &[],
        1,
        0,
        "segments a-g"
    ),
    spec!(
        "TERMINAL",
        ["TTY"],
        Kind::Terminal,
        &[
            ("DATA", f(8)),
            ("WRITE", ONE),
            ("READ", ONE),
            ("RESET", ONE),
            ("CLOCK", ONE)
        ],
        &[("KEY", f(8)), ("READY", ONE)],
        8,
        0,
        "40x16 text screen and a keyboard queue"
    ),
];

/// DBL built-ins DRL does not model, with the reason.
pub fn unsupported(name: &str) -> Option<&'static str> {
    let n = name.to_ascii_uppercase();
    match n.as_str() {
        "PULSE" => Some("PULSE counts simulation steps, which DRL does not have; use a ONESHOT built from a flip-flop"),
        "RGB DISPLAY" | "RGB_DISPLAY" => Some("the RGB display is not supported yet"),
        _ if n.starts_with("BUS-") || n.starts_with("IN-") || n.starts_with("OUT-") => {
            Some("bus and pin chips belong to the DBL editor; declare pins with in/out")
        }
        _ => None,
    }
}
