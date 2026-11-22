//! Four-state values of 1 to 64 bits, and driver strengths.
//!
//! A value is stored as bit planes, so every operation works on all bits at
//! once: `val` holds the bit values where they are known, `unk` marks bits
//! that are `X` (unknown or conflicting) or `Z` (not driven), and `z` marks
//! the `Z` ones among them.

use std::fmt;

/// Widest net, in bits.
pub const MAX_WIDTH: u32 = 64;

/// Mask of the low `width` bits (`width` up to 64).
pub const fn mask(width: u32) -> u64 {
    if width >= 64 { u64::MAX } else { (1u64 << width) - 1 }
}

/// A value of up to 64 bits, each `0`, `1`, `X` or `Z`.
///
/// Invariants: `val & unk == 0` and `z & !unk == 0`. A `Logic` has no width
/// of its own: bits above the width of the net holding it are 0.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Logic {
    val: u64,
    unk: u64,
    z: u64,
}

/// One bit of a [`Logic`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Bit {
    /// Low.
    Zero,
    /// High.
    One,
    /// Unknown or conflicting.
    X,
    /// Not driven.
    Z,
}

impl Logic {
    /// Every bit 0.
    pub const ZERO: Logic = Logic { val: 0, unk: 0, z: 0 };

    /// A fully known value (bits above `width` dropped).
    pub const fn known(value: u64, width: u32) -> Logic {
        Logic {
            val: value & mask(width),
            unk: 0,
            z: 0,
        }
    }

    /// A single known bit.
    pub const fn bit(high: bool) -> Logic {
        Logic {
            val: high as u64,
            unk: 0,
            z: 0,
        }
    }

    /// `width` bits of `X`.
    pub const fn x(width: u32) -> Logic {
        Logic {
            val: 0,
            unk: mask(width),
            z: 0,
        }
    }

    /// `width` bits of `Z`.
    pub const fn z(width: u32) -> Logic {
        Logic {
            val: 0,
            unk: mask(width),
            z: mask(width),
        }
    }

    /// From planes: `val` (bit values), `unk` (X or Z) and `z` (Z). Fixes up
    /// inconsistent planes: unknown bits read 0, and `z` implies unknown.
    pub const fn from_planes(val: u64, unk: u64, z: u64) -> Logic {
        let unk = unk | z;
        Logic {
            val: val & !unk,
            unk,
            z,
        }
    }

    /// Bit values where known (unknown bits read 0).
    pub const fn val(self) -> u64 {
        self.val
    }

    /// Mask of unknown bits (`X` or `Z`).
    pub const fn unk(self) -> u64 {
        self.unk
    }

    /// Mask of `Z` bits.
    pub const fn z_mask(self) -> u64 {
        self.z
    }

    /// Mask of known 1 bits.
    pub const fn ones(self) -> u64 {
        self.val
    }

    /// Mask of known 0 bits among the low `width`.
    pub const fn zeros(self, width: u32) -> u64 {
        !self.val & !self.unk & mask(width)
    }

    /// The value, if the low `width` bits are all known.
    pub const fn value(self, width: u32) -> Option<u64> {
        if self.unk & mask(width) == 0 {
            Some(self.val & mask(width))
        } else {
            None
        }
    }

    /// True if the low `width` bits are all known.
    pub const fn is_known(self, width: u32) -> bool {
        self.unk & mask(width) == 0
    }

    /// True if bit 0 is a known 1.
    pub const fn is_high(self) -> bool {
        self.val & 1 == 1
    }

    /// True if bit 0 is a known 0.
    pub const fn is_low(self) -> bool {
        self.val & 1 == 0 && self.unk & 1 == 0
    }

    /// Bit `i`.
    pub const fn get(self, i: u32) -> Bit {
        if i >= 64 {
            return Bit::Z;
        }
        let m = 1u64 << i;
        if self.z & m != 0 {
            Bit::Z
        } else if self.unk & m != 0 {
            Bit::X
        } else if self.val & m != 0 {
            Bit::One
        } else {
            Bit::Zero
        }
    }

    /// The low `width` bits only.
    pub const fn masked(self, width: u32) -> Logic {
        let m = mask(width);
        Logic {
            val: self.val & m,
            unk: self.unk & m,
            z: self.z & m,
        }
    }

