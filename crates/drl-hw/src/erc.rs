//! Electrical rule checks on a board: wires nothing drives, outputs that
//! fight, open collectors without a pull-up, too many loads on an output,
//! and families whose levels do not meet (an LS output into an HC input).

use std::collections::{BTreeMap, HashSet};

use crate::catalog::{Catalog, Outputs};
use crate::flat::{Bit, GND, VCC};
use crate::pack::{Board, CompKind, Family};

/// Data sheet figures of a family at 5 V (typical worst case at 25 °C):
/// volts and milliamps.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Electrical {
    /// Highest low output voltage.
    pub vol: f32,
    /// Lowest high output voltage.
    pub voh: f32,
    /// Highest input voltage read as low.
    pub vil: f32,
    /// Lowest input voltage read as high.
    pub vih: f32,
    /// Current a low output sinks.
    pub iol: f32,
    /// Current a high output sources.
    pub ioh: f32,
    /// Current an input draws when low.
    pub iil: f32,
    /// Current an input draws when high.
    pub iih: f32,
    /// Its inputs are CMOS (they must not float).
    pub cmos: bool,
}

/// The figures of a family.
pub fn electrical(f: Family) -> Electrical {
    match f {
        Family::Ls => Electrical {
            vol: 0.5,
            voh: 2.7,
            vil: 0.8,
            vih: 2.0,
            iol: 8.0,
            ioh: 0.4,
            iil: 0.4,
            iih: 0.02,
            cmos: false,
        },
        Family::Hc => Electrical {
            vol: 0.33,
            voh: 3.84,
            vil: 1.35,
            vih: 3.15,
            iol: 4.0,
            ioh: 4.0,
            iil: 0.001,
            iih: 0.001,
            cmos: true,
        },
        Family::Hct => Electrical {
            vol: 0.33,
            voh: 3.84,
            vil: 0.8,
            vih: 2.0,
            iol: 4.0,
            ioh: 4.0,
            iil: 0.001,
            iih: 0.001,
            cmos: true,
        },
    }
}

/// How bad a finding is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    /// The board will misbehave.
    Error,
    /// Works, but against good practice.
    Warning,
}

/// One problem found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Finding {
    /// How bad.
    pub severity: Severity,
    /// The wire.
    pub net: String,
    /// What is wrong.
    pub message: String,
}

/// The direction of each logic pin of a part: (inputs, outputs).
pub type PinDirections = BTreeMap<String, (HashSet<String>, HashSet<String>)>;

/// An output on a wire: where, its kind, its family, its own IOL/IOH.
type Driver = (String, Outputs, Option<Family>, Option<(f32, f32)>);

#[derive(Default)]
struct Net {
    drivers: Vec<Driver>,
    loads: Vec<(String, Family)>,
    pulls: usize,
    external: bool,
}

