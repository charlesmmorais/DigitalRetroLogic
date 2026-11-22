//! Lexer and parser of `.drl` (and `.dbl`) text into a syntax tree.

use std::fmt;

/// Largest source accepted, in bytes.
pub const MAX_SOURCE_BYTES: usize = 4 * 1024 * 1024;
/// Deepest nesting of calls and joins in one expression.
pub const MAX_EXPR_DEPTH: usize = 64;
/// Most items in one `data=[...]` list.
pub const MAX_DATA_ITEMS: usize = 1 << 20;

/// A problem in a source, with its 1-based line (0: not tied to a line).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FormatError {
    /// Line.
    pub line: usize,
    /// What is wrong and how to fix it.
    pub message: String,
}

impl fmt::Display for FormatError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.line == 0 {
            write!(f, "error: {}", self.message)
        } else {
            write!(f, "{}: error: {}", self.line, self.message)
        }
    }
}

impl std::error::Error for FormatError {}

pub(crate) fn err(line: usize, message: impl Into<String>) -> FormatError {
    FormatError {
        line,
        message: message.into(),
    }
}

// ------------------------------------------------------------------------
// Lexer
// ------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq)]
enum Tok {
    Word(String),
    Str(String),
    LParen,
    RParen,
    LBracket,
    RBracket,
    LBrace,
    RBrace,
    Comma,
    Eq,
    Dot,
    Colon,
    Arrow,
    Minus,
    Newline,
}

#[derive(Clone, Debug)]
struct Token {
    tok: Tok,
    line: usize,
}

fn word_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

fn lex(src: &str) -> Result<Vec<Token>, FormatError> {
    let chars: Vec<char> = src.chars().collect();
    let mut out = Vec::new();
    let (mut line, mut depth, mut i) = (1usize, 0i32, 0usize);
    let push = |out: &mut Vec<Token>, tok: Tok, line: usize| out.push(Token { tok, line });
    while let Some(&c) = chars.get(i) {
        match c {
            '\n' => {
                if depth <= 0 {
                    push(&mut out, Tok::Newline, line);
                }
                line += 1;
                i += 1;
            }
            c if c.is_whitespace() => i += 1,
            '#' => {
                while chars.get(i).is_some_and(|&c| c != '\n') {
                    i += 1;
                }
            }
            '/' if chars.get(i + 1) == Some(&'/') => {
                while chars.get(i).is_some_and(|&c| c != '\n') {
                    i += 1;
                }
            }
            '"' => {
                let mut s = String::new();
                i += 1;
                loop {
                    match chars.get(i) {
                        Some('"') => break,
                        Some('\n') | None => return Err(err(line, "unterminated quoted name")),
                        Some(&c) => s.push(c),
                    }
                    i += 1;
                }
                i += 1;
                push(&mut out, Tok::Str(s), line);
            }
            '(' | '[' | '{' => {
                depth += 1;
                let t = match c {
                    '(' => Tok::LParen,
                    '[' => Tok::LBracket,
                    _ => Tok::LBrace,
                };
                push(&mut out, t, line);
                i += 1;
            }
            ')' | ']' | '}' => {
                depth -= 1;
                let t = match c {
                    ')' => Tok::RParen,
                    ']' => Tok::RBracket,
                    _ => Tok::RBrace,
                };
                push(&mut out, t, line);
                i += 1;
            }
            ',' => {
                push(&mut out, Tok::Comma, line);
                i += 1;
            }
            '=' => {
                push(&mut out, Tok::Eq, line);
                i += 1;
            }
            '.' => {
                push(&mut out, Tok::Dot, line);
                i += 1;
            }
            ':' => {
                push(&mut out, Tok::Colon, line);
                i += 1;
            }
            '-' if chars.get(i + 1) == Some(&'>') => {
                push(&mut out, Tok::Arrow, line);
                i += 2;
            }
            '-' => {
                push(&mut out, Tok::Minus, line);
                i += 1;
            }
            c if word_char(c) => {
                let mut s = String::new();
                while let Some(&c) = chars.get(i) {
                    // A word may contain '-' (RAM-64K, 8-16BIT) but stops at "->".
                    let dash = c == '-' && chars.get(i + 1).is_some_and(|&n| word_char(n));
                    if !(word_char(c) || dash) {
                        break;
                    }
                    s.push(c);
                    i += 1;
                }
                push(&mut out, Tok::Word(s), line);
            }
            other => return Err(err(line, format!("unexpected character '{other}'"))),
        }
    }
    push(&mut out, Tok::Newline, line);
    Ok(out)
}

