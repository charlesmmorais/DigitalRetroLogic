//! Logisim-evolution circuits (`.circ`) into `.drl`.
//!
//! An essential subset is understood: the gates (AND, OR, NAND, NOR, XOR,
//! XNOR with their width, inputs, size, facing and negated inputs; NOT,
//! Buffer), controlled buffers and inverters (three-state), pins, wires
//! (joined where they meet, end to end or end to side), splitters, tunnels,
//! constants, power and ground, D flip-flops and subcircuits. Every
//! Logisim circuit becomes a chip; a subcircuit placed in another becomes a
//! call of its chip. Probes and text are ignored; anything else is an error
//! that names it.
//!
//! Connections are found from geometry, as Logisim does: every port of a
//! component sits at a point computed from the component's location and
//! attributes, as in Logisim-evolution's source. Wires meet where an end
//! touches another wire's end or side; crossing wires do not meet.
//! Logisim ignores a gate input that nothing is connected to, and so does
//! the import; other unconnected inputs read 0.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Write as _;

use roxmltree::{Document, Node};

/// Largest `.circ` accepted, in bytes.
pub const MAX_XML_BYTES: usize = 32 * 1024 * 1024;
/// Most components in one circuit.
pub const MAX_COMPONENTS: usize = 200_000;

/// What an import gave.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Imported {
    /// The `.drl` text: the chip of the chosen circuit, after the chips of
    /// its subcircuits.
    pub drl: String,
    /// The chip of the chosen circuit.
    pub top: String,
    /// Every chip written, subcircuits first.
    pub chips: Vec<String>,
    /// Things that import but may not behave as in Logisim.
    pub warnings: Vec<String>,
}

type Pt = (i32, i32);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Facing {
    East,
    West,
    North,
    South,
}

impl Facing {
    fn parse(s: &str) -> Result<Facing, String> {
        Ok(match s {
            "east" => Facing::East,
            "west" => Facing::West,
            "north" => Facing::North,
            "south" => Facing::South,
            other => return Err(format!("unknown facing '{other}'")),
        })
    }

    fn reverse(self) -> Facing {
        match self {
            Facing::East => Facing::West,
            Facing::West => Facing::East,
            Facing::North => Facing::South,
            Facing::South => Facing::North,
        }
    }

    /// Logisim's `Location.translate(dir, dist, right)` from (0, 0).
    fn translate(self, dist: i32, right: i32) -> Pt {
        match self {
            Facing::East => (dist, right),
            Facing::West => (-dist, -right),
            Facing::South => (-right, dist),
            Facing::North => (right, -dist),
        }
    }
}

struct Comp {
    /// The library's `desc` (`#Gates`, ...), `None` for this file's circuits.
    lib: Option<String>,
    name: String,
    loc: Pt,
    attrs: HashMap<String, String>,
}

impl Comp {
    fn attr(&self, k: &str) -> Option<&str> {
        self.attrs.get(k).map(String::as_str)
    }

    fn int(&self, k: &str, default: i64) -> Result<i64, String> {
        match self.attr(k) {
            None => Ok(default),
            Some(v) => {
                parse_int(v).ok_or_else(|| format!("{} at {:?}: {k}='{v}' is not a number", self.name, self.loc))
            }
        }
    }

    fn width(&self) -> Result<u32, String> {
        let w = self.int("width", 1)?;
        if (1..=64).contains(&w) {
            Ok(w as u32)
        } else {
            Err(format!(
                "{} at {:?}: width {w} (DigitalRetroLogic handles 1 to 64 bits)",
                self.name, self.loc
            ))
        }
    }

    fn facing(&self, default: Facing) -> Result<Facing, String> {
        self.attr("facing").map_or(Ok(default), Facing::parse)
    }

    fn at(&self, d: Pt) -> Pt {
        (self.loc.0 + d.0, self.loc.1 + d.1)
    }
}

struct Appear {
    anchor: Pt,
    facing: Facing,
    /// (pin location in the circuit, port position in the appearance).
    ports: Vec<(Pt, Pt)>,
}

struct Circuit {
    name: String,
    attrs: HashMap<String, String>,
    comps: Vec<Comp>,
    wires: Vec<(Pt, Pt)>,
    appear: Option<Appear>,
}

fn parse_int(v: &str) -> Option<i64> {
    let v = v.trim();
    if let Some(h) = v.strip_prefix("0x").or_else(|| v.strip_prefix("0X")) {
        u64::from_str_radix(h, 16).ok().map(|u| u as i64)
    } else {
        v.parse().ok()
    }
}

fn parse_pt(s: &str) -> Result<Pt, String> {
    let t = s.trim().trim_start_matches('(').trim_end_matches(')');
    let (a, b) = t.split_once(',').ok_or_else(|| format!("bad point '{s}'"))?;
    let x = a.trim().parse().map_err(|_| format!("bad point '{s}'"))?;
    let y = b.trim().parse().map_err(|_| format!("bad point '{s}'"))?;
    Ok((x, y))
}

