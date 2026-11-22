//! Chip definitions: the design hierarchy before it is flattened.
//!
//! A [`ChipDef`] has pins, local nets and instances of other chips (built-in
//! or defined), connected through [`Sig`]nals. Text formats compile into
//! this; the flattener turns a hierarchy of them into a netlist.

use std::collections::BTreeMap;

use crate::builtins::{Builtin, Delay};
use crate::logic::{Logic, MAX_WIDTH};

/// Index of a net inside one [`ChipDef`].
pub type LocalNet = u32;

/// A named pin of some width.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pin {
    /// Name (upper case for chip pins).
    pub name: String,
    /// Width in bits, 1..=64.
    pub width: u32,
}

impl Pin {
    /// A pin.
    pub fn new(name: impl Into<String>, width: u32) -> Pin {
        Pin {
            name: name.into(),
            width,
        }
    }
}

/// A net inside a chip.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NetDef {
    /// Name, for probes and messages (empty for anonymous nets).
    pub name: String,
    /// Width in bits.
    pub width: u32,
}

/// A value fed to an input or joined to a net.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Sig {
    /// A whole local net.
    Net(LocalNet),
    /// A constant (strong).
    Const(Logic, u32),
    /// `width` bits of a net from bit `lo`.
    Slice {
        /// The net.
        net: LocalNet,
        /// Lowest bit taken.
        lo: u32,
        /// Bits taken.
        width: u32,
    },
    /// Signals side by side, the first one in the most significant bits.
    Concat(Vec<Sig>),
}

impl Sig {
    /// Width of the signal inside `chip`.
    pub fn width(&self, chip: &ChipDef) -> u32 {
        match self {
            Sig::Net(n) => chip.nets.get(*n as usize).map_or(0, |n| n.width),
            Sig::Const(_, w) | Sig::Slice { width: w, .. } => *w,
            Sig::Concat(parts) => parts.iter().map(|p| p.width(chip)).sum(),
        }
    }
}

/// What an instance is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChipRef {
    /// A built-in with its widths and options.
    Builtin(Builtin),
    /// A chip defined in the library, by name.
    Custom(String),
}

/// A chip placed inside another.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Instance {
    /// Name inside the parent (generated for anonymous instances).
    pub name: String,
    /// The chip.
    pub chip: ChipRef,
    /// One signal per input pin, in pin order.
    pub inputs: Vec<Sig>,
    /// One local net per output pin, in pin order.
    pub outputs: Vec<LocalNet>,
}

/// A chip: pins, nets, instances and connections.
///
/// Nets `0..inputs.len()` are the input pins, the next `outputs.len()` the
/// output pins, then the internal nets.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChipDef {
    /// Name (upper case).
    pub name: String,
    /// Input pins.
    pub inputs: Vec<Pin>,
    /// Output pins.
    pub outputs: Vec<Pin>,
    /// Every net, pins first.
    pub nets: Vec<NetDef>,
    /// Chips inside.
    pub instances: Vec<Instance>,
    /// Nets joined to signals: each is one more driver of (or alias for) the net.
    pub connections: Vec<(LocalNet, Sig)>,
    /// Delay of the built-ins placed in this chip that give none of their own.
    pub delay: Option<Delay>,
}

impl ChipDef {
    /// A chip with these pins and nothing inside yet.
    pub fn new(name: impl Into<String>, inputs: Vec<Pin>, outputs: Vec<Pin>) -> ChipDef {
        let nets = inputs
            .iter()
            .chain(&outputs)
            .map(|p| NetDef {
                name: p.name.clone(),
                width: p.width,
            })
            .collect();
        ChipDef {
            name: name.into(),
            inputs,
            outputs,
            nets,
            instances: Vec::new(),
            connections: Vec::new(),
            delay: None,
        }
    }

    /// Local net of input pin `i`.
    pub fn input_net(&self, i: usize) -> LocalNet {
        i as LocalNet
    }

    /// Local net of output pin `i`.
    pub fn output_net(&self, i: usize) -> LocalNet {
        (self.inputs.len() + i) as LocalNet
    }

    /// Adds an internal net.
    pub fn add_net(&mut self, name: impl Into<String>, width: u32) -> LocalNet {
        self.nets.push(NetDef {
            name: name.into(),
            width,
        });
        (self.nets.len() - 1) as LocalNet
    }