// ------------------------------------------------------------------------
// Syntax tree
// ------------------------------------------------------------------------

/// A chip as written.
#[derive(Clone, Debug)]
pub struct ChipAst {
    /// Name as written.
    pub name: String,
    /// Line of `chip`.
    pub line: usize,
    /// Line of `end`.
    pub end_line: usize,
    /// Input ports.
    pub inputs: Vec<PortAst>,
    /// Output ports.
    pub outputs: Vec<PortAst>,
    /// Statements other than ports.
    pub stmts: Vec<Stmt>,
    /// Every call in the chip; [`Expr::Call`] indexes it.
    pub calls: Vec<Call>,
    /// `delay T` or `delay rise T fall T`: default delay of the built-ins
    /// placed in this chip (times as written, e.g. `10ns`), and its line.
    pub delay: Option<(String, String, usize)>,
}

/// `NAME[:width]` in an `in`/`out` line.
#[derive(Clone, Debug)]
pub struct PortAst {
    /// Name.
    pub name: String,
    /// Width (1 if not given).
    pub width: u32,
    /// Line.
    pub line: usize,
}

/// A statement.
#[derive(Clone, Debug)]
pub enum Stmt {
    /// `name = expr`.
    Assign {
        /// Left side.
        name: String,
        /// Right side.
        expr: Expr,
        /// Line.
        line: usize,
    },
    /// `CHIP(args)` on its own.
    Place {
        /// Index into [`ChipAst::calls`].
        call: usize,
        /// Line.
        line: usize,
    },
    /// `wire expr -> target`.
    Wire {
        /// Source.
        expr: Expr,
        /// Output pin, or `chip.INPUT`.
        target: SignalRef,
        /// Line.
        line: usize,
    },
}

/// An expression.
#[derive(Clone, Debug)]
pub enum Expr {
    /// A placed chip (index into [`ChipAst::calls`]).
    Call(usize),
    /// A signal.
    Signal(SignalRef),
    /// A number, with its width if written.
    Const {
        /// Value.
        value: u64,
        /// `:n`.
        width: Option<u32>,
        /// Line.
        line: usize,
    },
    /// `{a, b, ...}`: the first in the most significant bits.
    Join(Vec<Expr>, usize),
}

/// `name`, `chip.PIN`, `chip.0`, each optionally `[hi:lo]` or `[bit]`.
#[derive(Clone, Debug)]
pub struct SignalRef {
    /// Name.
    pub name: String,
    /// Output picked by name or position.
    pub pin: Option<PinSel>,
    /// `[hi:lo]` (both inclusive) or `[bit]` (hi == lo).
    pub slice: Option<(u32, u32)>,
    /// Line.
    pub line: usize,
}

/// Which output of a chip.
#[derive(Clone, Debug)]
pub enum PinSel {
    /// By name.
    Name(String),
    /// By position, 0 = first.
    Index(usize),
}

/// A chip placed by a call.
#[derive(Clone, Debug)]
pub struct Call {
    /// Chip name as written.
    pub chip: String,
    /// Arguments.
    pub args: Vec<Arg>,
    /// `with` options.
    pub options: Vec<Opt>,
    /// Line.
    pub line: usize,
}

/// One argument.
#[derive(Clone, Debug)]
pub struct Arg {
    /// `PIN=` if named.
    pub name: Option<String>,
    /// The value; `None` for `_` (unconnected).
    pub value: Option<Expr>,
}

