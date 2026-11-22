//! Built-in chips: the primitives every design is made of.
//!
//! A built-in has a fixed list of pins whose widths may follow the design:
//! `W` (the data width, e.g. of a gate or register) and `A` (an address
//! width) are taken from the arguments, or from `with width=n`. Gates take
//! any number of inputs from 2 up.

use crate::design::Pin;
use crate::logic::MAX_WIDTH;

/// Widest address of a RAM or ROM, in bits (1 Mi words).
pub const MAX_ADDR_BITS: u32 = 20;
/// Most inputs of one gate.
pub const MAX_GATE_INPUTS: usize = 26;
/// Default CLOCK period: 1 µs (1 MHz).
pub const DEFAULT_PERIOD_PS: u64 = 1_000_000;

/// The logic function of a gate.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum GateKind {
    /// Copies its input.
    Buf,
    /// Inverts its input.
    Not,
    /// AND of all inputs.
    And,
    /// OR of all inputs.
    Or,
    /// NOT of AND.
    Nand,
    /// NOT of OR.
    Nor,
    /// XOR of all inputs.
    Xor,
    /// NOT of XOR.
    Xnor,
}

/// What a built-in does.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    /// A gate over all its inputs, bit by bit.
    Gate(GateKind),
    /// `OUT = SEL ? B : A`.
    Mux,
    /// Passes `IN` when `ENABLE` is 1, else drives nothing (`Z`).
    Tristate,
    /// Open collector: drives 0 where `IN` is 0, nothing (`Z`) where it is 1.
    OpenCollector,
    /// A weak 1 (resistor to the supply).
    PullUp,
    /// A weak 0 (resistor to ground).
    PullDown,
    /// Edge-triggered D flip-flop: `Q` takes `D` when `CLK` rises.
    Dff,
    /// D flip-flop with asynchronous preset and clear (active low), and `QN`.
    DffSr,
    /// Register: on a rising `CLK`, clears on `RESET`, else loads `D` if `LOAD`.
    Reg,
    /// Transparent latch: `Q` follows `D` while `EN` is 1.
    Latch,
    /// RAM of `2^A` words of `W` bits: reads at once, writes when `CLOCK` rises.
    Ram,
    /// ROM of `2^A` words of `W` bits, contents from `data=`.
    Rom,
    /// Square wave with the `period=` given.
    Clock,
    /// Serial terminal: prints `DATA` when `CLOCK` rises with `WRITE`; `KEY`
    /// and `READY` show typed keys, `READ` takes one.
    Terminal,
    /// Splits an input into outputs (first output = most significant bits).
    Split,
    /// Joins inputs into one output (first input = most significant bits).
    Merge,
    /// Shows its inputs (a display); does nothing in simulation.
    Sink,
    /// Gives 0 (a key or button that no one presses in simulation).
    Zero,
    /// A behavioral part written in Rust (see [`crate::model`]).
    Model(&'static crate::model::ModelSpec),
}

/// How wide a built-in's pin is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Width {
    /// One bit.
    One,
    /// The data width `W`.
    Data,
    /// The address width `A`.
    Addr,
    /// A fixed width.
    Fixed(u32),
}

/// A built-in chip type.
#[derive(Debug, PartialEq, Eq)]
pub struct Spec {
    /// Name used in text (upper case).
    pub name: &'static str,
    /// Other accepted names.
    pub aliases: &'static [&'static str],
    /// What it does.
    pub kind: Kind,
    /// Input pins in argument order. For a gate, the first two of any number.
    pub inputs: &'static [(&'static str, Width)],
    /// Output pins.
    pub outputs: &'static [(&'static str, Width)],
    /// Gates: any number of inputs from 2 (named A, B, C, ...).
    pub variadic: bool,
    /// `W` when nothing else sets it (zero-input chips, ROMs).
    pub default_width: u32,
    /// `A` when nothing else sets it.
    pub default_addr: u32,
    /// `W` and `A` are always the defaults (fixed-size chips).
    pub fixed: bool,
    /// One line for people and models.
    pub doc: &'static str,
}

impl Spec {
    /// True if some pin follows `W`.
    pub fn has_data_width(&self) -> bool {
        self.inputs.iter().chain(self.outputs).any(|(_, w)| *w == Width::Data)
    }

