//! Bit-parallel engine: 64 test vectors at once.
//!
//! The netlist is cut into single bits; each bit holds a `u64` whose bit
//! `k` is its value in test vector `k`, so one gate evaluates 64 vectors with
//! one machine operation. Only two-state combinational logic is supported
//! (gates, multiplexers, slices, joins and known constants); anything else
//! (three-state drivers, feedback loops, memories, registers) makes
//! [`BitSim::compile`] fail, and callers fall back to the compiled engine.
#![forbid(unsafe_code)]

use std::fmt;

use drl_core::builtins::GateKind;
use drl_core::{NetId, Netlist, Op};

/// Most bit operations in one compiled netlist.
pub const MAX_BIT_OPS: usize = 1 << 24;

/// Why a netlist cannot run bit-parallel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unsupported(pub String);

impl fmt::Display for Unsupported {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Unsupported {}

#[derive(Clone, Copy, Debug)]
enum BitOp {
    Gate {
        kind: GateKind,
        start: u32,
        len: u32,
        out: u32,
    },
    Mux {
        sel: u32,
        a: u32,
        b: u32,
        out: u32,
    },
}

/// A netlist compiled to bit operations.
#[derive(Clone, Debug)]
pub struct BitSim {
    words: Vec<u64>,
    ops: Vec<BitOp>,
    args: Vec<u32>,
    inputs: Vec<Vec<u32>>,
    outputs: Vec<Vec<u32>>,
}

/// Slot 0 is always 0, slot 1 always all ones.
const ZERO: u32 = 0;
const ONES: u32 = 1;

impl BitSim {
    /// Compiles `nl`, or says why it cannot run bit-parallel.
    pub fn compile(nl: &Netlist) -> Result<BitSim, Unsupported> {
        if let Some(p) = nl.parts.first() {
            return Err(Unsupported(format!("{} ({:?}) has state", p.path, p.kind)));
        }
        let mut sim = BitSim {
            words: vec![0, u64::MAX],
            ops: Vec::new(),
            args: Vec::new(),
            inputs: Vec::new(),
            outputs: Vec::new(),
        };
        // Bits of each net, once known.
        let mut bits: Vec<Option<Vec<u32>>> = vec![None; nl.nets.len()];
        for (i, n) in nl.nets.iter().enumerate() {
            if let Some(k) = n.konst {
                // Undriven or constant: only an error if someone reads it.
                if k.is_known(n.width)
                    && let Some(b) = bits.get_mut(i)
                {
                    *b = Some(
                        (0..n.width)
                            .map(|j| if k.val() >> j & 1 == 1 { ONES } else { ZERO })
                            .collect(),
                    );
                }
            }
        }
        for (_, net) in &nl.inputs {
            let w = nl.width(*net);
            let slots: Vec<u32> = (0..w).map(|_| sim.new_slot()).collect();
            if let Some(b) = bits.get_mut(*net as usize) {
                *b = Some(slots.clone());
            }
            sim.inputs.push(slots);
        }

        // Kahn's order over ops; anything left over is in a loop.
        let mut writer = vec![usize::MAX; nl.nets.len()];
        for (i, op) in nl.ops.iter().enumerate() {
            nl.writes(op, |n| {
                if let Some(w) = writer.get_mut(n as usize) {
                    *w = i;
                }
            });
        }
        let mut pending = vec![0usize; nl.ops.len()];
        let mut readers: Vec<Vec<usize>> = vec![Vec::new(); nl.ops.len()];
        for (i, op) in nl.ops.iter().enumerate() {
            nl.reads(op, |n| {
                if let Some(&w) = writer.get(n as usize)
                    && w != usize::MAX
                {
                    if let Some(p) = pending.get_mut(i) {
                        *p += 1;
                    }
                    if let Some(r) = readers.get_mut(w) {
                        r.push(i);
                    }
                }
            });
        }
        let mut ready: Vec<usize> = (0..nl.ops.len()).filter(|&i| pending.get(i) == Some(&0)).collect();
        let mut done = 0;
        while let Some(i) = ready.pop() {
            done += 1;
            let Some(op) = nl.ops.get(i) else { continue };
            sim.lower(nl, op, &mut bits)?;
            if sim.ops.len() > MAX_BIT_OPS {
                return Err(Unsupported("the netlist is too large for bit-parallel runs".into()));
            }
            for &r in readers.get(i).map(Vec::as_slice).unwrap_or_default() {
                if let Some(p) = pending.get_mut(r) {
                    *p -= 1;
                    if *p == 0 {
                        ready.push(r);
                    }
                }
            }
        }
        if done != nl.ops.len() {
            return Err(Unsupported("the logic has feedback loops".into()));
        }
        for (_, net) in &nl.outputs {
            sim.outputs.push(read(&bits, nl, *net)?);
        }
        Ok(sim)
    }

    fn new_slot(&mut self) -> u32 {
        self.words.push(0);
        (self.words.len() - 1) as u32
    }