/// `name=value` after `with`.
#[derive(Clone, Debug)]
pub struct Opt {
    /// Name.
    pub name: String,
    /// Value.
    pub value: OptValue,
    /// Line.
    pub line: usize,
}

/// An option value.
#[derive(Clone, Debug)]
pub enum OptValue {
    /// A word (`A`, `500ns`).
    Word(String),
    /// An integer.
    Int(i128),
    /// `[...]` integers.
    List(Vec<i128>),
}

/// Parses a number: decimal, `0x` hex or `0b` binary, `_` between digits.
pub fn parse_number(w: &str) -> Option<u64> {
    let w = w.replace('_', "");
    let lower = w.to_ascii_lowercase();
    if let Some(h) = lower.strip_prefix("0x") {
        u64::from_str_radix(h, 16).ok()
    } else if let Some(b) = lower.strip_prefix("0b") {
        u64::from_str_radix(b, 2).ok()
    } else {
        lower.parse().ok()
    }
}

// ------------------------------------------------------------------------
// Parser
// ------------------------------------------------------------------------

struct Parser {
    toks: Vec<Token>,
    pos: usize,
    calls: Vec<Call>,
}

fn describe(t: &Tok) -> String {
    match t {
        Tok::Word(w) => format!("'{w}'"),
        Tok::Str(s) => format!("\"{s}\""),
        Tok::LParen => "'('".into(),
        Tok::RParen => "')'".into(),
        Tok::LBracket => "'['".into(),
        Tok::RBracket => "']'".into(),
        Tok::LBrace => "'{'".into(),
        Tok::RBrace => "'}'".into(),
        Tok::Comma => "','".into(),
        Tok::Eq => "'='".into(),
        Tok::Dot => "'.'".into(),
        Tok::Colon => "':'".into(),
        Tok::Arrow => "'->'".into(),
        Tok::Minus => "'-'".into(),
        Tok::Newline => "end of line".into(),
    }
}