    /// True if some pin follows `A`.
    pub fn has_addr_width(&self) -> bool {
        self.inputs.iter().chain(self.outputs).any(|(_, w)| *w == Width::Addr)
    }

    /// Name of input `i` (gates: A, B, C, ... for any count).
    pub fn input_name(&self, i: usize) -> String {
        if self.variadic {
            char::from(b'A' + (i % 26) as u8).to_string()
        } else {
            self.inputs.get(i).map(|(n, _)| (*n).to_string()).unwrap_or_default()
        }
    }

    /// Width rule of input `i`.
    pub fn input_width(&self, i: usize) -> Width {
        if self.variadic {
            Width::Data
        } else {
            self.inputs.get(i).map_or(Width::One, |(_, w)| *w)
        }
    }
}

const W: Width = Width::Data;
const ONE: Width = Width::One;
const A: Width = Width::Addr;

macro_rules! gate {
    ($name:literal, $kind:ident, $doc:literal) => {
        Spec {
            name: $name,
            aliases: &[],
            kind: Kind::Gate(GateKind::$kind),
            inputs: &[("A", W), ("B", W)],
            outputs: &[("OUT", W)],
            variadic: true,
            default_width: 1,
            default_addr: 0,
            fixed: false,
            doc: $doc,
        }
    };
}

