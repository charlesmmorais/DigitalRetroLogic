//! The catalog of physical ICs (`library/ic74.txt`): package, pinout, the
//! logic chip of `library/ttl74.drl` each one is, and the gates inside it.

/// The default catalog.
pub const IC74: &str = include_str!("../../../library/ic74.txt");

/// How a part's outputs drive.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outputs {
    /// Totem pole: always drives 0 or 1.
    Totem,
    /// Three-state: drives or lets go.
    Tristate,
    /// Open collector: drives 0 or lets go.
    OpenCollector,
}

/// One gate inside a package: its pins.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unit {
    /// Input pin names, in the order the gate's inputs come.
    pub ins: Vec<String>,
    /// Output pin names.
    pub outs: Vec<String>,
    /// Pins of this unit tied to 0 or 1 when it is used.
    pub ties: Vec<(String, bool)>,
}

/// The gates of one kind inside a package.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Slot {
    /// `NAND2`, `NOT`, `DFF`, `MUX`...
    pub kind: String,
    /// Pins common to all units (`sel=S`): role and pin.
    pub shared: Vec<(String, String)>,
    /// The units.
    pub units: Vec<Unit>,
    /// Pins tied for the whole package when the slot is used.
    pub ties: Vec<(String, bool)>,
}

/// A physical part.
#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    /// Number with `xx` for the family: `74xx00`.
    pub number: String,
    /// `DIP14`, `DIP16`, `DIP20`...
    pub package: String,
    /// The chip of `ttl74.drl` that is its logic (`SN74LS00`).
    pub logic: String,
    /// What it is.
    pub description: String,
    /// Pin number and the logic pin names on it (several joined by `+`
    /// for a pin that is both an input and an output); `GND`, `VCC`, `NC`.
    pub pins: Vec<(u32, Vec<String>)>,
    /// Output kind.
    pub outputs: Outputs,
    /// Gate slots, for packing loose gates.
    pub slots: Vec<Slot>,
    /// The families it is made in (`LS`, `HC`, `HCT`); all three unless
    /// a `families` line says otherwise.
    pub families: Vec<String>,
    /// Output currents that differ from the family's (bus drivers): family,
    /// IOL and IOH in mA.
    pub drive: Vec<(String, f32, f32)>,
    /// Where its data sheet is.
    pub datasheet: Option<String>,
}

impl Part {
    /// The number in a family: `74LS00`.
    pub fn number_in(&self, family: &str) -> String {
        self.number.replacen("xx", family, 1)
    }

    /// Whether it is made in `family`.
    pub fn made_in(&self, family: &str) -> bool {
        self.families.iter().any(|f| f.eq_ignore_ascii_case(family))
    }

    /// Its output currents in `family` (IOL, IOH in mA), when they differ
    /// from the family's.
    pub fn drive_in(&self, family: &str) -> Option<(f32, f32)> {
        self.drive
            .iter()
            .find(|d| d.0.eq_ignore_ascii_case(family))
            .map(|d| (d.1, d.2))
    }

    /// Number of pins.
    pub fn pin_count(&self) -> u32 {
        self.pins.iter().map(|p| p.0).max().unwrap_or(0)
    }

    /// The pin with logic name `name`.
    pub fn pin_of(&self, name: &str) -> Option<u32> {
        self.pins
            .iter()
            .find(|(_, n)| n.iter().any(|x| x == name))
            .map(|(p, _)| *p)
    }
}

/// The catalog.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Catalog {
    /// Parts, in file order.
    pub parts: Vec<Part>,
}

fn tie(s: &str) -> Result<(String, bool), String> {
    let (p, v) = s.split_once('=').ok_or_else(|| format!("bad tie '{s}'"))?;
    let v = match v {
        "0" => false,
        "1" => true,
        _ => return Err(format!("bad tie '{s}': use 0 or 1")),
    };
    Ok((p.to_string(), v))
}