impl Parser {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.pos).map(|t| &t.tok)
    }

    fn peek_at(&self, k: usize) -> Option<&Tok> {
        self.toks.get(self.pos + k).map(|t| &t.tok)
    }

    fn line(&self) -> usize {
        self.toks
            .get(self.pos)
            .or_else(|| self.toks.last())
            .map_or(0, |t| t.line)
    }

    fn next(&mut self) -> Option<Tok> {
        let t = self.toks.get(self.pos).map(|t| t.tok.clone());
        self.pos += 1;
        t
    }

    fn eat(&mut self, t: &Tok) -> bool {
        if self.peek() == Some(t) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn expect(&mut self, t: &Tok, what: &str) -> Result<(), FormatError> {
        if self.eat(t) {
            Ok(())
        } else {
            let line = self.line();
            let found = self.peek().map_or_else(|| "end of file".into(), describe);
            Err(err(line, format!("expected {what}, found {found}")))
        }
    }

    fn skip_newlines(&mut self) {
        while self.eat(&Tok::Newline) {}
    }

    fn name(&mut self, what: &str) -> Result<String, FormatError> {
        let line = self.line();
        match self.next() {
            Some(Tok::Word(w) | Tok::Str(w)) => Ok(w),
            other => Err(err(
                line,
                format!(
                    "expected {what}, found {}",
                    other.as_ref().map_or_else(|| "end of file".into(), describe)
                ),
            )),
        }
    }

    fn int(&mut self, what: &str) -> Result<u64, FormatError> {
        let line = self.line();
        let w = self.name(what)?;
        parse_number(&w).ok_or_else(|| err(line, format!("expected {what}, found '{w}'")))
    }

    fn file(&mut self) -> Result<Vec<ChipAst>, FormatError> {
        let mut chips = Vec::new();
        self.skip_newlines();
        while self.peek().is_some() {
            let line = self.line();
            match self.next() {
                Some(Tok::Word(w)) if w.eq_ignore_ascii_case("chip") => chips.push(self.chip(line)?),
                other => {
                    return Err(err(
                        line,
                        format!(
                            "expected 'chip', found {}",
                            other.as_ref().map_or_else(|| "end of file".into(), describe)
                        ),
                    ));
                }
            }
            self.skip_newlines();
        }
        Ok(chips)
    }

    fn chip(&mut self, line: usize) -> Result<ChipAst, FormatError> {
        let name = self.name("a chip name")?;
        self.expect(&Tok::Newline, "end of line after the chip name")?;
        self.calls.clear();
        let mut chip = ChipAst {
            name,
            line,
            end_line: line,
            inputs: Vec::new(),
            outputs: Vec::new(),
            stmts: Vec::new(),
            calls: Vec::new(),
            delay: None,
        };
        loop {
            self.skip_newlines();
            let line = self.line();
            let Some(tok) = self.peek().cloned() else {
                return Err(err(chip.line, format!("chip '{}' has no 'end'", chip.name)));
            };
            if let Tok::Word(w) = &tok {
                let kw = w.to_ascii_lowercase();
                let next_is_eq = self.peek_at(1) == Some(&Tok::Eq);
                if !next_is_eq {
                    match kw.as_str() {
                        "end" => {
                            self.pos += 1;
                            chip.end_line = line;
                            break;
                        }
                        "chip" => return Err(err(line, format!("chip '{}' has no 'end'", chip.name))),
                        "in" | "out" => {
                            self.pos += 1;
                            let ports = self.ports()?;
                            if kw == "in" {
                                chip.inputs.extend(ports);
                            } else {
                                chip.outputs.extend(ports);
                            }
                            self.end_stmt()?;
                            continue;
                        }
                        "delay" => {
                            self.pos += 1;
                            let first = self.name("a time such as 10ns, or 'rise'")?;
                            let (rise, fall) = if first.eq_ignore_ascii_case("rise") {
                                let rise = self.name("the rise time")?;
                                let kw = self.name("'fall'")?;
                                if !kw.eq_ignore_ascii_case("fall") {
                                    return Err(err(line, "write 'delay rise 9ns fall 10ns'"));
                                }
                                (rise, self.name("the fall time")?)
                            } else {
                                (first.clone(), first)
                            };
                            if chip.delay.is_some() {
                                return Err(err(line, "the chip already has a delay"));
                            }
                            chip.delay = Some((rise, fall, line));
                            self.end_stmt()?;
                            continue;
                        }
                        "colour" | "color" => {
                            self.pos += 1;
                            self.name("a colour")?;
                            self.end_stmt()?;
                            continue;
                        }
                        "wire" => {
                            self.pos += 1;
                            let expr = self.expr(0)?;
                            self.expect(&Tok::Arrow, "'->'")?;
                            let target = self.signal()?;
                            chip.stmts.push(Stmt::Wire { expr, target, line });
                            self.end_stmt()?;
                            continue;
                        }
                        _ => {}
                    }
                }
            }
            // name = expr [with ...]   or   CALL(...) [with ...]
            if matches!(tok, Tok::Word(_) | Tok::Str(_)) && self.peek_at(1) == Some(&Tok::Eq) {
                let name = self.name("a name")?;
                self.pos += 1; // '='
                let expr = self.expr(0)?;
                self.options_for(&expr)?;
                chip.stmts.push(Stmt::Assign { name, expr, line });
            } else {
                let expr = self.expr(0)?;
                let Expr::Call(call) = expr else {
                    return Err(err(
                        line,
                        "a statement is 'name = ...', 'OUT = ...', 'wire ... -> ...' or a chip call",
                    ));
                };
                self.options_for(&Expr::Call(call))?;
                chip.stmts.push(Stmt::Place { call, line });
            }
            self.end_stmt()?;
        }
        chip.calls = std::mem::take(&mut self.calls);
        Ok(chip)
    }

    fn end_stmt(&mut self) -> Result<(), FormatError> {
        if self.peek().is_none() {
            return Ok(());
        }
        self.expect(&Tok::Newline, "end of line")
    }

    fn ports(&mut self) -> Result<Vec<PortAst>, FormatError> {
        let mut ports = Vec::new();
        loop {
            let line = self.line();
            let name = self.name("a pin name")?;
            let width = if self.eat(&Tok::Colon) {
                let w = self.int("a width")?;
                u32::try_from(w).unwrap_or(0)
            } else {
                1
            };
            ports.push(PortAst { name, width, line });
            if !self.eat(&Tok::Comma) {
                return Ok(ports);
            }
        }
    }

    fn options_for(&mut self, expr: &Expr) -> Result<(), FormatError> {
        let is_with = matches!(self.peek(), Some(Tok::Word(w)) if w.eq_ignore_ascii_case("with"));
        if !is_with {
            return Ok(());
        }
        let line = self.line();
        self.pos += 1;
        let Expr::Call(i) = expr else {
            return Err(err(line, "'with' options belong to a chip call"));
        };
        let mut opts = Vec::new();
        loop {
            let line = self.line();
            let name = self.name("an option name")?;
            self.expect(&Tok::Eq, "'=' after the option name")?;
            let value = if self.eat(&Tok::LBracket) {
                let mut items = Vec::new();
                if !self.eat(&Tok::RBracket) {
                    loop {
                        items.push(self.signed_int()?);
                        if items.len() > MAX_DATA_ITEMS {
                            return Err(err(line, format!("more than {MAX_DATA_ITEMS} items in a list")));
                        }
                        if self.eat(&Tok::RBracket) {
                            break;
                        }
                        self.expect(&Tok::Comma, "',' or ']'")?;
                    }
                }
                OptValue::List(items)
            } else if self.peek() == Some(&Tok::Minus) {
                OptValue::Int(self.signed_int()?)
            } else {
                let w = self.name("an option value")?;
                match parse_number(&w) {
                    Some(n) => OptValue::Int(i128::from(n)),
                    None => OptValue::Word(w),
                }
            };
            opts.push(Opt { name, value, line });
            if !self.eat(&Tok::Comma) {
                break;
            }
        }
        if let Some(c) = self.calls.get_mut(*i) {
            c.options.extend(opts);
        }
        Ok(())
    }

    fn signed_int(&mut self) -> Result<i128, FormatError> {
        let neg = self.eat(&Tok::Minus);
        let v = i128::from(self.int("a number")?);
        Ok(if neg { -v } else { v })
    }

    fn expr(&mut self, depth: usize) -> Result<Expr, FormatError> {
        let line = self.line();
        if depth > MAX_EXPR_DEPTH {
            return Err(err(line, "expression is nested too deeply"));
        }
        if self.eat(&Tok::LBrace) {
            let mut parts = Vec::new();
            loop {
                parts.push(self.expr(depth + 1)?);
                if self.eat(&Tok::RBrace) {
                    break;
                }
                self.expect(&Tok::Comma, "',' or '}'")?;
            }
            return Ok(Expr::Join(parts, line));
        }
        let is_call = matches!(self.peek(), Some(Tok::Word(_) | Tok::Str(_))) && self.peek_at(1) == Some(&Tok::LParen);
        if is_call {
            let chip = self.name("a chip name")?;
            self.pos += 1; // '('
            let mut args = Vec::new();
            if !self.eat(&Tok::RParen) {
                loop {
                    let named =
                        matches!(self.peek(), Some(Tok::Word(_) | Tok::Str(_))) && self.peek_at(1) == Some(&Tok::Eq);
                    let name = if named {
                        let n = self.name("a pin name")?;
                        self.pos += 1;
                        Some(n)
                    } else {
                        None
                    };
                    let value = if self.peek() == Some(&Tok::Word("_".into())) {
                        self.pos += 1;
                        None
                    } else {
                        Some(self.expr(depth + 1)?)
                    };
                    args.push(Arg { name, value });
                    if self.eat(&Tok::RParen) {
                        break;
                    }
                    self.expect(&Tok::Comma, "',' or ')'")?;
                }
            }
            self.calls.push(Call {
                chip,
                args,
                options: Vec::new(),
                line,
            });
            return Ok(Expr::Call(self.calls.len() - 1));
        }
        if let Some(Tok::Word(w)) = self.peek()
            && w.starts_with(|c: char| c.is_ascii_digit())
        {
            let w = w.clone();
            self.pos += 1;
            let value = parse_number(&w).ok_or_else(|| err(line, format!("'{w}' is not a number")))?;
            let width = if self.eat(&Tok::Colon) {
                Some(u32::try_from(self.int("a width")?).unwrap_or(0))
            } else {
                None
            };
            return Ok(Expr::Const { value, width, line });
        }
        Ok(Expr::Signal(self.signal()?))
    }

    fn signal(&mut self) -> Result<SignalRef, FormatError> {
        let line = self.line();
        let name = self.name("a signal")?;
        let pin = if self.eat(&Tok::Dot) {
            let line = self.line();
            match self.next() {
                Some(Tok::Word(w)) if w.chars().all(|c| c.is_ascii_digit()) => {
                    Some(PinSel::Index(w.parse().map_err(|_| err(line, "bad output index"))?))
                }
                Some(Tok::Word(w) | Tok::Str(w)) => Some(PinSel::Name(w)),
                _ => return Err(err(line, "expected an output name after '.'")),
            }
        } else {
            None
        };
        let slice = if self.eat(&Tok::LBracket) {
            let hi = u32::try_from(self.int("a bit number")?).unwrap_or(u32::MAX);
            let lo = if self.eat(&Tok::Colon) {
                u32::try_from(self.int("a bit number")?).unwrap_or(u32::MAX)
            } else {
                hi
            };
            self.expect(&Tok::RBracket, "']'")?;
            if lo > hi {
                return Err(err(line, format!("write slices high bit first: [{lo}:{hi}]")));
            }
            Some((hi, lo))
        } else {
            None
        };
        Ok(SignalRef { name, pin, slice, line })
    }
}