fn elements<'a, 'i>(n: Node<'a, 'i>, tag: &'a str) -> impl Iterator<Item = Node<'a, 'i>> + 'a {
    n.children()
        .filter(move |c| c.is_element() && c.tag_name().name() == tag)
}

fn attrs_of(n: Node<'_, '_>) -> HashMap<String, String> {
    elements(n, "a")
        .filter_map(|a| {
            let k = a.attribute("name")?;
            let v = a
                .attribute("val")
                .map_or_else(|| a.text().unwrap_or("").to_string(), str::to_string);
            Some((k.to_string(), v))
        })
        .collect()
}

/// A point given as `x`, `y`, or as the centre of `x`, `y`, `width`, `height`.
fn svg_point(n: Node<'_, '_>) -> Result<Pt, String> {
    let num = |k: &str| -> Result<f64, String> {
        n.attribute(k)
            .ok_or_else(|| format!("<{}> without {k}", n.tag_name().name()))?
            .trim()
            .parse::<f64>()
            .map_err(|_| format!("<{}>: bad {k}", n.tag_name().name()))
    };
    let (x, y) = (num("x")?, num("y")?);
    if n.has_attribute("width") && n.has_attribute("height") {
        Ok((
            (x + num("width")? / 2.0).round() as i32,
            (y + num("height")? / 2.0).round() as i32,
        ))
    } else {
        Ok((x as i32, y as i32))
    }
}

fn parse_appear(n: Node<'_, '_>) -> Result<Option<Appear>, String> {
    let mut anchor = None;
    let mut ports = Vec::new();
    for c in n.children().filter(Node::is_element) {
        match c.tag_name().name() {
            "circ-anchor" | "circ-origin" => {
                let f = c.attribute("facing").map_or(Ok(Facing::East), Facing::parse)?;
                anchor = Some((svg_point(c)?, f));
            }
            "circ-port" => {
                let pin = parse_pt(c.attribute("pin").ok_or("<circ-port> without pin")?)?;
                ports.push((pin, svg_point(c)?));
            }
            _ => {}
        }
    }
    Ok(anchor.map(|(anchor, facing)| Appear { anchor, facing, ports }))
}

/// Logisim pins, in a fixed order: by location, top to bottom, left to right.
#[derive(Clone)]
struct PinInfo {
    /// The `.drl` name.
    name: String,
    /// The label as in Logisim (for the default appearance's box width).
    label: String,
    width: u32,
    output: bool,
    loc: Pt,
    facing: Facing,
}

/// A chip made from a circuit, as its callers see it.
struct ChipInfo {
    chip: String,
    pins: Vec<PinInfo>,
    /// Port offsets from the instance's location, one per pin.
    offsets: Vec<Pt>,
    facing: Facing,
}

const KEYWORDS: [&str; 9] = ["chip", "in", "out", "end", "wire", "delay", "with", "colour", "color"];
const BUILTINS: [&str; 25] = [
    "NOT", "BUF", "AND", "OR", "NAND", "NOR", "XOR", "XNOR", "MUX", "TRISTATE", "TRI", "OC", "PULLUP", "PULLDOWN",
    "DFF", "DFFSR", "REG", "LATCH", "RAM", "ROM", "CLOCK", "TERMINAL", "TTY", "I8080", "I8224",
];

fn sanitize(s: &str) -> String {
    let mut out: String = s
        .trim()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '_' { c } else { '_' })
        .collect();
    if out.starts_with(|c: char| c.is_ascii_digit()) {
        out.insert(0, 'P');
    }
    if KEYWORDS.iter().any(|k| k.eq_ignore_ascii_case(&out)) {
        out.push('_');
    }
    out
}

fn chip_name(circuit: &str) -> String {
    let mut n = sanitize(circuit).to_ascii_uppercase();
    if n.is_empty() {
        n = "CIRCUIT".into();
    }
    if BUILTINS.contains(&n.as_str()) || n == "I8228" || n == "MC6850" {
        n.push_str("_C");
    }
    n
}

/// Converts circuit `circuit` (default: the project's main circuit) of a
/// Logisim-evolution `.circ` file, with the subcircuits it uses, into
/// `.drl` chips.
///
/// # Errors
/// Malformed XML, an unknown circuit or component, or a circuit that
/// cannot be wired (two widths on one wire, a recursive subcircuit).
pub fn to_drl(xml: &str, circuit: Option<&str>) -> Result<Imported, String> {
    if xml.len() > MAX_XML_BYTES {
        return Err(format!("the file is larger than {MAX_XML_BYTES} bytes"));
    }
    let doc = Document::parse(xml).map_err(|e| format!("not a Logisim file: {e}"))?;
    let root = doc.root_element();
    if root.tag_name().name() != "project" {
        return Err("not a Logisim file: no <project>".into());
    }
    // Logisim 2.7 and older: classic appearances, gates with 5 inputs.
    let legacy = root.attribute("source").is_some_and(|s| {
        let mut it = s.split('.').map(|p| p.parse::<u32>().unwrap_or(0));
        let (a, b) = (it.next().unwrap_or(0), it.next().unwrap_or(0));
        a < 2 || (a == 2 && b <= 7)
    });
    let libs: HashMap<String, String> = elements(root, "lib")
        .filter_map(|l| Some((l.attribute("name")?.to_string(), l.attribute("desc")?.to_string())))
        .collect();
    let mut circuits = Vec::new();
    for c in elements(root, "circuit") {
        let name = c.attribute("name").ok_or("a <circuit> without a name")?.to_string();
        let mut comps = Vec::new();
        for e in elements(c, "comp") {
            let lib = match e.attribute("lib") {
                Some(id) => Some(
                    libs.get(id)
                        .cloned()
                        .ok_or_else(|| format!("circuit {name}: unknown library {id}"))?,
                ),
                None => None,
            };
            comps.push(Comp {
                lib,
                name: e.attribute("name").unwrap_or("").to_string(),
                loc: parse_pt(
                    e.attribute("loc")
                        .ok_or_else(|| format!("circuit {name}: a component without loc"))?,
                )?,
                attrs: attrs_of(e),
            });
        }
        if comps.len() > MAX_COMPONENTS {
            return Err(format!("circuit {name} has more than {MAX_COMPONENTS} components"));
        }
        let mut wires = Vec::new();
        for w in elements(c, "wire") {
            let a = parse_pt(w.attribute("from").ok_or("a wire without from")?)?;
            let b = parse_pt(w.attribute("to").ok_or("a wire without to")?)?;
            if a.0 != b.0 && a.1 != b.1 {
                return Err(format!(
                    "circuit {name}: wire {a:?}-{b:?} is not horizontal or vertical"
                ));
            }
            wires.push((a, b));
        }
        let mut appear = None;
        for a in elements(c, "appear") {
            appear = parse_appear(a)?.or(appear);
        }
        circuits.push(Circuit {
            name,
            attrs: attrs_of(c),
            comps,
            wires,
            appear,
        });
    }
    let main = elements(root, "main").find_map(|m| m.attribute("name"));
    let want = circuit.or(main);
    let top = match want {
        Some(n) => circuits.iter().position(|c| c.name == n).ok_or_else(|| {
            format!(
                "no circuit named {n}; the file has {}",
                circuits.iter().map(|c| c.name.as_str()).collect::<Vec<_>>().join(", ")
            )
        })?,
        None if circuits.is_empty() => return Err("the file has no circuits".into()),
        None => 0,
    };
    let mut conv = Converter {
        circuits: &circuits,
        legacy,
        done: HashMap::new(),
        order: Vec::new(),
        drl: String::new(),
        warnings: Vec::new(),
        visiting: Vec::new(),
        joins: BTreeSet::new(),
    };
    conv.convert(top)?;
    let top_chip = conv.done.get(&top).map(|c| c.chip.clone()).unwrap_or_default();
    // Wires with several drivers (three-state buses): a chip whose output
    // has one `wire` from each input, so that drivers that are off (z) do
    // not count.
    let mut drl = String::new();
    let mut chips = Vec::new();
    for k in &conv.joins {
        let name = format!("JOIN__{k}");
        if conv.order.contains(&name) {
            return Err(format!("a circuit makes the chip name {name}, which the import needs"));
        }
        let ins: Vec<String> = (0..*k).map(|i| format!("D{i}")).collect();
        let _ = writeln!(
            drl,
            "# {name}: {k} drivers on one wire.
chip {name}
  in  {}
  out Y",
            ins.join(", ")
        );
        for i in &ins {
            let _ = writeln!(drl, "  wire {i} -> Y");
        }
        drl.push_str(
            "end

",
        );
        chips.push(name);
    }
    drl.push_str(&conv.drl);
    chips.extend(conv.order);
    Ok(Imported {
        drl,
        top: top_chip,
        chips,
        warnings: conv.warnings,
    })
}