/// The built-ins of `.drl` files.
pub static DRL: &[Spec] = &[
    Spec {
        name: "NOT",
        aliases: &["INV"],
        kind: Kind::Gate(GateKind::Not),
        inputs: &[("A", W)],
        outputs: &[("OUT", W)],
        variadic: false,
        default_width: 1,
        default_addr: 0,
        fixed: false,
        doc: "inverter, bit by bit",
    },
    Spec {
        name: "BUF",
        aliases: &[],
        kind: Kind::Gate(GateKind::Buf),
        inputs: &[("A", W)],
        outputs: &[("OUT", W)],
        variadic: false,
        default_width: 1,
        default_addr: 0,
        fixed: false,
        doc: "buffer (copies its input)",
    },
    gate!("AND", And, "AND of 2 or more inputs, bit by bit"),
    gate!("OR", Or, "OR of 2 or more inputs, bit by bit"),
    gate!("NAND", Nand, "NAND of 2 or more inputs, bit by bit"),
    gate!("NOR", Nor, "NOR of 2 or more inputs, bit by bit"),
    gate!("XOR", Xor, "XOR of 2 or more inputs, bit by bit"),
    gate!("XNOR", Xnor, "XNOR of 2 or more inputs, bit by bit"),
    Spec {
        name: "MUX",
        aliases: &[],
        kind: Kind::Mux,
        inputs: &[("SEL", ONE), ("A", W), ("B", W)],
        outputs: &[("OUT", W)],
        variadic: false,
        default_width: 1,
        default_addr: 0,
        fixed: false,
        doc: "OUT = B when SEL is 1, else A",
    },
    Spec {
        name: "TRISTATE",
        aliases: &["TRI"],
        kind: Kind::Tristate,
        inputs: &[("IN", W), ("ENABLE", ONE)],
        outputs: &[("OUT", W)],
        variadic: false,
        default_width: 1,
        default_addr: 0,
        fixed: false,
        doc: "three-state buffer: IN when ENABLE is 1, else not driven (z)",
    },
    Spec {
        name: "OC",
        aliases: &["OPEN_COLLECTOR"],
        kind: Kind::OpenCollector,
        inputs: &[("IN", W)],
        outputs: &[("OUT", W)],
        variadic: false,
        default_width: 1,
        default_addr: 0,
        fixed: false,
        doc: "open collector: drives 0 where IN is 0, nothing where it is 1 (add a PULLUP)",
    },
    Spec {
        name: "PULLUP",
        aliases: &[],
        kind: Kind::PullUp,
        inputs: &[],
        outputs: &[("OUT", W)],
        variadic: false,
        default_width: 1,
        default_addr: 0,
        fixed: false,
        doc: "weak 1 that any strong driver overrides (with width=n)",
    },
    Spec {
        name: "PULLDOWN",
        aliases: &[],
        kind: Kind::PullDown,
        inputs: &[],
        outputs: &[("OUT", W)],
        variadic: false,
        default_width: 1,
        default_addr: 0,
        fixed: false,
        doc: "weak 0 that any strong driver overrides (with width=n)",
    },
    Spec {
        name: "DFF",
        aliases: &[],
        kind: Kind::Dff,
        inputs: &[("D", W), ("CLK", ONE)],
        outputs: &[("Q", W)],
        variadic: false,
        default_width: 1,
        default_addr: 0,
        fixed: false,
        doc: "edge-triggered flip-flop: Q takes D when CLK rises",
    },
    Spec {
        name: "DFFSR",
        aliases: &[],
        kind: Kind::DffSr,
        inputs: &[("D", W), ("CLK", ONE), ("PRE_N", ONE), ("CLR_N", ONE)],
        outputs: &[("Q", W), ("QN", W)],
        variadic: false,
        default_width: 1,
        default_addr: 0,
        fixed: false,
        doc: "D flip-flop with asynchronous preset and clear (active low): Q takes D when CLK rises; PRE_N low sets, CLR_N low clears at once (both low: Q and QN high, as a 74LS74)",
    },
    Spec {
        name: "REG",
        aliases: &[],
        kind: Kind::Reg,
        inputs: &[("D", W), ("LOAD", ONE), ("RESET", ONE), ("CLK", ONE)],
        outputs: &[("Q", W)],
        variadic: false,
        default_width: 1,
        default_addr: 0,
        fixed: false,
        doc: "register: when CLK rises, Q = 0 if RESET, else D if LOAD",
    },
    Spec {
        name: "LATCH",
        aliases: &[],
        kind: Kind::Latch,
        inputs: &[("D", W), ("EN", ONE)],
        outputs: &[("Q", W)],
        variadic: false,
        default_width: 1,
        default_addr: 0,
        fixed: false,
        doc: "transparent latch: Q follows D while EN is 1",
    },
    Spec {
        name: "RAM",
        aliases: &[],
        kind: Kind::Ram,
        inputs: &[
            ("ADDRESS", A),
            ("DATA", W),
            ("WRITE", ONE),
            ("RESET", ONE),
            ("CLOCK", ONE),
        ],
        outputs: &[("OUT", W)],
        variadic: false,
        default_width: 8,
        default_addr: 0,
        fixed: false,
        doc: "RAM of 2^A words: OUT shows the addressed word; when CLOCK rises, clears on RESET or writes DATA on WRITE",
    },
    Spec {
        name: "ROM",
        aliases: &[],
        kind: Kind::Rom,
        inputs: &[("ADDRESS", A)],
        outputs: &[("OUT", W)],
        variadic: false,
        default_width: 8,
        default_addr: 0,
        fixed: false,
        doc: "ROM of 2^A words of W bits (with width=W, data=[...])",
    },
    Spec {
        name: "CLOCK",
        aliases: &[],
        kind: Kind::Clock,
        inputs: &[],
        outputs: &[("CLK", ONE)],
        variadic: false,
        default_width: 1,
        default_addr: 0,
        fixed: false,
        doc: "square wave, low then high (with period=500ns; default 1us)",
    },
    Spec {
        name: "TERMINAL",
        aliases: &["TTY"],
        kind: Kind::Terminal,
        inputs: &[
            ("DATA", Width::Fixed(8)),
            ("WRITE", ONE),
            ("READ", ONE),
            ("RESET", ONE),
            ("CLOCK", ONE),
        ],
        outputs: &[("KEY", Width::Fixed(8)), ("READY", ONE)],
        variadic: false,
        default_width: 8,
        default_addr: 0,
        fixed: false,
        doc: "terminal: when CLOCK rises, prints DATA on WRITE and drops the oldest key on READ; KEY/READY show typed keys",
    },
];

/// Finds a built-in by name (case-insensitive) in `set`.
pub fn lookup(set: &'static [Spec], name: &str) -> Option<&'static Spec> {
    set.iter()
        .find(|s| s.name.eq_ignore_ascii_case(name) || s.aliases.iter().any(|a| a.eq_ignore_ascii_case(name)))
}

/// Propagation delay of an output: to a 1 (`tPLH`) and to a 0 (`tPHL`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Delay {
    /// Low-to-high, picoseconds.
    pub rise_ps: u32,
    /// High-to-low, picoseconds.
    pub fall_ps: u32,
}

