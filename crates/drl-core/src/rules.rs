//! Rules: integer relations over pin names, such as
//! `S + 256*COUT == X + Y + CIN`, checked by `verify` (ported from DBL).
//!
//! Several rules are separated by `;` or new lines; all must hold. Pin
//! values are unsigned integers (up to 64 bits; arithmetic is done in 128).
//!
//! Operators, loosest first: `|`, `^`, `&`, `<< >>`, `+ -`, `* / %`, then
//! unary `- ~ !`; parentheses group. A rule compares two sides with `==`,
//! `!=`, `<`, `<=`, `>` or `>=`; inside parentheses a comparison is a value,
//! 1 or 0: `BORROW == (X < Y)`. Functions:
//!
//! | Function | Value |
//! | --- | --- |
//! | `wrap(x, n)` | `x` modulo `2^n` (overflow, as the hardware does) |
//! | `bit(x, i)` | bit `i` of `x` (0 = least significant) |
//! | `bits(x, lo, n)` | `n` bits of `x` starting at bit `lo` |
//! | `signed(x, n)` | `x` read as an `n`-bit two's-complement number |
//! | `ones(x)` | number of 1 bits |
//! | `select(c, a, b)` | `a` if `c` is not 0, else `b` |
//! | `min(a, b, ..)`, `max(a, b, ..)`, `abs(x)` | as usual |

use std::collections::BTreeMap;

/// Longest rule text accepted.
pub const MAX_RULE_BYTES: usize = 4096;