    /// `width` bits starting at bit `lo`.
    pub const fn slice(self, lo: u32, width: u32) -> Logic {
        if lo >= 64 {
            return Logic::z(width);
        }
        Logic {
            val: self.val >> lo,
            unk: self.unk >> lo,
            z: self.z >> lo,
        }
        .masked(width)
    }

    /// `self` with `part` (of `width` bits) placed at bit `lo`.
    pub const fn with_slice(self, lo: u32, width: u32, part: Logic) -> Logic {
        if lo >= 64 {
            return self;
        }
        let m = mask(width) << lo;
        let p = part.masked(width);
        Logic {
            val: (self.val & !m) | (p.val << lo),
            unk: (self.unk & !m) | (p.unk << lo),
            z: (self.z & !m) | (p.z << lo),
        }
    }

    /// Bitwise NOT. Unknown and `Z` inputs give `X`.
    pub const fn not(self, width: u32) -> Logic {
        Logic {
            val: !self.val & !self.unk & mask(width),
            unk: self.unk & mask(width),
            z: 0,
        }
    }

    /// The same value with `Z` read as `X`, as a gate input sees it.
    pub const fn as_input(self) -> Logic {
        Logic {
            val: self.val,
            unk: self.unk,
            z: 0,
        }
    }

    /// Bitwise AND: a known 0 on either side wins over `X`.
    pub const fn and(self, other: Logic, width: u32) -> Logic {
        let zero = self.zeros(width) | other.zeros(width);
        let one = self.val & other.val;
        Logic {
            val: one,
            unk: mask(width) & !(zero | one),
            z: 0,
        }
    }

    /// Bitwise OR: a known 1 on either side wins over `X`.
    pub const fn or(self, other: Logic, width: u32) -> Logic {
        let one = self.val | other.val;
        let zero = self.zeros(width) & other.zeros(width);
        Logic {
            val: one,
            unk: mask(width) & !(zero | one),
            z: 0,
        }
    }

    /// Bitwise XOR: unknown wherever either side is unknown.
    pub const fn xor(self, other: Logic, width: u32) -> Logic {
        let unk = (self.unk | other.unk) & mask(width);
        Logic {
            val: (self.val ^ other.val) & !unk & mask(width),
            unk,
            z: 0,
        }
    }

    /// `b` where `sel` is 1, `a` where it is 0. An unknown `sel` gives the
    /// bits on which `a` and `b` agree, and `X` elsewhere.
    pub const fn select(sel: Logic, a: Logic, b: Logic, width: u32) -> Logic {
        if sel.is_high() {
            b.as_input().masked(width)
        } else if sel.is_low() {
            a.as_input().masked(width)
        } else {
            let same = !(a.val ^ b.val) & !a.unk & !b.unk & mask(width);
            Logic {
                val: a.val & same,
                unk: mask(width) & !same,
                z: 0,
            }
        }
    }

    /// Bits where `self` and `other` agree; `X` elsewhere (used where a
    /// state element may or may not have changed).
    pub const fn merge(self, other: Logic, width: u32) -> Logic {
        let same = !(self.val ^ other.val) & !self.unk & !other.unk & mask(width);
        Logic {
            val: self.val & same,
            unk: mask(width) & !same,
            z: 0,
        }
    }

    /// The low `width` bits as text, most significant first: `0`, `1`, `x`, `z`.
    pub fn to_bits(self, width: u32) -> String {
        (0..width.min(64))
            .rev()
            .map(|i| match self.get(i) {
                Bit::Zero => '0',
                Bit::One => '1',
                Bit::X => 'x',
                Bit::Z => 'z',
            })
            .collect()
    }

    /// Short text for people: the number when known, else the bits.
    pub fn display(self, width: u32) -> String {
        match self.value(width) {
            Some(v) if width == 1 => v.to_string(),
            Some(v) if width <= 4 => format!("{v} ({})", self.to_bits(width)),
            Some(v) => format!("0x{v:0w$X} ({v})", w = width.div_ceil(4) as usize),
            None if self.z & mask(width) == mask(width) => "z".into(),
            None => self.to_bits(width),
        }
    }
}

impl fmt::Debug for Logic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let top = 64 - (self.val | self.unk).leading_zeros();
        write!(f, "Logic({})", self.to_bits(top.max(1)))
    }
}

/// How hard a driver pushes its value onto a net.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum Strength {
    /// A resistor or pull-up: loses to any strong driver.
    Weak,
    /// A normal (totem-pole) output.
    #[default]
    Strong,
}

