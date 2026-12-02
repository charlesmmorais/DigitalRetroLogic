//! The boxes the editor can place: DRL's built-ins and parts at chosen
//! widths, the project's chips, the edited chip's pins, constants and the
//! splitters that take buses apart and put them together.
//!
//! A box is named by a key: `AND` (1 bit, 2 inputs), `AND:8x3` (8 bits, 3
//! inputs), `RAM:8@16` (8 data bits, 16 address bits), `IN:8`, `OUT:1`,
//! `CONST:8`, `SPLIT:8/4,4` (8 bits into two nibbles, high first),
//! `JOIN:4,4` (two nibbles into a byte, high first), `BITS:8/2+3` (bits
//! 2..4 of a byte), or a project chip's name.

use std::collections::{HashMap, HashSet};

use drl_core::Library;
use drl_core::builtins::{Builtin, Kind, Options, Spec};
use drl_format::Dialect;

use super::model::{ChipDescription, ChipType, Colour, boxed};

/// Most bits on a wire.
pub const MAX_WIDTH: u32 = 64;

/// A parsed box key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Key {
    /// A built-in or part: its spec, `W`, `A`, number of inputs.
    Builtin {
        /// The spec.
        spec: &'static Spec,
        /// Data width.
        width: u32,
        /// Address width (0 if none).
        addr: u32,
        /// Inputs (gates may have more than two).
        inputs: usize,
    },
    /// An input pin of the edited chip.
    In(u32),
    /// An output pin of the edited chip.
    Out(u32),
    /// A constant of this width.
    Const(u32),
    /// A bus split into parts, high first.
    Split(u32, Vec<u32>),
    /// Parts joined into a bus, high first.
    Join(Vec<u32>),
    /// `n` bits from bit `lo` of a bus of `w` bits.
    Bits {
        /// Bus width.
        w: u32,
        /// Lowest bit.
        lo: u32,
        /// Bits taken.
        n: u32,
    },
    /// A chip of the project.
    Custom(String),
}

fn width_ok(w: u32) -> bool {
    (1..=MAX_WIDTH).contains(&w)
}

fn parts(s: &str) -> Option<Vec<u32>> {
    let v: Option<Vec<u32>> = s
        .split(',')
        .map(|p| p.trim().parse().ok().filter(|w| width_ok(*w)))
        .collect();
    v.filter(|v| !v.is_empty() && v.len() <= 64)
}

impl Key {
    /// Parses a key; `custom` says whether a name is a project chip.
    pub fn parse(key: &str, custom: impl Fn(&str) -> bool) -> Option<Key> {
        let (name, rest) = key.split_once(':').unwrap_or((key, ""));
        let up = name.to_ascii_uppercase();
        let num = |s: &str| s.parse::<u32>().ok().filter(|w| width_ok(*w));
        match up.as_str() {
            "IN" => return Some(Key::In(if rest.is_empty() { 1 } else { num(rest)? })),
            "OUT" => return Some(Key::Out(if rest.is_empty() { 1 } else { num(rest)? })),
            "CONST" => return Some(Key::Const(if rest.is_empty() { 1 } else { num(rest)? })),
            "SPLIT" => {
                let (w, p) = rest.split_once('/')?;
                let (w, p) = (num(w)?, parts(p)?);
                return (p.iter().sum::<u32>() == w).then_some(Key::Split(w, p));
            }
            "JOIN" => {
                let p = parts(rest)?;
                return (p.iter().sum::<u32>() <= MAX_WIDTH).then_some(Key::Join(p));
            }
            "BITS" => {
                let (w, r) = rest.split_once('/')?;
                let (lo, n) = r.split_once('+')?;
                let (w, lo, n) = (num(w)?, lo.parse::<u32>().ok()?, num(n)?);
                return (lo + n <= w).then_some(Key::Bits { w, lo, n });
            }
            _ => {}
        }
        if custom(name) {
            return Some(Key::Custom(up));
        }
        let spec = Dialect::Drl.lookup(name)?;
        let (mut width, mut addr) = (spec.default_width, spec.default_addr);
        let mut inputs = if spec.variadic { 2 } else { spec.inputs.len() };
        if !rest.is_empty() {
            let (r, a) = rest.split_once('@').unwrap_or((rest, ""));
            let (w, n) = r.split_once('x').unwrap_or((r, ""));
            if !w.is_empty() {
                width = num(w)?;
            }
            if !n.is_empty() && spec.variadic {
                inputs = n.parse().ok().filter(|n| (2..=26).contains(n))?;
            }
            if !a.is_empty() {
                addr = a.parse().ok().filter(|a| (1..=20).contains(a))?;
            }
        }
        if spec.fixed {
            (width, addr) = (spec.default_width, spec.default_addr);
        }
        Some(Key::Builtin {
            spec,
            width,
            addr,
            inputs,
        })
    }