struct Converter<'a> {
    circuits: &'a [Circuit],
    legacy: bool,
    done: HashMap<usize, ChipInfo>,
    order: Vec<String>,
    drl: String,
    warnings: Vec<String>,
    visiting: Vec<usize>,
    /// Numbers of drivers of the wires with several.
    joins: BTreeSet<usize>,
}

/// What a placed component is, once its ports are known.
enum Kind {
    /// ports: output, inputs.
    Gate {
        op: &'static str,
        one_hot: bool,
        negate: Vec<bool>,
        open: bool,
    },
    /// ports: output, input.
    Unary {
        invert: bool,
    },
    /// ports: output, input, control.
    Tri {
        invert: bool,
    },
    PinIn(usize),
    PinOut(usize),
    Const(u64),
    Wiring,
    /// ports: combined, then one per end (width 0 when it has no bit).
    Splitter {
        ends: Vec<Option<usize>>,
    },
    /// ports: D, CLK, Q, QN, Reset, Preset.
    Dff {
        trigger: String,
    },
    /// ports: one per pin of the subcircuit.
    Sub(usize),
}

struct Placed {
    kind: Kind,
    ports: Vec<(Pt, u32)>,
}

struct Uf(Vec<usize>);

impl Uf {
    fn find(&mut self, mut a: usize) -> usize {
        while self.0[a] != a {
            self.0[a] = self.0[self.0[a]];
            a = self.0[a];
        }
        a
    }

    fn union(&mut self, a: usize, b: usize) {
        let (ra, rb) = (self.find(a), self.find(b));
        if ra != rb {
            self.0[rb] = ra;
        }
    }

    fn add(&mut self) -> usize {
        self.0.push(self.0.len());
        self.0.len() - 1
    }
}

fn gate_op(name: &str) -> Option<(&'static str, i32, bool)> {
    // (op, extra axis length, output negated)
    Some(match name {
        "AND Gate" => ("AND", 0, false),
        "OR Gate" => ("OR", 0, false),
        "NAND Gate" => ("NAND", 0, true),
        "NOR Gate" => ("NOR", 0, true),
        "XOR Gate" => ("XOR", 10, false),
        "XNOR Gate" => ("XNOR", 10, true),
        _ => return None,
    })
}

/// Logisim-evolution's `AbstractGate.getInputOffset`.
fn gate_input(size: i32, inputs: i32, index: i32, axis: i32, negated: bool, facing: Facing) -> Pt {
    let (skip_start, skip_dist, skip_lower_even) = if inputs <= 3 {
        if size < 40 {
            (-5, 10, 10)
        } else if size < 60 || inputs <= 2 {
            (-10, 20, 20)
        } else {
            (-15, 30, 30)
        }
    } else if inputs == 4 && size >= 60 {
        (-5, 20, 0)
    } else {
        (-5, 10, 10)
    };
    let dy = if inputs & 1 == 1 {
        skip_start * (inputs - 1) + skip_dist * index
    } else {
        let mut dy = skip_start * inputs + skip_dist * index;
        if index >= inputs / 2 {
            dy += skip_lower_even;
        }
        if inputs == 4 && size >= 60 {
            dy -= 10;
        }
        dy
    };
    let dx = axis + if negated { 10 } else { 0 };
    match facing {
        Facing::North => (dy, dx),
        Facing::South => (dy, -dx),
        Facing::West => (dx, dy),
        Facing::East => (-dx, dy),
    }
}

/// The ends of a splitter: (combined width, end offsets, bit -> end).
/// A splitter's combined width, the offsets of its ends, and the end of each bit.
type SplitterShape = (u32, Vec<Pt>, Vec<Option<usize>>);

