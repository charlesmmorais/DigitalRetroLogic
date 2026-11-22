//! The 6502 of the Visual 6502 project at transistor level.
//!
//! The netlist (`segdefs.js`, `transdefs.js`, `nodenames.js` from
//! github.com/trebonian/visual6502) is not part of DigitalRetroLogic: it is
//! © 2010 Greg James, Brian Silverman, Barry Silverman under the Creative
//! Commons Attribution-NonCommercial-ShareAlike 3.0 licence, and is read
//! at run time from a folder the user provides (`media/visual6502`).
//!
//! [`Cpu6502`] drives the chip as perfect6502 does: one cycle is two
//! half-cycles of the φ0 clock input; when φ0 rises the chip's address and
//! R/W pins are read and memory answers on the data pins (or takes the
//! data from them).

use std::collections::HashMap;
use std::path::Path;

use crate::{Node, SwitchSim, Transistor};

/// What the CPU is connected to.
pub trait Memory {
    /// A read cycle.
    fn read(&mut self, addr: u16) -> u8;
    /// A write cycle.
    fn write(&mut self, addr: u16, value: u8);
}

/// The netlist files.
pub const FILES: [&str; 3] = ["segdefs.js", "transdefs.js", "nodenames.js"];

/// Largest netlist file read, in bytes.
const MAX_FILE: u64 = 16 * 1024 * 1024;

fn numbers_in(s: &str) -> impl Iterator<Item = i64> + '_ {
    s.split(|c: char| !(c.is_ascii_digit() || c == '-'))
        .filter(|t| !t.is_empty() && *t != "-")
        .filter_map(|t| t.parse().ok())
}

/// Parses `segdefs.js`: the nodes and which have a pull-up (`'+'`).
fn parse_segdefs(text: &str) -> Vec<(Node, bool)> {
    text.lines()
        .filter_map(|l| {
            let l = l.trim().strip_prefix('[')?;
            let mut parts = l.splitn(3, ',');
            let node: Node = parts.next()?.trim().parse().ok()?;
            let sign = parts.next()?.trim();
            Some((node, sign.contains('+')))
        })
        .collect()
}

/// Parses `transdefs.js`: gate, c1, c2 of each transistor.
fn parse_transdefs(text: &str) -> Vec<Transistor> {
    text.lines()
        .filter_map(|l| {
            let l = l.trim().strip_prefix("['t")?;
            let (_, rest) = l.split_once(',')?;
            let mut n = numbers_in(rest);
            Some(Transistor {
                gate: Node::try_from(n.next()?).ok()?,
                c1: Node::try_from(n.next()?).ok()?,
                c2: Node::try_from(n.next()?).ok()?,
            })
        })
        .collect()
}

/// Parses `nodenames.js`: `name: number`.
fn parse_nodenames(text: &str) -> HashMap<String, Node> {
    text.lines()
        .filter_map(|l| {
            let l = l.split("//").next()?.trim();
            let (name, num) = l.split_once(':')?;
            let name = name.trim().trim_matches(|c| c == '"' || c == '\'');
            if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                return None;
            }
            let num: Node = num.trim().trim_end_matches(',').trim().parse().ok()?;
            Some((name.to_string(), num))
        })
        .collect()
}

/// One memory access of the CPU.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Access {
    /// Address.
    pub addr: u16,
    /// Data read or written.
    pub data: u8,
    /// True for a read.
    pub read: bool,
    /// SYNC was high: an opcode fetch.
    pub sync: bool,
}

/// The pins and registers used.
#[derive(Clone, Debug)]
struct Pins {
    clk0: Node,
    res: Node,
    rdy: Node,
    so: Node,
    irq: Node,
    nmi: Node,
    rw: Node,
    sync: Node,
    db: [Node; 8],
    ab: [Node; 16],
    a: [Node; 8],
    x: [Node; 8],
    y: [Node; 8],
    s: [Node; 8],
    p: [Option<Node>; 8],
    pcl: [Node; 8],
    pch: [Node; 8],
}

/// The 6502 at transistor level.
#[derive(Clone, Debug)]
pub struct Cpu6502 {
    sim: SwitchSim,
    pins: Pins,
    /// Full cycles run since reset.
    pub cycles: u64,
    /// The last access.
    pub last: Option<Access>,
}

impl Cpu6502 {
    /// Loads the netlist from `dir`.
    ///
    /// # Errors
    /// A file is missing, too big or malformed.
    pub fn load(dir: &Path) -> Result<Cpu6502, String> {
        let mut texts = Vec::new();
        for f in FILES {
            let p = dir.join(f);
            let size = std::fs::metadata(&p)
                .map(|m| m.len())
                .map_err(|e| format!("{}: {e}", p.display()))?;
            if size > MAX_FILE {
                return Err(format!("{} is too big", p.display()));
            }
            texts.push(std::fs::read_to_string(&p).map_err(|e| format!("{}: {e}", p.display()))?);
        }
        Cpu6502::from_text(&texts[0], &texts[1], &texts[2])
    }