    /// The key as text.
    pub fn text(&self) -> String {
        match self {
            Key::Builtin {
                spec,
                width,
                addr,
                inputs,
            } => {
                let mut s = spec.name.to_string();
                let base_inputs = if spec.variadic { 2 } else { spec.inputs.len() };
                let wide = !spec.fixed && spec.has_data_width() && *width != 1;
                let more = spec.variadic && *inputs != base_inputs;
                let addressed = !spec.fixed && spec.has_addr_width();
                if wide || more || addressed {
                    s.push(':');
                    if wide || addressed {
                        s.push_str(&width.to_string());
                    }
                    if more {
                        s.push_str(&format!("x{inputs}"));
                    }
                    if addressed {
                        s.push_str(&format!("@{addr}"));
                    }
                }
                s
            }
            Key::In(w) => format!("IN:{w}"),
            Key::Out(w) => format!("OUT:{w}"),
            Key::Const(w) => format!("CONST:{w}"),
            Key::Split(w, p) => format!("SPLIT:{w}/{}", join(p)),
            Key::Join(p) => format!("JOIN:{}", join(p)),
            Key::Bits { w, lo, n } => format!("BITS:{w}/{lo}+{n}"),
            Key::Custom(n) => n.clone(),
        }
    }

    /// The `drl-core` built-in, for a built-in key.
    pub fn builtin(&self) -> Option<Builtin> {
        match self {
            Key::Builtin {
                spec,
                width,
                addr,
                inputs,
            } => Some(Builtin {
                spec,
                width: *width,
                addr: *addr,
                n_inputs: *inputs,
                options: Options::default(),
            }),
            _ => None,
        }
    }

    /// The same box at another data width (if it has one).
    pub fn with_width(&self, w: u32) -> Option<Key> {
        if !width_ok(w) {
            return None;
        }
        match self {
            Key::Builtin { spec, addr, inputs, .. } if !spec.fixed && spec.has_data_width() => Some(Key::Builtin {
                spec,
                width: w,
                addr: *addr,
                inputs: *inputs,
            }),
            Key::In(_) => Some(Key::In(w)),
            Key::Out(_) => Some(Key::Out(w)),
            Key::Const(_) => Some(Key::Const(w)),
            _ => None,
        }
    }
}

fn join(p: &[u32]) -> String {
    p.iter().map(ToString::to_string).collect::<Vec<_>>().join(",")
}

fn pins_of(v: &[drl_core::Pin]) -> Vec<(String, u32)> {
    v.iter().map(|p| (p.name.clone(), p.width)).collect()
}

/// Colour of a box by what it is.
fn colour_of(k: &Key) -> Colour {
    match k {
        Key::Builtin { spec, .. } => match spec.kind {
            Kind::Gate(_) | Kind::Mux | Kind::Tristate | Kind::OpenCollector => Colour::rgb(0.73, 0.26, 0.26),
            Kind::Dff | Kind::DffSr | Kind::Reg | Kind::Latch => Colour::rgb(0.2, 0.45, 0.7),
            Kind::Ram | Kind::Rom => Colour::rgb(0.25, 0.55, 0.35),
            Kind::Model(_) => Colour::rgb(0.12, 0.12, 0.13),
            _ => Colour::rgb(0.45, 0.35, 0.6),
        },
        Key::Split(..) | Key::Join(_) | Key::Bits { .. } => Colour::rgb(0.1, 0.1, 0.1),
        Key::Const(_) => Colour::rgb(0.3, 0.3, 0.32),
        _ => Colour::rgb(0.5, 0.5, 0.5),
    }
}