fn splitter(c: &Comp) -> Result<SplitterShape, String> {
    let fanout = c.int("fanout", 2)?;
    let bits = c.int("incoming", 2)?;
    if !(1..=64).contains(&fanout) || !(1..=64).contains(&bits) {
        return Err(format!("splitter at {:?}: fanout {fanout}, width {bits}", c.loc));
    }
    let justify = match c.attr("appear").unwrap_or("left") {
        "center" | "legacy" => 0,
        "right" => 1,
        _ => -1,
    };
    let gap = 10 * c.int("spacing", 1)? as i32;
    let f = fanout as i32;
    let (dx0, dy0, ddx, ddy) = match c.facing(Facing::East)? {
        facing @ (Facing::North | Facing::South) => {
            let m = if facing == Facing::North { 1 } else { -1 };
            let dx0 = if justify == 0 {
                gap * ((f + 1) / 2 - 1)
            } else if m * justify < 0 {
                -10
            } else {
                10 + gap * (f - 1)
            };
            (dx0, -m * 20, -gap, 0)
        }
        facing => {
            let m = if facing == Facing::West { -1 } else { 1 };
            let dy0 = if justify == 0 {
                -gap * (f / 2)
            } else if m * justify > 0 {
                10
            } else {
                -(10 + gap * (f - 1))
            };
            (m * 20, dy0, 0, gap)
        }
    };
    let ends = (0..f).map(|i| (dx0 + i * ddx, dy0 + i * ddy)).collect();
    // Default: bits spread evenly over the ends, low bits to the first end.
    let mut map = vec![None; bits as usize];
    if fanout >= bits {
        for (i, m) in map.iter_mut().enumerate() {
            *m = Some(i);
        }
    } else {
        let per = bits / fanout;
        let mut extra = bits % fanout;
        let (mut end, mut left) = (0usize, 0i64);
        let mut first = true;
        for m in &mut map {
            if left == 0 {
                if !first {
                    end += 1;
                }
                first = false;
                left = per;
                if extra > 0 {
                    left += 1;
                    extra -= 1;
                }
            }
            *m = Some(end);
            left -= 1;
        }
    }
    for (i, m) in map.iter_mut().enumerate() {
        if let Some(v) = c.attr(&format!("bit{i}")) {
            *m = if v == "none" {
                None
            } else {
                let e = v
                    .parse::<usize>()
                    .ok()
                    .filter(|&e| e < fanout as usize)
                    .ok_or_else(|| format!("splitter at {:?}: bit{i}='{v}'", c.loc))?;
                Some(e)
            };
        }
    }
    Ok((bits as u32, ends, map))
}