impl Catalog {
    /// Parses a catalog text.
    ///
    /// # Errors
    /// A malformed line, with its number.
    pub fn parse(text: &str) -> Result<Catalog, String> {
        let mut parts: Vec<Part> = Vec::new();
        for (no, raw) in text.lines().enumerate() {
            let line = raw.split('#').next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            let err = |m: &str| format!("ic catalog line {}: {m}", no + 1);
            let (word, rest) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
            let rest = rest.trim();
            match word {
                "part" => {
                    let (head, desc) = rest.split_once('"').unwrap_or((rest, ""));
                    let f: Vec<&str> = head.split_whitespace().collect();
                    let [number, package, logic] = f[..] else {
                        return Err(err("part <number> <package> <logic chip> \"<description>\""));
                    };
                    parts.push(Part {
                        number: number.to_string(),
                        package: package.to_string(),
                        logic: logic.to_string(),
                        description: desc.trim_end_matches('"').to_string(),
                        pins: Vec::new(),
                        outputs: Outputs::Totem,
                        slots: Vec::new(),
                        families: ["LS", "HC", "HCT"].map(String::from).to_vec(),
                        drive: Vec::new(),
                        datasheet: None,
                    });
                }
                "pins" => {
                    let p = parts.last_mut().ok_or_else(|| err("pins before a part"))?;
                    for t in rest.split_whitespace() {
                        let (n, names) = t.split_once(':').ok_or_else(|| err(&format!("bad pin '{t}'")))?;
                        let n: u32 = n.parse().map_err(|_| err(&format!("bad pin number '{t}'")))?;
                        p.pins.push((n, names.split('+').map(str::to_string).collect()));
                    }
                }
                "families" => {
                    let p = parts.last_mut().ok_or_else(|| err("families before a part"))?;
                    p.families = rest.split_whitespace().map(str::to_ascii_uppercase).collect();
                }
                "drive" => {
                    let p = parts.last_mut().ok_or_else(|| err("drive before a part"))?;
                    let usage = "drive <family> iol=<mA> ioh=<mA>";
                    let f: Vec<&str> = rest.split_whitespace().collect();
                    let [fam, iol, ioh] = f[..] else {
                        return Err(err(usage));
                    };
                    let num = |t: &str, k: &str| {
                        t.strip_prefix(k)
                            .and_then(|v| v.parse::<f32>().ok())
                            .ok_or_else(|| err(usage))
                    };
                    p.drive
                        .push((fam.to_ascii_uppercase(), num(iol, "iol=")?, num(ioh, "ioh=")?));
                }
                "datasheet" => {
                    let p = parts.last_mut().ok_or_else(|| err("datasheet before a part"))?;
                    p.datasheet = Some(rest.to_string());
                }
                "outputs" => {
                    let p = parts.last_mut().ok_or_else(|| err("outputs before a part"))?;
                    p.outputs = match rest {
                        "tristate" => Outputs::Tristate,
                        "oc" => Outputs::OpenCollector,
                        "totem" => Outputs::Totem,
                        _ => return Err(err("outputs tristate | oc | totem")),
                    };
                }
                "slot" => {
                    let p = parts.last_mut().ok_or_else(|| err("slot before a part"))?;
                    let mut toks = rest.split_whitespace();
                    let kind = toks.next().ok_or_else(|| err("slot without a kind"))?.to_string();
                    let mut slot = Slot {
                        kind,
                        shared: Vec::new(),
                        units: Vec::new(),
                        ties: Vec::new(),
                    };
                    let mut expect = "";
                    for t in toks {
                        match (expect, t) {
                            (_, "shared") => expect = "shared",
                            (_, "tie") => expect = "tie",
                            ("shared", t) => {
                                for s in t.split(',') {
                                    let (r, pin) =
                                        s.split_once('=').ok_or_else(|| err(&format!("bad shared '{s}'")))?;
                                    slot.shared.push((r.to_string(), pin.to_string()));
                                }
                                expect = "";
                            }
                            ("tie", t) => {
                                for s in t.split(',') {
                                    slot.ties.push(tie(s).map_err(|e| err(&e))?);
                                }
                            }
                            (_, t) => {
                                let (gate, ties) = t.split_once('|').unwrap_or((t, ""));
                                let (i, o) = gate.split_once('>').ok_or_else(|| err(&format!("bad unit '{t}'")))?;
                                let ties = ties
                                    .split(',')
                                    .filter(|s| !s.is_empty())
                                    .map(tie)
                                    .collect::<Result<_, _>>()
                                    .map_err(|e| err(&e))?;
                                slot.units.push(Unit {
                                    ins: i.split(',').map(str::to_string).collect(),
                                    outs: o.split(',').map(str::to_string).collect(),
                                    ties,
                                });
                            }
                        }
                    }
                    p.slots.push(slot);
                }
                other => return Err(err(&format!("unknown line '{other}'"))),
            }
        }
        // Every slot pin must be a pin of its part.
        for p in &parts {
            for s in &p.slots {
                let names = s
                    .units
                    .iter()
                    .flat_map(|u| u.ins.iter().chain(&u.outs).chain(u.ties.iter().map(|t| &t.0)))
                    .chain(s.shared.iter().map(|x| &x.1))
                    .chain(s.ties.iter().map(|t| &t.0));
                for n in names {
                    if p.pin_of(n).is_none() {
                        return Err(format!("{}: slot pin {n} is not a pin of the part", p.number));
                    }
                }
            }
        }
        Ok(Catalog { parts })
    }

    /// The built-in catalog.
    ///
    /// # Errors
    /// Never for the shipped file (tested).
    pub fn builtin() -> Result<Catalog, String> {
        Catalog::parse(IC74)
    }

    /// The part whose logic is chip `logic`.
    pub fn by_logic(&self, logic: &str) -> Option<&Part> {
        self.parts.iter().find(|p| p.logic.eq_ignore_ascii_case(logic))
    }

    /// The first part with a slot of `kind`.
    pub fn with_slot(&self, kind: &str) -> Option<(&Part, &Slot)> {
        self.parts
            .iter()
            .find_map(|p| p.slots.iter().find(|s| s.kind == kind).map(|s| (p, s)))
    }

    /// The part with this number (`74xx00`, or in a family: `74LS00`).
    pub fn by_number(&self, number: &str) -> Option<&Part> {
        self.parts.iter().find(|p| {
            p.number.eq_ignore_ascii_case(number)
                || ["LS", "HC", "HCT"]
                    .iter()
                    .any(|f| p.number_in(f).eq_ignore_ascii_case(number))
        })
    }
}