/// Resolves several drivers of one net, bit by bit: the strongest drivers
/// that are not `Z` win; if they disagree the bit is `X`. Bits no driver
/// drives are `Z`. Returns the value and the mask of bits where strong 0s
/// and 1s met (a conflict).
pub fn resolve(drivers: impl Iterator<Item = (Logic, Strength)> + Clone, width: u32) -> (Logic, u64) {
    let m = mask(width);
    let mut decided = 0u64;
    let mut out = Logic::z(width);
    let mut conflict = 0u64;
    for level in [Strength::Strong, Strength::Weak] {
        let (mut one, mut zero, mut x) = (0u64, 0u64, 0u64);
        for (d, s) in drivers.clone() {
            if s != level {
                continue;
            }
            let drives = m & !d.z;
            one |= d.val & drives;
            zero |= !d.val & !d.unk & drives;
            x |= d.unk & drives;
        }
        let new = (one | zero | x) & !decided;
        if new == 0 {
            continue;
        }
        let clash = one & zero & new;
        if level == Strength::Strong {
            conflict |= clash;
        }
        let unknown = (x | clash) & new;
        let val = one & new & !unknown;
        out = Logic {
            val: out.val | val,
            unk: (out.unk & !new) | unknown,
            z: out.z & !new,
        };
        decided |= new;
    }
    (out, conflict)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gates_with_unknowns() {
        let x = Logic::x(1);
        let one = Logic::bit(true);
        let zero = Logic::bit(false);
        assert_eq!(zero.and(x, 1), zero, "0 AND X = 0");
        assert_eq!(one.and(x, 1), x);
        assert_eq!(one.or(x, 1), one, "1 OR X = 1");
        assert_eq!(zero.or(x, 1), x);
        assert_eq!(one.xor(x, 1), x);
        assert_eq!(Logic::z(1).not(1), x, "a floating input reads as X");
        assert_eq!(one.not(1), zero);
    }

    #[test]
    fn wide_values() {
        let a = Logic::known(0xF0F0, 16);
        let b = Logic::known(0xFF00, 16);
        assert_eq!(a.and(b, 16).value(16), Some(0xF000));
        assert_eq!(a.or(b, 16).value(16), Some(0xFFF0));
        assert_eq!(a.xor(b, 16).value(16), Some(0x0FF0));
        assert_eq!(a.not(16).value(16), Some(0x0F0F));
        let full = Logic::known(u64::MAX, 64);
        assert_eq!(full.not(64).value(64), Some(0));
        assert_eq!(a.slice(4, 8).value(8), Some(0x0F));
        assert_eq!(
            Logic::ZERO.with_slice(8, 8, Logic::known(0xAB, 8)).value(16),
            Some(0xAB00)
        );
    }

    #[test]
    fn select_and_merge() {
        let a = Logic::known(0b1100, 4);
        let b = Logic::known(0b1010, 4);
        assert_eq!(Logic::select(Logic::bit(false), a, b, 4), a);
        assert_eq!(Logic::select(Logic::bit(true), a, b, 4), b);
        assert_eq!(Logic::select(Logic::x(1), a, b, 4).to_bits(4), "1xx0");
        assert_eq!(a.merge(b, 4).to_bits(4), "1xx0");
    }

    #[test]
    fn resolution() {
        let w = 4;
        let pull = (Logic::known(0xF, w), Strength::Weak);
        let oc = (Logic::from_planes(0, 0b0011, 0b0011), Strength::Strong); // pulls bits 3..2 low
        let (v, c) = resolve([pull, oc].into_iter(), w);
        assert_eq!((v.value(w), c), (Some(0b0011), 0), "open collector + pull-up");

        let a = (Logic::known(0b0101, w), Strength::Strong);
        let b = (Logic::known(0b0110, w), Strength::Strong);
        let (v, c) = resolve([a, b].into_iter(), w);
        assert_eq!((v.to_bits(w), c), ("01xx".into(), 0b0011), "strong conflict");

        let off = (Logic::z(w), Strength::Strong);
        let (v, _) = resolve([off, off].into_iter(), w);
        assert_eq!(v, Logic::z(w), "nobody drives");
        let (v, _) = resolve([off, a].into_iter(), w);
        assert_eq!(v, a.0, "one tri-state driver");
    }
}