impl Converter<'_> {
    fn is(c: &Comp, lib: &str) -> bool {
        c.lib.as_deref() == Some(lib)
    }

    fn pins_of(&self, ci: usize) -> Result<Vec<PinInfo>, String> {
        let c = &self.circuits[ci];
        let mut pins = Vec::new();
        for comp in c.comps.iter().filter(|x| Self::is(x, "#Wiring") && x.name == "Pin") {
            let output = comp.attr("type") == Some("output") || comp.attr("output") == Some("true");
            let label = comp.attr("label").unwrap_or("").to_string();
            let mut name = sanitize(&label);
            if name.is_empty() {
                let (x, y) = comp.loc;
                name = format!("{}_{x}_{y}", if output { "OUT" } else { "IN" }).replace('-', "M");
            }
            if name.contains("__") {
                name = name.replace("__", "_");
            }
            pins.push(PinInfo {
                name,
                label,
                width: comp.width()?,
                output,
                loc: comp.loc,
                facing: comp.facing(Facing::East)?,
            });
        }
        pins.sort_by_key(|p| (p.loc.1, p.loc.0));
        for (i, p) in pins.iter().enumerate() {
            if pins[..i].iter().any(|q| q.name.eq_ignore_ascii_case(&p.name)) {
                return Err(format!("circuit {}: two pins named {}", c.name, p.name));
            }
        }
        Ok(pins)
    }

    /// Where a subcircuit's pins sit on its box, from the instance's location.
    fn layout(&self, ci: usize, pins: &[PinInfo]) -> Result<(Vec<Pt>, Facing), String> {
        let c = &self.circuits[ci];
        let style = c
            .attrs
            .get("appearance")
            .map_or(if c.appear.is_some() { "custom" } else { "classic" }, String::as_str);
        match style {
            "custom" => {
                let a = c
                    .appear
                    .as_ref()
                    .ok_or_else(|| format!("circuit {}: custom appearance without <appear>", c.name))?;
                let offs = pins
                    .iter()
                    .map(|p| {
                        a.ports
                            .iter()
                            .find(|(pin, _)| *pin == p.loc)
                            .map(|(_, at)| (at.0 - a.anchor.0, at.1 - a.anchor.1))
                            .ok_or_else(|| format!("circuit {}: pin {} has no port in its appearance", c.name, p.name))
                    })
                    .collect::<Result<_, _>>()?;
                Ok((offs, a.facing))
            }
            "logisim_evolution" => Ok((
                evolution_layout(
                    &c.name,
                    c.attrs.get("circuitnamedboxfixedsize").is_some_and(|v| v == "true"),
                    pins,
                ),
                Facing::East,
            )),
            "classic" => Ok((classic_layout(pins), Facing::East)),
            other => Err(format!(
                "circuit {}: appearance '{other}' is not supported (use logisim_evolution, classic or custom)",
                c.name
            )),
        }
    }

    fn convert(&mut self, ci: usize) -> Result<(), String> {
        if self.done.contains_key(&ci) {
            return Ok(());
        }
        let c = &self.circuits[ci];
        if self.visiting.contains(&ci) {
            return Err(format!("circuit {} contains itself", c.name));
        }
        self.visiting.push(ci);
        // Subcircuits first.
        for comp in &c.comps {
            if comp.lib.is_none() {
                let sub = self
                    .circuits
                    .iter()
                    .position(|x| x.name == comp.name)
                    .ok_or_else(|| format!("circuit {}: unknown component {}", c.name, comp.name))?;
                self.convert(sub)?;
            }
        }
        self.visiting.pop();
        let pins = self.pins_of(ci)?;
        let text = self.chip(ci, &pins)?;
        let chip = chip_name(&c.name);
        if self.order.contains(&chip) {
            return Err(format!("two circuits make the chip name {chip}"));
        }
        self.drl.push_str(&text);
        self.order.push(chip.clone());
        let (offsets, facing) = self.layout(ci, &pins)?;
        self.done.insert(
            ci,
            ChipInfo {
                chip,
                pins,
                offsets,
                facing,
            },
        );
        Ok(())
    }

    fn place(&self, c: &Circuit, comp: &Comp, pins: &[PinInfo]) -> Result<Placed, String> {
        let here = |what: &str| format!("circuit {}: {what} at {:?}", c.name, comp.loc);
        let legacy = self.legacy;
        let flip_flop_classic = comp.attr("appearance").map_or(legacy, |a| a == "classic");
        let lib = comp.lib.as_deref();
        let p = |d: Pt, w: u32| (comp.at(d), w);
        Ok(match (lib, comp.name.as_str()) {
            (Some("#Gates"), name) if gate_op(name).is_some() => {
                let (op, bonus, neg_out) = gate_op(name).unwrap_or(("AND", 0, false));
                let w = comp.width()?;
                let inputs = comp.int("inputs", if legacy { 5 } else { 2 })?;
                if !(1..=64).contains(&inputs) {
                    return Err(here(&format!("{name} with {inputs} inputs")));
                }
                let size = comp.int("size", 50)? as i32;
                let facing = comp.facing(Facing::East)?;
                let axis = size + bonus + if neg_out { 10 } else { 0 };
                let negate: Vec<bool> = (0..inputs)
                    .map(|i| comp.attr(&format!("negate{i}")) == Some("true"))
                    .collect();
                let mut ports = vec![(comp.loc, w)];
                for (i, &n) in negate.iter().enumerate() {
                    ports.push(p(gate_input(size, inputs as i32, i as i32, axis, n, facing), w));
                }
                let open = match comp.attr("out").unwrap_or("01") {
                    "01" => false,
                    "0Z" => true,
                    other => return Err(here(&format!("{name} with output '{other}' (only 01 and 0Z)"))),
                };
                Kind::Gate {
                    op,
                    one_hot: comp.attr("xor").unwrap_or("1") == "1",
                    negate,
                    open,
                }
                .with(ports)
            }
            (Some("#Gates"), name @ ("NOT Gate" | "Buffer")) => {
                let w = comp.width()?;
                let facing = comp.facing(Facing::East)?;
                let back = if name == "Buffer" || comp.attr("size") == Some("20") {
                    20
                } else {
                    30
                };
                Kind::Unary {
                    invert: name == "NOT Gate",
                }
                .with(vec![(comp.loc, w), p(facing.reverse().translate(back, 0), w)])
            }
            (Some("#Gates"), name @ ("Controlled Buffer" | "Controlled Inverter")) => {
                let w = comp.width()?;
                let facing = comp.facing(Facing::East)?;
                let invert = name == "Controlled Inverter";
                let d = if invert && comp.attr("size") != Some("20") {
                    10
                } else {
                    0
                };
                let right = if comp.attr("control") == Some("left") { 10 } else { -10 };
                Kind::Tri { invert }.with(vec![
                    (comp.loc, w),
                    p(facing.reverse().translate(20 + d, 0), w),
                    p(facing.reverse().translate(10 + d, right), 1),
                ])
            }
            (Some("#Wiring"), "Pin") => {
                let k = pins.iter().position(|x| x.loc == comp.loc).ok_or_else(|| here("pin"))?;
                let w = pins[k].width;
                if pins[k].output {
                    Kind::PinOut(k)
                } else {
                    Kind::PinIn(k)
                }
                .with(vec![(comp.loc, w)])
            }
            (Some("#Wiring"), name @ ("Constant" | "Power" | "Ground")) => {
                let w = comp.width()?;
                let all = drl_core::mask(w);
                let v = match name {
                    "Power" => all,
                    "Ground" => 0,
                    _ => {
                        let s = comp.attr("value").unwrap_or("0x1");
                        (parse_int(s).ok_or_else(|| here(&format!("constant '{s}'")))? as u64) & all
                    }
                };
                Kind::Const(v).with(vec![(comp.loc, w)])
            }
            (Some("#Wiring"), "Tunnel") => Kind::Wiring.with(vec![(comp.loc, comp.width()?)]),
            (Some("#Wiring"), "Probe") | (Some("#Base"), _) => Kind::Wiring.with(Vec::new()),
            (Some("#Wiring"), "Splitter") => {
                let (bits, ends, map) = splitter(comp)?;
                let mut ports = vec![(comp.loc, bits)];
                for (e, d) in ends.iter().enumerate() {
                    let n = map.iter().filter(|m| **m == Some(e)).count() as u32;
                    ports.push(p(*d, n));
                }
                Kind::Splitter { ends: map }.with(ports)
            }
            (Some("#Memory"), "D Flip-Flop") => {
                let at: [Pt; 6] = if flip_flop_classic {
                    [(-40, 20), (-40, 0), (0, 0), (0, 20), (-10, 30), (-30, 30)]
                } else {
                    [(-10, 10), (-10, 50), (50, 10), (50, 50), (20, 60), (20, 0)]
                };
                Kind::Dff {
                    trigger: comp.attr("trigger").unwrap_or("rising").to_string(),
                }
                .with(at.iter().map(|&d| p(d, 1)).collect())
            }
            (None, sub) => {
                let si = self
                    .circuits
                    .iter()
                    .position(|x| x.name == sub)
                    .ok_or_else(|| here(sub))?;
                let info = self.done.get(&si).ok_or_else(|| here(sub))?;
                if comp.facing(info.facing)? != info.facing {
                    return Err(here(&format!(
                        "subcircuit {sub} turned to another facing (not supported)"
                    )));
                }
                let ports = info
                    .pins
                    .iter()
                    .zip(&info.offsets)
                    .map(|(pin, &d)| p(d, pin.width))
                    .collect();
                Kind::Sub(si).with(ports)
            }
            (lib, name) => {
                return Err(here(&format!(
                    "component '{name}' ({}) is not supported; the importer knows gates, buffers, controlled buffers, pins, splitters, tunnels, constants, power, ground, D flip-flops and subcircuits",
                    lib.unwrap_or("this file")
                )));
            }
        })
    }

    #[allow(clippy::too_many_lines)]
    fn chip(&mut self, ci: usize, pins: &[PinInfo]) -> Result<String, String> {
        let c = &self.circuits[ci];
        let placed: Vec<Placed> = c
            .comps
            .iter()
            .map(|comp| self.place(c, comp, pins))
            .collect::<Result<_, _>>()?;

        // Points and the wires between them.
        let mut ids: HashMap<Pt, usize> = HashMap::new();
        let mut uf = Uf(Vec::new());
        let mut id = |p: Pt, uf: &mut Uf| *ids.entry(p).or_insert_with(|| uf.add());
        let mut horizontal: HashMap<i32, Vec<(i32, i32, usize)>> = HashMap::new();
        let mut vertical: HashMap<i32, Vec<(i32, i32, usize)>> = HashMap::new();
        let mut wire_end = Vec::new();
        for &(a, b) in &c.wires {
            let (ia, ib) = (id(a, &mut uf), id(b, &mut uf));
            uf.union(ia, ib);
            wire_end.push(ia);
            if a.1 == b.1 {
                horizontal
                    .entry(a.1)
                    .or_default()
                    .push((a.0.min(b.0), a.0.max(b.0), ia));
            } else {
                vertical.entry(a.0).or_default().push((a.1.min(b.1), a.1.max(b.1), ia));
            }
        }
        let mut port_id = Vec::new();
        for pl in &placed {
            port_id.push(
                pl.ports
                    .iter()
                    .map(|&(p, w)| (w > 0).then(|| id(p, &mut uf)))
                    .collect::<Vec<_>>(),
            );
        }
        // An end (of a wire or a port) on the side of a wire joins it.
        let points: Vec<(Pt, usize)> = ids.iter().map(|(&p, &i)| (p, i)).collect();
        for &(p, i) in &points {
            for &(lo, hi, w) in horizontal.get(&p.1).into_iter().flatten() {
                if lo < p.0 && p.0 < hi {
                    uf.union(i, w);
                }
            }
            for &(lo, hi, w) in vertical.get(&p.0).into_iter().flatten() {
                if lo < p.1 && p.1 < hi {
                    uf.union(i, w);
                }
            }
        }
        // Tunnels with one label are one wire.
        let mut tunnels: HashMap<&str, usize> = HashMap::new();
        for (comp, ports) in c.comps.iter().zip(&port_id) {
            if Converter::is(comp, "#Wiring")
                && comp.name == "Tunnel"
                && let Some(Some(i)) = ports.first()
            {
                let label = comp.attr("label").unwrap_or("");
                match tunnels.get(label) {
                    Some(&j) => uf.union(*i, j),
                    None => {
                        tunnels.insert(label, *i);
                    }
                }
            }
        }
        // Widths, and how many things meet on each wire.
        let n = uf.0.len();
        let mut width = vec![0u32; n];
        let mut attached = vec![0usize; n];
        let mut where_ = vec![(0, 0); n];
        for (&p, &i) in &ids {
            let r = uf.find(i);
            where_[r] = p;
        }
        for &w in &wire_end {
            let r = uf.find(w);
            attached[r] += 1;
        }
        for (pl, ports) in placed.iter().zip(&port_id) {
            for (&(p, w), i) in pl.ports.iter().zip(ports) {
                let Some(i) = *i else { continue };
                let r = uf.find(i);
                attached[r] += 1;
                if width[r] == 0 {
                    width[r] = w;
                } else if width[r] != w {
                    return Err(format!("circuit {}: widths {} and {w} meet at {p:?}", c.name, width[r]));
                }
            }
        }
        // Bits: one node per bit of every wire with a width.
        let mut first_bit = vec![usize::MAX; n];
        let mut bits = Uf(Vec::new());
        for r in 0..n {
            if uf.0[r] == r && width[r] > 0 {
                first_bit[r] = bits.0.len();
                for _ in 0..width[r] {
                    bits.add();
                }
            }
        }
        let bit_of = |uf: &mut Uf, i: usize, b: usize| first_bit[uf.find(i)] + b;
        for (pl, ports) in placed.iter().zip(&port_id) {
            if let Kind::Splitter { ends } = &pl.kind {
                let Some(Some(comb)) = ports.first() else { continue };
                let mut next = vec![0usize; ports.len()];
                for (b, e) in ends.iter().enumerate() {
                    let Some(e) = *e else { continue };
                    if let Some(Some(end)) = ports.get(e + 1) {
                        let x = bit_of(&mut uf, *comb, b);
                        let y = bit_of(&mut uf, *end, next[e]);
                        bits.union(x, y);
                    }
                    next[e] += 1;
                }
            }
        }

        // Drivers of each bit.
        let mut drivers: BTreeMap<usize, Vec<String>> = BTreeMap::new();
        let connected = |uf: &mut Uf, i: Option<usize>| i.is_some_and(|i| attached[uf.find(i)] > 1);
        let mut drive = |uf: &mut Uf, bits: &mut Uf, i: Option<usize>, w: u32, f: &dyn Fn(u32) -> String| {
            if let Some(i) = i {
                for b in 0..w {
                    let r = bits.find(bit_of(uf, i, b as usize));
                    drivers.entry(r).or_default().push(f(b));
                }
            }
        };
        let slice = |base: &str, w: u32, b: u32| {
            if w == 1 {
                base.to_string()
            } else {
                format!("{base}[{b}]")
            }
        };
        let mut body = String::new();
        let mut active = vec![false; placed.len()];
        for (k, (pl, ports)) in placed.iter().zip(&port_id).enumerate() {
            let u = format!("u__{k}");
            let w0 = pl.ports.first().map_or(1, |p| p.1);
            match &pl.kind {
                Kind::Gate { .. } | Kind::Unary { .. } | Kind::Tri { .. } => {
                    let used = ports[1..]
                        .iter()
                        .enumerate()
                        .any(|(j, &i)| connected(&mut uf, i) && !(matches!(pl.kind, Kind::Tri { .. }) && j == 1));
                    if used {
                        active[k] = true;
                        drive(&mut uf, &mut bits, ports[0], w0, &|b| slice(&u, w0, b));
                    }
                }
                Kind::PinIn(p) => {
                    let name = pins[*p].name.clone();
                    drive(&mut uf, &mut bits, ports[0], w0, &|b| slice(&name, w0, b));
                }
                Kind::Const(v) => {
                    let v = *v;
                    drive(&mut uf, &mut bits, ports[0], w0, &|b| format!("{}:1", (v >> b) & 1));
                }
                Kind::Dff { .. } => {
                    active[k] = true;
                    let latch = matches!(&pl.kind, Kind::Dff { trigger } if trigger == "high" || trigger == "low");
                    let (q, qn) = if latch {
                        (u.clone(), format!("NOT({u})"))
                    } else {
                        (format!("{u}.Q"), format!("{u}.QN"))
                    };
                    drive(&mut uf, &mut bits, ports[2], 1, &|_| q.clone());
                    drive(&mut uf, &mut bits, ports[3], 1, &|_| qn.clone());
                }
                Kind::Sub(si) => {
                    active[k] = true;
                    let info = &self.done[si];
                    for (j, pin) in info.pins.iter().enumerate().filter(|(_, p)| p.output) {
                        let base = if pin.width == 1 {
                            format!("{u}.{}", pin.name)
                        } else {
                            let t = format!("t__{k}_{j}");
                            let _ = writeln!(body, "  {t} = {u}.{}", pin.name);
                            t
                        };
                        drive(&mut uf, &mut bits, ports[j], pin.width, &|b| slice(&base, pin.width, b));
                    }
                }
                Kind::PinOut(_) | Kind::Wiring | Kind::Splitter { .. } => {}
            }
        }

        // Names of the bits; a bit nothing drives reads 0.
        let mut names: HashMap<usize, String> = HashMap::new();
        let mut nets = String::new();
        for (r, ds) in &drivers {
            let b = format!("b__{r}");
            if let [d] = ds.as_slice() {
                let _ = writeln!(nets, "  {b} = {d}");
            } else {
                self.joins.insert(ds.len());
                let _ = writeln!(nets, "  {b} = JOIN__{}({})", ds.len(), ds.join(", "));
            }
            names.insert(*r, b);
        }
        let mut undriven = Vec::new();
        let mut read = |uf: &mut Uf, i: Option<usize>, w: u32| -> String {
            let Some(i) = i else {
                return format!("0:{w}");
            };
            let root = uf.find(i);
            let parts: Vec<String> = (0..w)
                .rev()
                .map(|b| {
                    let r = bits.find(first_bit[root] + b as usize);
                    names.get(&r).cloned().unwrap_or_else(|| {
                        if attached[root] > 1 {
                            undriven.push(where_[root]);
                        }
                        "0:1".to_string()
                    })
                })
                .collect();
            if w == 1 {
                parts.concat()
            } else if parts.iter().all(|p| p == "0:1") {
                format!("0:{w}")
            } else {
                format!("{{{}}}", parts.join(", "))
            }
        };

        for (k, (pl, ports)) in placed.iter().zip(&port_id).enumerate() {
            let u = format!("u__{k}");
            match &pl.kind {
                Kind::Gate {
                    op,
                    one_hot,
                    negate,
                    open,
                } if active[k] => {
                    let w = pl.ports[0].1;
                    let mut ins: Vec<String> = Vec::new();
                    for (&i, &n) in ports[1..].iter().zip(negate) {
                        if connected(&mut uf, i) {
                            let x = read(&mut uf, i, w);
                            ins.push(if n { format!("NOT({x})") } else { x });
                        }
                    }
                    if ins.len() > 26 {
                        return Err(format!(
                            "circuit {}: a gate with {} inputs (at most 26)",
                            c.name,
                            ins.len()
                        ));
                    }
                    let inverted = matches!(*op, "NAND" | "NOR" | "XNOR");
                    let e = if ins.len() == 1 {
                        format!("{}({})", if inverted { "NOT" } else { "BUF" }, ins[0])
                    } else if matches!(*op, "XOR" | "XNOR") && ins.len() > 2 {
                        let x = if *one_hot {
                            let terms: Vec<String> = (0..ins.len())
                                .map(|a| {
                                    let fs: Vec<String> = ins
                                        .iter()
                                        .enumerate()
                                        .map(|(b, x)| if a == b { x.clone() } else { format!("NOT({x})") })
                                        .collect();
                                    format!("AND({})", fs.join(", "))
                                })
                                .collect();
                            format!("OR({})", terms.join(", "))
                        } else {
                            format!("XOR({})", ins.join(", "))
                        };
                        if *op == "XNOR" { format!("NOT({x})") } else { x }
                    } else {
                        format!("{op}({})", ins.join(", "))
                    };
                    let e = if *open { format!("OC({e})") } else { e };
                    let _ = writeln!(body, "  {u} = {e}");
                }
                Kind::Unary { invert } if active[k] => {
                    let x = read(&mut uf, ports[1], pl.ports[1].1);
                    let _ = writeln!(body, "  {u} = {}({x})", if *invert { "NOT" } else { "BUF" });
                }
                Kind::Tri { invert } if active[k] => {
                    let x = read(&mut uf, ports[1], pl.ports[1].1);
                    let x = if *invert { format!("NOT({x})") } else { x };
                    let en = read(&mut uf, ports[2], 1);
                    let _ = writeln!(body, "  {u} = TRI({x}, {en})");
                }
                Kind::Dff { trigger } => {
                    let d = read(&mut uf, ports[0], 1);
                    let clk = read(&mut uf, ports[1], 1);
                    let set_reset = [ports[4], ports[5]].iter().any(|&i| connected(&mut uf, i));
                    match trigger.as_str() {
                        "rising" | "falling" => {
                            let clk = if trigger == "falling" {
                                format!("NOT({clk})")
                            } else {
                                clk
                            };
                            let low = |uf: &mut Uf, read: &mut dyn FnMut(&mut Uf, Option<usize>, u32) -> String, i| {
                                if connected(uf, i) {
                                    format!("NOT({})", read(uf, i, 1))
                                } else {
                                    "1".to_string()
                                }
                            };
                            let clr = low(&mut uf, &mut read, ports[4]);
                            let pre = low(&mut uf, &mut read, ports[5]);
                            let _ = writeln!(body, "  {u} = DFFSR({d}, {clk}, {pre}, {clr})");
                        }
                        "high" | "low" if !set_reset => {
                            let en = if trigger == "low" { format!("NOT({clk})") } else { clk };
                            let _ = writeln!(body, "  {u} = LATCH({d}, {en})");
                        }
                        other => {
                            return Err(format!(
                                "circuit {}: D flip-flop at {:?}: trigger '{other}' with reset or preset is not supported",
                                c.name, c.comps[k].loc
                            ));
                        }
                    }
                }
                Kind::Sub(si) => {
                    let info = &self.done[si];
                    let args: Vec<String> = info
                        .pins
                        .iter()
                        .enumerate()
                        .filter(|(_, p)| !p.output)
                        .map(|(j, p)| read(&mut uf, ports[j], p.width))
                        .collect();
                    let call = format!("{}({})", info.chip, args.join(", "));
                    if info.pins.iter().any(|p| p.output) {
                        let _ = writeln!(body, "  {u} = {call}");
                    } else {
                        let _ = writeln!(body, "  {call}");
                    }
                }
                _ => {}
            }
        }
        let mut outs = String::new();
        for (pl, ports) in placed.iter().zip(&port_id) {
            if let Kind::PinOut(p) = pl.kind {
                let x = read(&mut uf, ports[0], pins[p].width);
                let _ = writeln!(outs, "  {} = {x}", pins[p].name);
            }
        }
        undriven.sort_unstable();
        undriven.dedup();
        for p in undriven {
            self.warnings.push(format!(
                "circuit {}: nothing drives the wire at {p:?}; it reads 0",
                c.name
            ));
        }

        let chip = chip_name(&c.name);
        let decl = |p: &PinInfo| {
            if p.width == 1 {
                p.name.clone()
            } else {
                format!("{}:{}", p.name, p.width)
            }
        };
        let ins: Vec<String> = pins.iter().filter(|p| !p.output).map(decl).collect();
        let outs_decl: Vec<String> = pins.iter().filter(|p| p.output).map(decl).collect();
        let mut s = String::new();
        let _ = writeln!(s, "# {chip}: imported from the Logisim circuit '{}'.", c.name);
        let _ = writeln!(s, "chip {chip}");
        if !ins.is_empty() {
            let _ = writeln!(s, "  in  {}", ins.join(", "));
        }
        if !outs_decl.is_empty() {
            let _ = writeln!(s, "  out {}", outs_decl.join(", "));
        }
        s.push_str(&body);
        s.push_str(&nets);
        s.push_str(&outs);
        s.push_str("end\n\n");
        Ok(s)
    }
}