/// Parses a whole source into chips.
pub fn parse(src: &str) -> Result<Vec<ChipAst>, FormatError> {
    if src.len() > MAX_SOURCE_BYTES {
        return Err(err(0, format!("the source is larger than {MAX_SOURCE_BYTES} bytes")));
    }
    let toks = lex(src)?;
    Parser {
        toks,
        pos: 0,
        calls: Vec::new(),
    }
    .file()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_a_chip() {
        let src = "# adder\nchip HALF\n  in A, B:8\n  out S\n  h = XOR(A, B[0])\n  S = h\n  wire NOT(A) -> S\n  r = ROM(B) with data=[1, -2, 0x3]\nend\n";
        let chips = parse(src).expect("parse");
        let c = chips.first().expect("one chip");
        assert_eq!((c.name.as_str(), c.inputs.len(), c.outputs.len()), ("HALF", 2, 1));
        assert_eq!(c.inputs.get(1).map(|p| p.width), Some(8));
        assert_eq!(c.stmts.len(), 4);
        assert_eq!(c.calls.len(), 3);
        assert_eq!((c.line, c.end_line), (2, 9));
        assert!(
            matches!(&c.calls.get(2).expect("rom").options[..], [Opt { value: OptValue::List(v), .. }] if v == &[1, -2, 3])
        );
    }

    #[test]
    fn joins_slices_and_dbl_names() {
        let src = "chip J\n in A:8\n out Y:16\n Y = {A[7:4], 0:4, \"8-4BIT\"(A)}\n m = 8-16BIT(0, A)\nend";
        let chips = parse(src).expect("parse");
        let c = chips.first().expect("chip");
        assert_eq!(c.calls.first().map(|k| k.chip.as_str()), Some("8-4BIT"));
        assert_eq!(c.calls.get(1).map(|k| k.chip.as_str()), Some("8-16BIT"));
    }

    #[test]
    fn errors_have_lines() {
        let e = parse("chip X\n in A\n out = \nend").expect_err("bad");
        assert_eq!(e.line, 3);
        let e = parse("chip X\n in A\n").expect_err("no end");
        assert!(e.message.contains("no 'end'"), "{e}");
        let e = parse("chip X\n Y = A[0:3]\nend").expect_err("slice order");
        assert!(e.message.contains("high bit first"), "{e}");
    }
}