/// Checks a board.
pub fn check(board: &Board, catalog: &Catalog, dirs: &PinDirections) -> Vec<Finding> {
    let mut nets: BTreeMap<Bit, Net> = BTreeMap::new();
    for c in &board.comps {
        for (no, name, wire) in &c.pins {
            let Some(w) = *wire else { continue };
            if w == GND || w == VCC {
                continue;
            }
            let at = format!("{}.{no}", c.reference);
            let n = nets.entry(w).or_default();
            match &c.kind {
                CompKind::Ic { part, family } => {
                    let pt = catalog.by_number(part);
                    let outs_kind = pt.map_or(Outputs::Totem, |p| p.outputs);
                    let drive = pt.and_then(|p| p.drive_in(family.code()));
                    let (ins, outs) = dirs.get(part).cloned().unwrap_or_default();
                    let names: Vec<&str> = name.split('+').collect();
                    let is_out = names.iter().any(|x| outs.contains(*x));
                    let is_in = names.iter().any(|x| ins.contains(*x));
                    if is_out {
                        n.drivers.push((at.clone(), outs_kind, Some(*family), drive));
                    }
                    if is_in {
                        n.loads.push((at, *family));
                    }
                }
                CompKind::Resistor => n.pulls += 1,
                CompKind::Oscillator => n.drivers.push((at, Outputs::Totem, Some(Family::Hct), None)),
                CompKind::Connector => {
                    if board.flat.inputs.iter().any(|(nm, _)| nm == name) {
                        n.external = true;
                    }
                }
                CompKind::Capacitor => {}
            }
        }
    }
    for &b in &board.flat.off_board {
        if let Some(n) = nets.get_mut(&board.flat.find(b)) {
            n.external = true;
        }
    }
    let mut out = Vec::new();
    for c in &board.comps {
        if let CompKind::Ic { part, family } = &c.kind
            && let Some(p) = catalog.by_number(part)
            && !p.made_in(family.code())
        {
            out.push(Finding {
                severity: Severity::Error,
                net: c.reference.clone(),
                message: format!(
                    "{} is not made; {} comes in {}",
                    c.value,
                    p.number,
                    p.families.join(", ")
                ),
            });
        }
    }
    for (w, n) in &nets {
        let name = board.flat.name(*w);
        let mut find = |severity, message: String| {
            out.push(Finding {
                severity,
                net: name.clone(),
                message,
            });
        };
        if n.drivers.is_empty() && !n.external {
            if n.pulls == 0 && !n.loads.is_empty() {
                let cmos: Vec<&str> = n
                    .loads
                    .iter()
                    .filter(|(_, f)| electrical(*f).cmos)
                    .map(|(a, _)| a.as_str())
                    .collect();
                if cmos.is_empty() {
                    find(
                        Severity::Warning,
                        format!(
                            "nothing drives it; TTL inputs {} float high (tie them to VCC through a resistor)",
                            list(n.loads.iter().map(|l| l.0.as_str()))
                        ),
                    );
                } else {
                    find(
                        Severity::Error,
                        format!(
                            "nothing drives it; CMOS inputs {} must not float",
                            list(cmos.into_iter())
                        ),
                    );
                }
            }
            continue;
        }
        let totem: Vec<&str> = n
            .drivers
            .iter()
            .filter(|d| d.1 == Outputs::Totem)
            .map(|d| d.0.as_str())
            .collect();
        if totem.len() > 1 || (totem.len() == 1 && n.drivers.len() > 1) {
            find(
                Severity::Error,
                format!(
                    "outputs {} drive it together; totem-pole outputs must not share a wire",
                    list(n.drivers.iter().map(|d| d.0.as_str()))
                ),
            );
        }
        if n.drivers.iter().any(|d| d.1 == Outputs::OpenCollector) && n.pulls == 0 {
            find(Severity::Error, "open-collector outputs need a pull-up resistor".into());
        }
        // Fan-out and levels against the weakest driver.
        for (at, kind, fam, drive) in &n.drivers {
            let Some(fam) = fam else { continue };
            let mut d = electrical(*fam);
            if let Some((iol, ioh)) = drive {
                d.iol = *iol;
                d.ioh = *ioh;
            }
            let il: f32 = n.loads.iter().map(|(_, f)| electrical(*f).iil).sum();
            let ih: f32 = n.loads.iter().map(|(_, f)| electrical(*f).iih).sum();
            if il > d.iol + 1e-6 {
                find(
                    Severity::Error,
                    format!(
                        "{at} ({}) sinks {:.1} mA at most; its {} loads draw {:.1} mA when low",
                        fam.code(),
                        d.iol,
                        n.loads.len(),
                        il
                    ),
                );
            }
            if *kind == Outputs::Totem && ih > d.ioh + 1e-6 {
                find(
                    Severity::Error,
                    format!(
                        "{at} ({}) sources {:.2} mA at most; its loads draw {:.2} mA when high",
                        fam.code(),
                        d.ioh,
                        ih
                    ),
                );
            }
            for (la, lf) in &n.loads {
                let l = electrical(*lf);
                if *kind != Outputs::OpenCollector && d.voh < l.vih {
                    find(
                        Severity::Error,
                        format!(
                            "{at} ({}) gives {:.2} V for a 1; {la} ({}) needs {:.2} V: use HCT, or a pull-up",
                            fam.code(),
                            d.voh,
                            lf.code(),
                            l.vih
                        ),
                    );
                }
                if d.vol > l.vil {
                    find(
                        Severity::Error,
                        format!(
                            "{at} ({}) gives {:.2} V for a 0; {la} ({}) reads up to {:.2} V as 0",
                            fam.code(),
                            d.vol,
                            lf.code(),
                            l.vil
                        ),
                    );
                }
            }
        }
    }
    out.sort_by(|a, b| a.severity.cmp(&b.severity).then(a.net.cmp(&b.net)));
    out
}

fn list<'a>(v: impl Iterator<Item = &'a str>) -> String {
    let v: Vec<&str> = v.collect();
    if v.len() > 6 {
        format!("{} and {} more", v[..6].join(", "), v.len() - 6)
    } else {
        v.join(", ")
    }
}