/// The box of a key. `custom` gives a project chip's pins.
pub fn describe(
    k: &Key,
    custom: impl Fn(&str) -> Option<(Vec<(String, u32)>, Vec<(String, u32)>)>,
) -> Option<ChipDescription> {
    let key = k.text();
    let label = |s: &str| s.to_string();
    Some(match k {
        Key::Builtin { spec, width, .. } => {
            let b = k.builtin()?;
            let shown = if !spec.fixed && spec.has_data_width() && *width != 1 {
                format!("{} {width}", spec.name)
            } else {
                spec.name.to_string()
            };
            let t = if spec.kind == Kind::Terminal {
                ChipType::Terminal
            } else {
                ChipType::Builtin
            };
            let mut d = boxed(
                &key,
                &shown,
                t,
                colour_of(k),
                &pins_of(&b.inputs()),
                &pins_of(&b.outputs()),
            );
            d.name = key;
            let _ = label;
            let mut d = with_label(d, &shown);
            if t == ChipType::Terminal {
                // Room for its screen.
                d.size.x = d.size.x.max(4.5);
                d.size.y = d.size.y.max(2.25);
            }
            return Some(d);
        }
        Key::In(w) => boxed(&key, "IN", ChipType::In, colour_of(k), &[], &[("OUT".into(), *w)]),
        Key::Out(w) => boxed(&key, "OUT", ChipType::Out, colour_of(k), &[("IN".into(), *w)], &[]),
        Key::Const(w) => boxed(&key, "", ChipType::Const, colour_of(k), &[], &[("OUT".into(), *w)]),
        Key::Split(w, p) => {
            let outs: Vec<(String, u32)> = numbered(p);
            thin(boxed(
                &key,
                "",
                ChipType::Split,
                colour_of(k),
                &[("IN".into(), *w)],
                &outs,
            ))
        }
        Key::Join(p) => {
            let ins: Vec<(String, u32)> = numbered(p);
            thin(boxed(
                &key,
                "",
                ChipType::Join,
                colour_of(k),
                &ins,
                &[("OUT".into(), p.iter().sum())],
            ))
        }
        Key::Bits { w, lo, n } => boxed(
            &key,
            &format!("[{}:{lo}]", lo + n - 1),
            ChipType::Split,
            colour_of(k),
            &[("IN".into(), *w)],
            &[("OUT".into(), *n)],
        ),
        Key::Custom(name) => {
            let (ins, outs) = custom(name)?;
            boxed(&key, name, ChipType::Custom, Colour::rgb(0.5, 0.5, 0.5), &ins, &outs)
        }
    })
}

/// A short name for a key, for menus: `AND 8`, `AND 3 in`, `IN 8`,
/// `SPLIT 8 to 1x8`, `RAM 8 x 2^16`...
pub fn display_name(lib: &ChipLibrary, key: &str) -> String {
    match lib.key(key) {
        Some(Key::Builtin {
            spec,
            width,
            addr,
            inputs,
        }) => {
            let mut s = spec.name.to_string();
            if !spec.fixed && spec.has_data_width() && width != 1 {
                s.push_str(&format!(" {width}"));
            }
            if spec.variadic && inputs != 2 {
                s.push_str(&format!(" {inputs} in"));
            }
            if !spec.fixed && spec.has_addr_width() {
                s.push_str(&format!(" \u{d7}2^{addr}"));
            }
            s
        }
        Some(Key::In(w)) => {
            if w == 1 {
                "IN".into()
            } else {
                format!("IN {w}")
            }
        }
        Some(Key::Out(w)) => {
            if w == 1 {
                "OUT".into()
            } else {
                format!("OUT {w}")
            }
        }
        Some(Key::Const(w)) => format!("CONST {w}"),
        Some(Key::Split(w, p)) => format!("SPLIT {w}\u{2192}{}", parts_text(&p)),
        Some(Key::Join(p)) => format!("JOIN {}\u{2192}{}", parts_text(&p), p.iter().sum::<u32>()),
        Some(Key::Bits { lo, n, .. }) => format!("BITS [{}:{lo}]", lo + n - 1),
        Some(Key::Custom(n)) => n,
        None => key.to_string(),
    }
}