    fn lower(&mut self, nl: &Netlist, op: &Op, bits: &mut [Option<Vec<u32>>]) -> Result<(), Unsupported> {
        let set = |bits: &mut [Option<Vec<u32>>], net: NetId, v: Vec<u32>| {
            if let Some(b) = bits.get_mut(net as usize) {
                *b = Some(v);
            }
        };
        match *op {
            Op::Gate { kind, args, out } => {
                let ins: Vec<Vec<u32>> = nl
                    .span(args)
                    .iter()
                    .map(|&n| read(bits, nl, n))
                    .collect::<Result<_, _>>()?;
                let w = nl.width(out);
                let mut outs = Vec::with_capacity(w as usize);
                for j in 0..w as usize {
                    let start = self.args.len() as u32;
                    for i in &ins {
                        self.args.push(i.get(j).copied().unwrap_or(ZERO));
                    }
                    let o = self.new_slot();
                    self.ops.push(BitOp::Gate {
                        kind,
                        start,
                        len: ins.len() as u32,
                        out: o,
                    });
                    outs.push(o);
                }
                set(bits, out, outs);
            }
            Op::Mux { sel, a, b, out } => {
                let s = read(bits, nl, sel)?.first().copied().unwrap_or(ZERO);
                let (a, b) = (read(bits, nl, a)?, read(bits, nl, b)?);
                let mut outs = Vec::new();
                for (&x, &y) in a.iter().zip(&b) {
                    let o = self.new_slot();
                    self.ops.push(BitOp::Mux {
                        sel: s,
                        a: x,
                        b: y,
                        out: o,
                    });
                    outs.push(o);
                }
                set(bits, out, outs);
            }
            Op::Slice { src, lo, out } => {
                let s = read(bits, nl, src)?;
                let w = nl.width(out) as usize;
                set(bits, out, s.iter().skip(lo as usize).take(w).copied().collect());
            }
            Op::Concat { args, out } => {
                // Most significant first; bits are stored least significant first.
                let mut v = Vec::new();
                for &n in nl.span(args).iter().rev() {
                    v.extend(read(bits, nl, n)?);
                }
                set(bits, out, v);
            }
            Op::Tristate { .. } | Op::OpenCollector { .. } | Op::Resolve { .. } => {
                return Err(Unsupported("three-state or multi-driver nets".into()));
            }
            Op::Part(_) => return Err(Unsupported("parts with state".into())),
        }
        Ok(())
    }

    /// Number of input pins.
    pub fn input_count(&self) -> usize {
        self.inputs.len()
    }

    /// Sets bit `bit` of input `pin` in all 64 vectors.
    pub fn set_input_bit(&mut self, pin: usize, bit: usize, word: u64) {
        if let Some(&s) = self.inputs.get(pin).and_then(|v| v.get(bit))
            && let Some(w) = self.words.get_mut(s as usize)
        {
            *w = word;
        }
    }

    /// Evaluates every operation once.
    pub fn run(&mut self) {
        let BitSim { words, ops, args, .. } = self;
        let get = |words: &[u64], s: u32| words.get(s as usize).copied().unwrap_or(0);
        for op in ops.iter() {
            let (out, v) = match *op {
                BitOp::Gate { kind, start, len, out } => {
                    let a = args.get(start as usize..(start + len) as usize).unwrap_or_default();
                    let mut it = a.iter().map(|&s| get(words, s));
                    let first = it.next().unwrap_or(0);
                    let v = match kind {
                        GateKind::Buf => first,
                        GateKind::Not => !first,
                        GateKind::And => it.fold(first, |x, y| x & y),
                        GateKind::Nand => !it.fold(first, |x, y| x & y),
                        GateKind::Or => it.fold(first, |x, y| x | y),
                        GateKind::Nor => !it.fold(first, |x, y| x | y),
                        GateKind::Xor => it.fold(first, |x, y| x ^ y),
                        GateKind::Xnor => !it.fold(first, |x, y| x ^ y),
                    };
                    (out, v)
                }
                BitOp::Mux { sel, a, b, out } => {
                    let s = get(words, sel);
                    (out, (s & get(words, b)) | (!s & get(words, a)))
                }
            };
            if let Some(w) = words.get_mut(out as usize) {
                *w = v;
            }
        }
    }

    /// Bit `bit` of output `pin`, in all 64 vectors.
    pub fn output_bit(&self, pin: usize, bit: usize) -> u64 {
        self.outputs
            .get(pin)
            .and_then(|v| v.get(bit))
            .and_then(|&s| self.words.get(s as usize))
            .copied()
            .unwrap_or(0)
    }

    /// Output `pin` in vector `k` (0..64), as a number.
    pub fn output_value(&self, pin: usize, k: u32) -> u64 {
        let width = self.outputs.get(pin).map_or(0, Vec::len);
        (0..width).fold(0u64, |acc, j| acc | (((self.output_bit(pin, j) >> k) & 1) << j))
    }
}

fn read(bits: &[Option<Vec<u32>>], nl: &Netlist, n: NetId) -> Result<Vec<u32>, Unsupported> {
    match bits.get(n as usize) {
        Some(Some(v)) => Ok(v.clone()),
        _ => {
            let name = nl
                .names
                .iter()
                .find(|(_, id)| *id == n)
                .map_or_else(|| format!("net {n}"), |(s, _)| s.clone());
            Err(Unsupported(format!("'{name}' is not driven by two-state logic")))
        }
    }
}

/// The `u64` pattern of bit `j` of the combination index over the 64
/// vectors of pass `pass` (vector `k` is combination `pass * 64 + k`).
pub fn pattern(j: u32, pass: u64) -> u64 {
    const LOW: [u64; 6] = [
        0xAAAA_AAAA_AAAA_AAAA,
        0xCCCC_CCCC_CCCC_CCCC,
        0xF0F0_F0F0_F0F0_F0F0,
        0xFF00_FF00_FF00_FF00,
        0xFFFF_0000_FFFF_0000,
        0xFFFF_FFFF_0000_0000,
    ];
    match LOW.get(j as usize) {
        Some(&p) => p,
        None => {
            if (pass >> (j - 6)) & 1 == 1 {
                u64::MAX
            } else {
                0
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patterns_count_up() {
        for k in 0..64u64 {
            let n = 5 * 64 + k;
            let mut got = 0u64;
            for j in 0..10 {
                got |= ((pattern(j, 5) >> k) & 1) << j;
            }
            assert_eq!(got, n);
        }
    }
}