    /// Builds the chip from the text of the three files.
    ///
    /// # Errors
    /// Malformed or incomplete netlist.
    pub fn from_text(segdefs: &str, transdefs: &str, nodenames: &str) -> Result<Cpu6502, String> {
        let segs = parse_segdefs(segdefs);
        let trans = parse_transdefs(transdefs);
        let names = parse_nodenames(nodenames);
        if segs.len() < 1000 || trans.len() < 3000 {
            return Err(format!(
                "the netlist looks incomplete ({} segments, {} transistors)",
                segs.len(),
                trans.len()
            ));
        }
        let get = |n: &str| names.get(n).copied().ok_or_else(|| format!("nodenames has no {n}"));
        let max = segs
            .iter()
            .map(|s| s.0)
            .chain(trans.iter().flat_map(|t| [t.gate, t.c1, t.c2]))
            .chain(names.values().copied())
            .max()
            .unwrap_or(0) as usize;
        let mut pullups = vec![false; max + 1];
        for (n, up) in &segs {
            if *up {
                pullups[*n as usize] = true;
            }
        }
        let bus = |prefix: &str| -> Result<[Node; 8], String> {
            let mut v = [0; 8];
            for (i, x) in v.iter_mut().enumerate() {
                *x = get(&format!("{prefix}{i}"))?;
            }
            Ok(v)
        };
        let mut ab = [0; 16];
        for (i, x) in ab.iter_mut().enumerate() {
            *x = get(&format!("ab{i}"))?;
        }
        let mut p = [None; 8];
        for (i, x) in p.iter_mut().enumerate() {
            *x = names.get(&format!("p{i}")).copied();
        }
        let pins = Pins {
            clk0: get("clk0")?,
            res: get("res")?,
            rdy: get("rdy")?,
            so: get("so")?,
            irq: get("irq")?,
            nmi: get("nmi")?,
            rw: get("rw")?,
            sync: get("sync")?,
            db: bus("db")?,
            ab,
            a: bus("a")?,
            x: bus("x")?,
            y: bus("y")?,
            s: bus("s")?,
            p,
            pcl: bus("pcl")?,
            pch: bus("pch")?,
        };
        let sim = SwitchSim::new(max + 1, get("vss")?, get("vcc")?, &pullups, trans)?;
        Ok(Cpu6502 {
            sim,
            pins,
            cycles: 0,
            last: None,
        })
    }

    /// The switch-level simulation.
    pub fn sim(&self) -> &SwitchSim {
        &self.sim
    }

    fn byte(&self, nodes: &[Node; 8]) -> u8 {
        nodes
            .iter()
            .enumerate()
            .fold(0, |v, (i, &n)| v | (u8::from(self.sim.is_high(n)) << i))
    }

    /// The address pins.
    pub fn address(&self) -> u16 {
        self.pins
            .ab
            .iter()
            .enumerate()
            .fold(0, |v, (i, &n)| v | (u16::from(self.sim.is_high(n)) << i))
    }

    /// Registers as the chip holds them: A, X, Y, S, P, PC.
    pub fn registers(&self) -> (u8, u8, u8, u8, u8, u16) {
        let p = self.pins.p.iter().enumerate().fold(0u8, |v, (i, n)| {
            v | (u8::from(n.is_some_and(|n| self.sim.is_high(n))) << i)
        });
        let pc = u16::from_le_bytes([self.byte(&self.pins.pcl), self.byte(&self.pins.pch)]);
        (
            self.byte(&self.pins.a),
            self.byte(&self.pins.x),
            self.byte(&self.pins.y),
            self.byte(&self.pins.s),
            p,
            pc,
        )
    }

    /// Powers up and holds RESET low for 8 cycles, then lets it go. The
    /// chip then runs its reset sequence (7 cycles) before the first fetch.
    pub fn reset<M: Memory>(&mut self, mem: &mut M) {
        let p = self.pins.clone();
        self.sim.set_many(&[
            (p.res, false),
            (p.clk0, true),
            (p.rdy, true),
            (p.so, false),
            (p.irq, true),
            (p.nmi, true),
        ]);
        self.sim.settle_all();
        for _ in 0..16 {
            self.half_step(mem);
        }
        self.sim.set(p.res, true);
        self.cycles = 0;
    }

    /// Sets the IRQ and NMI pins (true: asserted, i.e. low).
    pub fn set_interrupts(&mut self, irq: bool, nmi: bool) {
        let p = &self.pins;
        let (i, n) = (p.irq, p.nmi);
        self.sim.set_many(&[(i, !irq), (n, !nmi)]);
    }

    /// Half a cycle: φ0 changes; when it rises, memory answers. Returns the
    /// access made, if any.
    pub fn half_step<M: Memory>(&mut self, mem: &mut M) -> Option<Access> {
        let clk = self.sim.is_high(self.pins.clk0);
        self.sim.set(self.pins.clk0, !clk);
        if clk {
            return None;
        }
        let addr = self.address();
        let sync = self.sim.is_high(self.pins.sync);
        let access = if self.sim.is_high(self.pins.rw) {
            let v = mem.read(addr);
            let db = self.pins.db;
            let drive: Vec<(Node, bool)> = db.iter().enumerate().map(|(i, &n)| (n, v >> i & 1 == 1)).collect();
            self.sim.set_many(&drive);
            Access {
                addr,
                data: v,
                read: true,
                sync,
            }
        } else {
            let v = self.byte(&self.pins.db);
            mem.write(addr, v);
            Access {
                addr,
                data: v,
                read: false,
                sync,
            }
        };
        self.cycles += 1;
        self.last = Some(access);
        Some(access)
    }

    /// One full cycle; returns its memory access.
    pub fn cycle<M: Memory>(&mut self, mem: &mut M) -> Option<Access> {
        let a = self.half_step(mem);
        let b = self.half_step(mem);
        a.or(b)
    }
}