/// `1x8` for eight 1-bit parts, else `4,4`.
fn parts_text(p: &[u32]) -> String {
    match p.first() {
        Some(&f) if p.iter().all(|&x| x == f) && p.len() > 1 => format!("{f}\u{d7}{}", p.len()),
        _ => join(p),
    }
}

/// Splitters are drawn narrow, as in DigitalBinaryLogic.
fn thin(mut d: ChipDescription) -> ChipDescription {
    d.size.x = super::model::GRID * 3.0;
    d
}

/// Pins named after their bits, high part first.
fn numbered(p: &[u32]) -> Vec<(String, u32)> {
    let mut hi: u32 = p.iter().sum();
    p.iter()
        .map(|&w| {
            let lo = hi - w;
            let name = if w == 1 {
                format!("{lo}")
            } else {
                format!("{}:{lo}", hi - 1)
            };
            hi = lo;
            (name, w)
        })
        .collect()
}

fn with_label(mut d: ChipDescription, shown: &str) -> ChipDescription {
    // The size was computed for the key; recompute it for the shown label.
    let w = (shown.chars().count() as f32 * 0.16 + 0.4).max(super::model::GRID * 6.0);
    d.size.x = (w / super::model::GRID).ceil() * super::model::GRID;
    d
}

/// The boxes known to the editor, by key.
#[derive(Clone, Default)]
pub struct ChipLibrary {
    chips: HashMap<String, ChipDescription>,
    /// The project's chips and the system chips (the 74LS), compiled (for
    /// pins and for simulation).
    pub drl: Library,
    /// Upper-case names of the system chips in `drl`.
    system: HashSet<String>,
}

fn system_names(p: &drl_format::Project) -> HashSet<String> {
    p.library
        .iter()
        .filter(|c| p.is_system(&c.name))
        .map(|c| c.name.to_ascii_uppercase())
        .collect()
}

impl ChipLibrary {
    /// A library over a project's compiled chips.
    pub fn new(project: &drl_format::Project) -> ChipLibrary {
        let mut lib = ChipLibrary {
            chips: HashMap::new(),
            drl: project.library.clone(),
            system: system_names(project),
        };
        for (_, keys) in default_collections() {
            for k in keys {
                lib.ensure(&k);
            }
        }
        let names: Vec<String> = lib.drl.iter().map(|c| c.name.clone()).collect();
        for n in names {
            lib.ensure(&n);
        }
        lib
    }

    /// True if `name` is a chip of the project or a system chip.
    pub fn is_custom(&self, name: &str) -> bool {
        self.drl.get(&name.to_ascii_uppercase()).is_some()
    }

    /// True if `name` is a system chip (a 74LS), which every project has
    /// and none can change.
    pub fn is_system(&self, name: &str) -> bool {
        self.system.contains(&name.to_ascii_uppercase())
    }

    /// The system chips, by name.
    pub fn system_names(&self) -> Vec<String> {
        let mut v: Vec<String> = self.system.iter().cloned().collect();
        v.sort_by_key(|n| ttl_order(n));
        v
    }

    /// Parses a key against this library.
    pub fn key(&self, key: &str) -> Option<Key> {
        Key::parse(key, |n| self.is_custom(n))
    }

    /// Makes the box of `key` available to [`ChipLibrary::get`]; returns its
    /// canonical key.
    pub fn ensure(&mut self, key: &str) -> Option<String> {
        let k = self.key(key)?;
        let text = k.text();
        if !self.chips.contains_key(&text.to_ascii_uppercase()) {
            let drl = &self.drl;
            let d = describe(&k, |n| {
                let c = drl.get(&n.to_ascii_uppercase())?;
                Some((
                    c.inputs.iter().map(|p| (p.name.clone(), p.width)).collect(),
                    c.outputs.iter().map(|p| (p.name.clone(), p.width)).collect(),
                ))
            })?;
            self.chips.insert(text.to_ascii_uppercase(), d);
        }
        Some(text)
    }