impl Kind {
    fn with(self, ports: Vec<(Pt, u32)>) -> Placed {
        Placed { kind: self, ports }
    }
}

/// `DefaultEvolutionAppearance`: inputs on the left, outputs on the right,
/// 20 apart, the anchor at the first output (or the first input).
fn evolution_layout(circuit: &str, fixed: bool, pins: &[PinInfo]) -> Vec<Pt> {
    let char_w = 8;
    let label_w = |p: &PinInfo| p.label.chars().count() as i32 * char_w;
    let max_l = pins.iter().filter(|p| !p.output).map(label_w).max().unwrap_or(0);
    let max_r = pins.iter().filter(|p| p.output).map(label_w).max().unwrap_or(0);
    let title = circuit.chars().count() as i32 * char_w;
    let text = if fixed {
        25 * char_w
    } else {
        (max_l + max_r + 35).max(title + 15)
    };
    let width = (text / 10) * 10 + 20;
    let any_east = pins.iter().any(|p| p.output);
    let ax = if any_east { width } else { 0 };
    let mut out = vec![(0, 0); pins.len()];
    for side in [false, true] {
        // `pins` is already sorted top to bottom, left to right.
        for (i, (k, _)) in pins.iter().enumerate().filter(|(_, p)| p.output == side).enumerate() {
            let x = if side { width } else { 0 };
            out[k] = (x - ax, 20 * i as i32);
        }
    }
    out
}