    /// Total input bits.
    pub fn input_bits(&self) -> u32 {
        self.inputs.iter().map(|p| p.width).sum()
    }

    /// `NAME(A, B:8) -> S:8, C` text.
    pub fn signature(&self) -> String {
        let list = |pins: &[Pin]| {
            pins.iter()
                .map(|p| match p.width {
                    1 => quote(&p.name),
                    w => format!("{}:{w}", quote(&p.name)),
                })
                .collect::<Vec<_>>()
                .join(", ")
        };
        let outs = if self.outputs.is_empty() {
            "(no outputs)".to_string()
        } else {
            list(&self.outputs)
        };
        format!("{}({}) -> {outs}", quote(&self.name), list(&self.inputs))
    }

    /// Checks internal consistency: indices in range and widths matching.
    pub fn validate(&self) -> Result<(), String> {
        let n = self.nets.len() as u32;
        for net in &self.nets {
            if net.width == 0 || net.width > MAX_WIDTH {
                return Err(format!("{}: net '{}' has width {}", self.name, net.name, net.width));
            }
        }
        let check_sig = |s: &Sig| -> Result<(), String> {
            fn walk(s: &Sig, chip: &ChipDef, n: u32) -> Result<(), String> {
                match s {
                    Sig::Net(i) if *i >= n => Err(format!("{}: net {i} out of range", chip.name)),
                    Sig::Slice { net, lo, width } => {
                        let w = chip.nets.get(*net as usize).map_or(0, |d| d.width);
                        if *width == 0 || lo + width > w {
                            Err(format!("{}: slice [{lo}+{width}] out of a {w}-bit net", chip.name))
                        } else {
                            Ok(())
                        }
                    }
                    Sig::Concat(parts) => parts.iter().try_for_each(|p| walk(p, chip, n)),
                    _ => Ok(()),
                }
            }
            walk(s, self, n)
        };
        for (net, sig) in &self.connections {
            check_sig(sig)?;
            let w = self.nets.get(*net as usize).map(|d| d.width);
            if w != Some(sig.width(self)) {
                return Err(format!(
                    "{}: {}-bit signal joined to net '{}'",
                    self.name,
                    sig.width(self),
                    self.nets.get(*net as usize).map_or("?", |d| d.name.as_str())
                ));
            }
        }
        for inst in &self.instances {
            for s in &inst.inputs {
                check_sig(s)?;
            }
            if inst.outputs.iter().any(|&o| o >= n) {
                return Err(format!("{}: instance {} output net out of range", self.name, inst.name));
            }
        }
        Ok(())
    }
}

/// Quotes a name that is not a plain identifier.
pub fn quote(s: &str) -> String {
    if !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') {
        s.to_string()
    } else {
        format!("\"{s}\"")
    }
}

/// Defined chips, by upper-case name.
#[derive(Clone, Debug, Default)]
pub struct Library {
    chips: BTreeMap<String, ChipDef>,
}

impl Library {
    /// An empty library.
    pub fn new() -> Library {
        Library::default()
    }

    /// Adds or replaces a chip.
    pub fn insert(&mut self, chip: ChipDef) {
        self.chips.insert(chip.name.to_ascii_uppercase(), chip);
    }

    /// A chip by name (case-insensitive).
    pub fn get(&self, name: &str) -> Option<&ChipDef> {
        self.chips.get(&name.to_ascii_uppercase())
    }

    /// Removes a chip.
    pub fn remove(&mut self, name: &str) -> Option<ChipDef> {
        self.chips.remove(&name.to_ascii_uppercase())
    }

    /// Every chip, by name.
    pub fn iter(&self) -> impl Iterator<Item = &ChipDef> {
        self.chips.values()
    }

    /// Number of chips.
    pub fn len(&self) -> usize {
        self.chips.len()
    }

    /// True if there are no chips.
    pub fn is_empty(&self) -> bool {
        self.chips.is_empty()
    }

    /// Chips that place `name` directly.
    pub fn users_of(&self, name: &str) -> Vec<String> {
        self.chips
            .values()
            .filter(|c| {
                c.instances
                    .iter()
                    .any(|i| matches!(&i.chip, ChipRef::Custom(n) if n.eq_ignore_ascii_case(name)))
            })
            .map(|c| c.name.clone())
            .collect()
    }
}