impl Delay {
    /// The same delay both ways.
    pub const fn both(ps: u32) -> Delay {
        Delay {
            rise_ps: ps,
            fall_ps: ps,
        }
    }

    /// True for zero delay (a delta cycle).
    pub const fn is_zero(self) -> bool {
        self.rise_ps == 0 && self.fall_ps == 0
    }
}

/// Options of a built-in instance (`with ...`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Options {
    /// ROM contents.
    pub data: Vec<u64>,
    /// CLOCK period in picoseconds.
    pub period_ps: Option<u64>,
    /// Output delay (gates: input to output; clocked parts: clock to output;
    /// memories: access time).
    pub delay: Option<Delay>,
    /// Setup time before a clock edge, picoseconds (clocked parts).
    pub setup_ps: Option<u32>,
    /// Hold time after a clock edge, picoseconds (clocked parts).
    pub hold_ps: Option<u32>,
}

/// A built-in placed in a design, with its widths settled.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Builtin {
    /// Its type.
    pub spec: &'static Spec,
    /// `W`.
    pub width: u32,
    /// `A` (0 if it has no address).
    pub addr: u32,
    /// Number of inputs (gates may have more than two).
    pub n_inputs: usize,
    /// `with` options.
    pub options: Options,
}

impl Builtin {
    /// Width of one pin rule.
    pub fn resolve(&self, w: Width) -> u32 {
        match w {
            Width::One => 1,
            Width::Data => self.width,
            Width::Addr => self.addr,
            Width::Fixed(n) => n,
        }
    }

    /// Input pins, in argument order.
    pub fn inputs(&self) -> Vec<Pin> {
        (0..self.n_inputs)
            .map(|i| Pin::new(self.spec.input_name(i), self.resolve(self.spec.input_width(i))))
            .collect()
    }

    /// Output pins.
    pub fn outputs(&self) -> Vec<Pin> {
        self.spec
            .outputs
            .iter()
            .map(|(n, w)| Pin::new(*n, self.resolve(*w)))
            .collect()
    }

    /// Checks widths and options; returns what is wrong.
    pub fn validate(&self) -> Result<(), String> {
        if self.width == 0 || self.width > MAX_WIDTH {
            return Err(format!(
                "{}: width {} is out of range 1..{MAX_WIDTH}",
                self.spec.name, self.width
            ));
        }
        if self.spec.has_addr_width() && (self.addr == 0 || self.addr > MAX_ADDR_BITS) {
            return Err(format!(
                "{}: address width {} is out of range 1..{MAX_ADDR_BITS}",
                self.spec.name, self.addr
            ));
        }
        if self.spec.variadic && !(2..=MAX_GATE_INPUTS).contains(&self.n_inputs) {
            return Err(format!("{} takes 2 to {MAX_GATE_INPUTS} inputs", self.spec.name));
        }
        if self.spec.kind == Kind::Rom && self.options.data.len() > (1usize << self.addr) {
            return Err(format!(
                "ROM data has {} words; a {}-bit address holds {}",
                self.options.data.len(),
                self.addr,
                1usize << self.addr
            ));
        }
        Ok(())
    }
}

/// `NAME(IN:W, ...) -> OUT:W` text for a built-in, with its width rules.
pub fn signature(spec: &Spec) -> String {
    let w = |w: &Width| match w {
        Width::One => String::new(),
        Width::Data => ":W".into(),
        Width::Addr => ":A".into(),
        Width::Fixed(n) => format!(":{n}"),
    };
    let mut ins: Vec<String> = spec.inputs.iter().map(|(n, x)| format!("{n}{}", w(x))).collect();
    if spec.variadic {
        ins.push("...".into());
    }
    let outs: Vec<String> = spec.outputs.iter().map(|(n, x)| format!("{n}{}", w(x))).collect();
    let outs = if outs.is_empty() {
        "(no outputs)".into()
    } else {
        outs.join(", ")
    };
    format!("{}({}) -> {outs}", spec.name, ins.join(", "))
}