/// `DefaultClassicAppearance`: each pin on the side it faces away from,
/// 10 apart.
fn classic_layout(pins: &[PinInfo]) -> Vec<Pt> {
    let edge = |p: &PinInfo| p.facing.reverse();
    let mut sides: HashMap<Facing, Vec<usize>> = HashMap::new();
    for (k, p) in pins.iter().enumerate() {
        sides.entry(edge(p)).or_default().push(k);
    }
    for (f, list) in &mut sides {
        if matches!(f, Facing::North | Facing::South) {
            list.sort_by_key(|&k| (pins[k].loc.0, pins[k].loc.1));
        } else {
            list.sort_by_key(|&k| (pins[k].loc.1, pins[k].loc.0));
        }
    }
    let count = |f| sides.get(&f).map_or(0, Vec::len) as i32;
    let (nn, ns, ne, nw) = (
        count(Facing::North),
        count(Facing::South),
        count(Facing::East),
        count(Facing::West),
    );
    let max_vert = nn.max(ns);
    let max_horz = ne.max(nw);
    let offset = |facing: i32, opposite: i32, others: i32| {
        let this = facing.max(opposite);
        let base = match this {
            0 | 1 => {
                if others == 0 {
                    15
                } else {
                    10
                }
            }
            2 => 10,
            _ => {
                if others == 0 {
                    5
                } else {
                    10
                }
            }
        };
        base + 10 * ((this - facing) / 2)
    };
    let dim = |this: i32, others: i32| {
        if this < 3 {
            30
        } else if others == 0 {
            10 * this
        } else {
            10 * this + 10
        }
    };
    let (on, os, oe, ow) = (
        offset(nn, ns, max_horz),
        offset(ns, nn, max_horz),
        offset(ne, nw, max_vert),
        offset(nw, ne, max_vert),
    );
    let width = dim(max_vert, max_horz);
    let height = dim(max_horz, max_vert);
    let (ax, ay) = if ne > 0 {
        (width, oe)
    } else if nn > 0 {
        (on, 0)
    } else if nw > 0 {
        (0, ow)
    } else if ns > 0 {
        (os, height)
    } else {
        (0, 0)
    };
    let mut out = vec![(0, 0); pins.len()];
    for (f, list) in &sides {
        for (i, &k) in list.iter().enumerate() {
            let i = i as i32 * 10;
            let (x, y) = match f {
                Facing::West => (0, ow + i),
                Facing::East => (width, oe + i),
                Facing::North => (on + i, 0),
                Facing::South => (os + i, height),
            };
            out[k] = (x - ax, y - ay);
        }
    }
    out
}