    /// A box by key (after [`ChipLibrary::ensure`]).
    pub fn get(&self, key: &str) -> Option<&ChipDescription> {
        self.chips.get(&key.to_ascii_uppercase())
    }

    /// Every box made so far.
    pub fn iter(&self) -> impl Iterator<Item = &ChipDescription> {
        self.chips.values()
    }

    /// The project's chips, by name.
    pub fn custom_names(&self) -> Vec<String> {
        let mut v: Vec<String> = self
            .drl
            .iter()
            .map(|c| c.name.clone())
            .filter(|n| !self.is_system(n))
            .collect();
        v.sort();
        v
    }

    /// True if chip `name` uses `editing` (so it cannot be placed inside it).
    pub fn uses(&self, name: &str, editing: &str) -> bool {
        fn go(lib: &Library, name: &str, editing: &str, depth: usize) -> bool {
            if name.eq_ignore_ascii_case(editing) {
                return true;
            }
            if depth > 64 {
                return false;
            }
            let Some(c) = lib.get(&name.to_ascii_uppercase()) else {
                return false;
            };
            c.instances.iter().any(|i| match &i.chip {
                drl_core::ChipRef::Custom(n) => go(lib, n, editing, depth + 1),
                drl_core::ChipRef::Builtin(_) => false,
            })
        }
        go(&self.drl, name, editing, 0)
    }

    /// Forgets the boxes of project chips (after the project changed).
    pub fn refresh(&mut self, project: &drl_format::Project) {
        self.chips.retain(|_, d| d.chip_type != ChipType::Custom);
        self.drl = project.library.clone();
        self.system = system_names(project);
        let names: Vec<String> = self.drl.iter().map(|c| c.name.clone()).collect();
        for n in names {
            self.ensure(&n);
        }
    }
}

/// Sorts `SN74LS00`, `SN74LS02`... `SN74LS688` by number.
fn ttl_order(name: &str) -> (u32, String) {
    let digits: String = name
        .trim_start_matches(|c: char| !c.is_ascii_digit())
        .trim_start_matches("74")
        .trim_start_matches(|c: char| !c.is_ascii_digit())
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    (digits.parse().unwrap_or(u32::MAX), name.to_string())
}

/// The bottom bar's group of the system chips.
pub const TTL_GROUP: &str = "74LS";

/// The bottom bar's groups of a new project.
pub fn default_collections() -> Vec<(&'static str, Vec<String>)> {
    let s = |v: &[&str]| v.iter().map(|x| (*x).to_string()).collect::<Vec<_>>();
    vec![
        (
            "IN/OUT",
            s(&[
                "IN", "OUT", "IN:4", "OUT:4", "IN:8", "OUT:8", "IN:16", "OUT:16", "CONST", "CONST:8",
            ]),
        ),
        (
            "GATES",
            s(&[
                "NOT", "BUF", "AND", "OR", "NAND", "NOR", "XOR", "XNOR", "AND:1x3", "OR:1x3", "NAND:1x3", "AND:8",
                "OR:8", "NOT:8",
            ]),
        ),
        ("BUS", s(&["TRISTATE", "TRISTATE:8", "OC", "PULLUP", "MUX", "MUX:8"])),
        (
            "SPLIT/JOIN",
            s(&[
                "SPLIT:4/1,1,1,1",
                "JOIN:1,1,1,1",
                "SPLIT:8/1,1,1,1,1,1,1,1",
                "JOIN:1,1,1,1,1,1,1,1",
                "SPLIT:8/4,4",
                "JOIN:4,4",
                "SPLIT:16/8,8",
                "JOIN:8,8",
            ]),
        ),
        (
            "MEMORY",
            s(&["DFF", "DFFSR", "LATCH", "REG:8", "DFF:8", "RAM:8@8", "ROM:8@8"]),
        ),
        ("TIME", s(&["CLOCK"])),
        ("DEVICES", s(&["TERMINAL", "I8080", "I8224", "I8228", "MC6850"])),
    ]
}