#[derive(Clone, Debug, PartialEq)]
enum Expr {
    Num(i128),
    Pin(String),
    Unary(char, Box<Expr>),
    Bin(&'static str, Box<Expr>, Box<Expr>),
    Call(String, Vec<Expr>),
}

#[derive(Clone, Debug, PartialEq)]
struct Rule {
    text: String,
    left: Expr,
    right: Expr,
    op: &'static str,
}

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Num(i128),
    Name(String),
    Sym(&'static str),
}

const SYMBOLS: [&str; 22] = [
    "==", "!=", "<=", ">=", "<<", ">>", "<", ">", "+", "-", "*", "/", "%", "&", "|", "^", "~", "!", "(", ")", ",", "=",
];

fn lex(s: &str) -> Result<Vec<Tok>, String> {
    let chars: Vec<char> = s.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while let Some(&c) = chars.get(i) {
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        if c.is_ascii_digit() {
            let start = i;
            while chars.get(i).is_some_and(|c| c.is_ascii_alphanumeric() || *c == '_') {
                i += 1;
            }
            let text: String = chars.get(start..i).unwrap_or_default().iter().collect();
            let clean = text.replace('_', "").to_ascii_lowercase();
            let v = if let Some(h) = clean.strip_prefix("0x") {
                i128::from_str_radix(h, 16)
            } else if let Some(b) = clean.strip_prefix("0b") {
                i128::from_str_radix(b, 2)
            } else {
                clean.parse()
            };
            out.push(Tok::Num(v.map_err(|_| format!("'{text}' is not a number"))?));
            continue;
        }
        if c.is_alphabetic() || c == '_' {
            let start = i;
            while chars.get(i).is_some_and(|c| c.is_alphanumeric() || *c == '_') {
                i += 1;
            }
            out.push(Tok::Name(chars.get(start..i).unwrap_or_default().iter().collect()));
            continue;
        }
        if c == '"' {
            let start = i + 1;
            i += 1;
            while chars.get(i).is_some_and(|&c| c != '"') {
                i += 1;
            }
            if chars.get(i).is_none() {
                return Err("unterminated quoted pin name".into());
            }
            out.push(Tok::Name(chars.get(start..i).unwrap_or_default().iter().collect()));
            i += 1;
            continue;
        }
        let rest: String = chars
            .get(i..(i + 2).min(chars.len()))
            .unwrap_or_default()
            .iter()
            .collect();
        let Some(sym) = SYMBOLS.iter().find(|s| rest.starts_with(**s)) else {
            return Err(format!("unexpected character '{c}' at column {}", i + 1));
        };
        if *sym == "=" {
            return Err(format!("single '=' at column {}: use '==' to compare", i + 1));
        }
        out.push(Tok::Sym(sym));
        i += sym.len();
    }
    Ok(out)
}

struct Parser {
    toks: Vec<Tok>,
    pos: usize,
}

/// Binary operator levels, loosest first.
const LEVELS: [&[&str]; 6] = [&["|"], &["^"], &["&"], &["<<", ">>"], &["+", "-"], &["*", "/", "%"]];

impl Parser {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.pos)
    }

    fn eat(&mut self, sym: &str) -> bool {
        if matches!(self.peek(), Some(Tok::Sym(s)) if *s == sym) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn eat_any(&mut self, syms: &[&'static str]) -> Option<&'static str> {
        let found = syms
            .iter()
            .copied()
            .find(|s| matches!(self.peek(), Some(Tok::Sym(t)) if t == s))?;
        self.pos += 1;
        Some(found)
    }

    fn expr(&mut self, depth: usize) -> Result<Expr, String> {
        self.level(0, depth)
    }

    fn level(&mut self, level: usize, depth: usize) -> Result<Expr, String> {
        if depth > 64 {
            return Err("expression is nested too deeply".into());
        }
        let Some(ops) = LEVELS.get(level) else {
            return self.unary(depth);
        };
        let mut e = self.level(level + 1, depth)?;
        while let Some(op) = self.eat_any(ops) {
            e = Expr::Bin(op, Box::new(e), Box::new(self.level(level + 1, depth)?));
        }
        Ok(e)
    }

    fn unary(&mut self, depth: usize) -> Result<Expr, String> {
        for (sym, op) in [("-", '-'), ("~", '~'), ("!", '!')] {
            if self.eat(sym) {
                return Ok(Expr::Unary(op, Box::new(self.unary(depth + 1)?)));
            }
        }
        if self.eat("+") {
            return self.unary(depth + 1);
        }
        match self.toks.get(self.pos).cloned() {
            Some(Tok::Num(n)) => {
                self.pos += 1;
                Ok(Expr::Num(n))
            }
            Some(Tok::Name(n)) => {
                self.pos += 1;
                if self.eat("(") {
                    let mut args = Vec::new();
                    if !self.eat(")") {
                        loop {
                            args.push(self.expr(depth + 1)?);
                            if self.eat(")") {
                                break;
                            }
                            if !self.eat(",") {
                                return Err(format!("expected ',' or ')' in {n}(...)"));
                            }
                        }
                    }
                    Ok(Expr::Call(n.to_ascii_lowercase(), args))
                } else {
                    Ok(Expr::Pin(n))
                }
            }
            Some(Tok::Sym("(")) => {
                self.pos += 1;
                let mut e = self.expr(depth + 1)?;
                // Inside parentheses a comparison is a value: 1 if true, else 0.
                if let Some(op) = self.eat_any(&COMPARISONS) {
                    e = Expr::Bin(op, Box::new(e), Box::new(self.expr(depth + 1)?));
                }
                if !self.eat(")") {
                    return Err("missing ')'".into());
                }
                Ok(e)
            }
            Some(Tok::Sym(s)) => Err(format!("unexpected '{s}'")),
            None => Err("unexpected end of rule".into()),
        }
    }
}

const COMPARISONS: [&str; 6] = ["==", "!=", "<=", ">=", "<", ">"];

fn parse_rules(text: &str) -> Result<Vec<Rule>, String> {
    if text.len() > MAX_RULE_BYTES {
        return Err(format!("rules are longer than {MAX_RULE_BYTES} bytes"));
    }
    let mut rules = Vec::new();
    for part in text.split([';', '\n']).map(str::trim).filter(|p| !p.is_empty()) {
        let toks = lex(part).map_err(|e| format!("in '{part}': {e}"))?;
        let mut p = Parser { toks, pos: 0 };
        let left = p.expr(0).map_err(|e| format!("in '{part}': {e}"))?;
        let Some(op) = p.eat_any(&COMPARISONS) else {
            return Err(format!("'{part}' needs '==', '!=', '<', '<=', '>' or '>='"));
        };
        let right = p.expr(0).map_err(|e| format!("in '{part}': {e}"))?;
        if p.pos != p.toks.len() {
            return Err(format!("unexpected text at the end of '{part}'"));
        }
        rules.push(Rule {
            text: part.to_string(),
            left,
            right,
            op,
        });
    }
    if rules.is_empty() {
        return Err("give at least one rule, e.g. 'OUT == A & B'".into());
    }
    Ok(rules)
}

fn low_bits(x: i128, n: i128) -> i128 {
    let n = n.clamp(0, 126);
    x.rem_euclid(1i128 << n)
}

fn eval(e: &Expr, vars: &BTreeMap<String, i128>) -> Result<i128, String> {
    Ok(match e {
        Expr::Num(n) => *n,
        Expr::Pin(n) => *vars
            .get(&n.to_ascii_uppercase())
            .ok_or_else(|| format!("unknown pin '{n}'"))?,
        Expr::Unary(op, x) => {
            let v = eval(x, vars)?;
            match op {
                '-' => v.saturating_neg(),
                '~' => !v,
                _ => i128::from(v == 0),
            }
        }
        Expr::Bin(op, a, b) => {
            let (a, b) = (eval(a, vars)?, eval(b, vars)?);
            match *op {
                "+" => a.saturating_add(b),
                "-" => a.saturating_sub(b),
                "*" => a.saturating_mul(b),
                "/" => a.checked_div(b).ok_or("division by zero")?,
                "%" => a.checked_rem(b).ok_or("division by zero")?,
                "&" => a & b,
                "|" => a | b,
                "^" => a ^ b,
                "<<" => a.checked_shl(b.clamp(0, 127) as u32).unwrap_or(0),
                ">>" => a >> b.clamp(0, 127),
                cmp => i128::from(holds(cmp, a, b)),
            }
        }
        Expr::Call(f, args) => {
            let v: Vec<i128> = args.iter().map(|a| eval(a, vars)).collect::<Result<_, _>>()?;
            let arg = |i: usize| v.get(i).copied().unwrap_or(0);
            let arity = |n: usize| {
                if v.len() == n {
                    Ok(())
                } else {
                    Err(format!("{f}() takes {n} argument(s)"))
                }
            };
            match f.as_str() {
                "min" => v.iter().copied().min().ok_or("min() needs arguments")?,
                "max" => v.iter().copied().max().ok_or("max() needs arguments")?,
                "abs" => {
                    arity(1)?;
                    arg(0).saturating_abs()
                }
                "wrap" => {
                    arity(2)?;
                    low_bits(arg(0), arg(1))
                }
                "bit" => {
                    arity(2)?;
                    (arg(0) >> arg(1).clamp(0, 127)) & 1
                }
                "bits" => {
                    arity(3)?;
                    low_bits(arg(0) >> arg(1).clamp(0, 127), arg(2))
                }
                "signed" => {
                    arity(2)?;
                    let n = arg(1).clamp(1, 126);
                    let x = low_bits(arg(0), n);
                    if x >> (n - 1) == 1 { x - (1i128 << n) } else { x }
                }
                "ones" => {
                    arity(1)?;
                    i128::from(arg(0).count_ones())
                }
                "select" => {
                    arity(3)?;
                    if arg(0) != 0 { arg(1) } else { arg(2) }
                }
                other => {
                    return Err(format!(
                        "unknown function '{other}'; use wrap, bit, bits, signed, ones, select, min, max or abs"
                    ));
                }
            }
        }
    })
}

fn holds(op: &str, l: i128, r: i128) -> bool {
    match op {
        "==" => l == r,
        "!=" => l != r,
        "<" => l < r,
        "<=" => l <= r,
        ">" => l > r,
        _ => l >= r,
    }
}

/// Parsed rules, ready to check against pin values.
#[derive(Clone, Debug, PartialEq)]
pub struct Rules(Vec<Rule>);

impl Rules {
    /// Parses `text`.
    ///
    /// # Errors
    /// What is wrong with the text, and where.
    pub fn parse(text: &str) -> Result<Rules, String> {
        parse_rules(text).map(Rules)
    }

    /// Checks every rule with these pin values (upper-case names). `Ok(None)`
    /// if all hold, `Ok(Some(message))` for the first that does not.
    ///
    /// # Errors
    /// An unknown pin or function, or a division by zero.
    pub fn check(&self, vars: &BTreeMap<String, i128>) -> Result<Option<String>, String> {
        for r in &self.0 {
            let (l, rv) = (eval(&r.left, vars)?, eval(&r.right, vars)?);
            if !holds(r.op, l, rv) {
                return Ok(Some(format!("{} is false: left side = {l}, right side = {rv}", r.text)));
            }
        }
        Ok(None)
    }

    /// Checks that every pin the rules name is in `pins` (upper case).
    ///
    /// # Errors
    /// The first unknown name, with the list of pins.
    pub fn check_names(&self, pins: &[String], chip: &str) -> Result<(), String> {
        let probe: BTreeMap<String, i128> = pins.iter().map(|n| (n.clone(), 1)).collect();
        for r in &self.0 {
            for side in [&r.left, &r.right] {
                if let Err(e) = eval(side, &probe)
                    && e.starts_with("unknown pin")
                {
                    return Err(format!("in '{}': {e} (pins of {chip}: {})", r.text, pins.join(", ")));
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vars(pairs: &[(&str, i128)]) -> BTreeMap<String, i128> {
        pairs.iter().map(|(k, v)| (k.to_string(), *v)).collect()
    }

    fn value(s: &str) -> i128 {
        let r = parse_rules(&format!("{s} == 0")).expect("parse");
        eval(&r[0].left, &vars(&[])).expect("eval")
    }

    #[test]
    fn parses_and_evaluates() {
        let rules = parse_rules("S + 256*COUT == X + Y + CIN; COUT <= 1").expect("parse");
        assert_eq!(rules.len(), 2);
        let v = vars(&[("S", 0xFE), ("COUT", 1), ("X", 0xFF), ("Y", 0xFF), ("CIN", 0)]);
        let r = &rules[0];
        assert_eq!(eval(&r.left, &v), eval(&r.right, &v));
    }

    #[test]
    fn precedence_is_c_like() {
        assert_eq!(value("1 + 2 * 3"), 7);
        assert_eq!(value("1 | 2 & 3"), 3);
        assert_eq!(value("1 << 2 + 1"), 8);
        assert_eq!(value("0xF0 ^ 0xFF"), 0x0F);
        assert_eq!(value("-(2 - 5) * 2"), 6);
        assert_eq!(value("~0 & 0xF"), 15);
        assert_eq!(value("!5 + !0"), 1);
        assert_eq!(value("(3 < 5) + (2 == 2) + (1 > 4)"), 2);
    }

    #[test]
    fn functions() {
        assert_eq!(value("wrap(256 + 3, 8)"), 3);
        assert_eq!(value("wrap(-1, 8)"), 255);
        assert_eq!(value("bit(0b100, 2)"), 1);
        assert_eq!(value("bits(0xABCD, 4, 8)"), 0xBC);
        assert_eq!(value("signed(0xFF, 8)"), -1);
        assert_eq!(value("signed(0x7F, 8)"), 127);
        assert_eq!(value("ones(0b1011)"), 3);
        assert_eq!(value("select(2, 10, 20) + select(0, 1, 2)"), 12);
        assert_eq!(value("min(3, 2, 7) + max(1, 4)"), 6);
    }

    #[test]
    fn single_equals_gets_a_hint() {
        let e = parse_rules("Y = X").expect_err("single =");
        assert!(e.contains("use '=='"), "{e}");
        assert!(e.contains("column 3"), "{e}");
    }

    #[test]
    fn bad_rules_are_explained() {
        assert!(parse_rules("X + 1").is_err());
        assert!(parse_rules("X == (1").is_err());
        assert!(parse_rules("").is_err());
        let r = parse_rules("foo(X) == 1").expect("parse");
        assert!(eval(&r[0].left, &vars(&[("X", 1)])).is_err());
        let r = parse_rules("X / 0 == 1").expect("parse");
        assert!(eval(&r[0].left, &vars(&[("X", 1)])).is_err());
    }
}
