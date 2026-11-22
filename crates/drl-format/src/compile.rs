//! Compiling parsed chips into [`ChipDef`]s.
//!
//! Names may be used before the line that defines them (that is how
//! feedback is written), chips in one batch of sources may use each other in
//! any order, and widths of built-ins follow their arguments.

use std::collections::{HashMap, HashSet};

use drl_core::builtins::{self, Builtin, Delay, Kind, Options, Spec, Width};
use drl_core::design::{ChipDef, ChipRef, Instance, LocalNet, Pin, Sig};
use drl_core::{Library, Logic, MAX_WIDTH, mask};

use crate::dbl;
use crate::parse::{Call, ChipAst, Expr, FormatError, OptValue, PinSel, SignalRef, Stmt, err, parse};

/// Which language a source is written in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Hash)]
pub enum Dialect {
    /// `.drl`: DRL's built-ins; unconnected inputs float (`z`).
    #[default]
    Drl,
    /// `.dbl`: DBL's built-ins (NAND, splits, RAM-64K, ...); unconnected
    /// inputs read 0, as in DBL.
    Dbl,
}

impl Dialect {
    /// Built-ins of this dialect: primitives, then (in `.drl`) the parts of `drl-parts`.
    pub fn builtins(self) -> impl Iterator<Item = &'static Spec> {
        let (prims, parts): (&'static [Spec], &'static [Spec]) = match self {
            Dialect::Drl => (builtins::DRL, drl_parts::SPECS),
            Dialect::Dbl => (dbl::DBL, &[]),
        };
        prims.iter().chain(parts)
    }

    /// A built-in of this dialect by name (case-insensitive).
    pub fn lookup(self, name: &str) -> Option<&'static Spec> {
        match self {
            Dialect::Drl => builtins::lookup(builtins::DRL, name).or_else(|| builtins::lookup(drl_parts::SPECS, name)),
            Dialect::Dbl => builtins::lookup(dbl::DBL, name),
        }
    }

    /// The dialect of a file, by its extension (`.drl` or `.dbl`).
    pub fn of_file(name: &str) -> Option<Dialect> {
        let lower = name.to_ascii_lowercase();
        if lower.ends_with(".drl") {
            Some(Dialect::Drl)
        } else if lower.ends_with(".dbl") {
            Some(Dialect::Dbl)
        } else {
            None
        }
    }
}

/// One source to compile.
#[derive(Clone, Copy, Debug)]
pub struct Unit<'a> {
    /// Its language.
    pub dialect: Dialect,
    /// Its text.
    pub text: &'a str,
}

/// Where a chip is in its source.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChipSpan {
    /// Chip name (upper case).
    pub name: String,
    /// Line of `chip`.
    pub first_line: usize,
    /// Line of `end`.
    pub end_line: usize,
}

/// What compiling one unit gave.
#[derive(Clone, Debug, Default)]
pub struct UnitResult {
    /// Chips that compiled, in source order.
    pub chips: Vec<ChipDef>,
    /// Every chip of the source and where it is.
    pub spans: Vec<ChipSpan>,
    /// Problems, by line.
    pub errors: Vec<FormatError>,
}

/// Compiles one source on top of `lib`. Chips in the source replace library
/// chips of the same name.
pub fn compile(src: &str, lib: &Library, dialect: Dialect) -> Result<Vec<ChipDef>, Vec<FormatError>> {
    let mut r = compile_units(&[Unit { dialect, text: src }], lib);
    let r = r.pop().unwrap_or_default();
    if r.errors.is_empty() {
        Ok(r.chips)
    } else {
        Err(r.errors)
    }
}

#[derive(Clone)]
enum Done {
    NotYet,
    Busy,
    Ok(Box<ChipDef>),
    Failed,
}

/// Compiles several sources together: chips may use chips of any of them,
/// in any order, and chips of `lib`.
pub fn compile_units(units: &[Unit<'_>], lib: &Library) -> Vec<UnitResult> {
    let mut results: Vec<UnitResult> = units.iter().map(|_| UnitResult::default()).collect();
    let mut asts: Vec<Vec<ChipAst>> = Vec::with_capacity(units.len());
    for (u, r) in units.iter().zip(results.iter_mut()) {
        match parse(u.text) {
            Ok(chips) => asts.push(chips),
            Err(e) => {
                r.errors.push(e);
                asts.push(Vec::new());
            }
        }
    }
    // Index every chip by name.
    let mut index: HashMap<String, (usize, usize)> = HashMap::new();
    let mut state: Vec<Vec<Done>> = asts.iter().map(|a| vec![Done::NotYet; a.len()]).collect();
    for (ui, chips) in asts.iter().enumerate() {
        let dialect = units.get(ui).map_or(Dialect::Drl, |u| u.dialect);
        for (ci, c) in chips.iter().enumerate() {
            let upper = c.name.to_ascii_uppercase();
            if let Some(r) = results.get_mut(ui) {
                r.spans.push(ChipSpan {
                    name: upper.clone(),
                    first_line: c.line,
                    end_line: c.end_line,
                });
            }
            let mut bad = None;
            if dialect.lookup(&c.name).is_some() {
                bad = Some(format!("'{}' is a built-in chip; choose another name", c.name));
            } else if index.contains_key(&upper) {
                bad = Some(format!("chip '{}' is defined twice", c.name));
            } else if !is_valid_name(&c.name) {
                bad = Some(format!("'{}' is not a usable chip name", c.name));
            }
            match bad {
                Some(m) => {
                    if let Some(r) = results.get_mut(ui) {
                        r.errors.push(err(c.line, m));
                    }
                    if let Some(s) = state.get_mut(ui).and_then(|v| v.get_mut(ci)) {
                        *s = Done::Failed;
                    }
                }
                None => {
                    index.insert(upper, (ui, ci));
                }
            }
        }
    }
    let mut cx = Batch {
        units,
        asts: &asts,
        index: &index,
        lib,
        state,
        results,
    };
    for ui in 0..asts.len() {
        for ci in 0..asts.get(ui).map_or(0, Vec::len) {
            cx.get(ui, ci);
        }
    }
    let Batch { state, mut results, .. } = cx;
    for (ui, chips) in state.into_iter().enumerate() {
        for s in chips {
            if let (Done::Ok(c), Some(r)) = (s, results.get_mut(ui)) {
                r.chips.push(*c);
            }
        }
    }
    for r in &mut results {
        r.errors.sort_by_key(|e| e.line);
    }
    results
}

fn is_valid_name(s: &str) -> bool {
    !s.trim().is_empty() && s.len() <= 64 && !s.contains(['/', '\\', ':', '.'])
}

struct Batch<'a, 'u> {
    units: &'a [Unit<'u>],
    asts: &'a [Vec<ChipAst>],
    index: &'a HashMap<String, (usize, usize)>,
    lib: &'a Library,
    state: Vec<Vec<Done>>,
    results: Vec<UnitResult>,
}

/// A chip a call refers to.
#[derive(Clone, Debug)]
enum Target {
    Builtin(&'static Spec),
    Custom {
        name: String,
        inputs: Vec<Pin>,
        outputs: Vec<Pin>,
    },
}

impl Batch<'_, '_> {
    fn get(&mut self, ui: usize, ci: usize) -> Option<ChipDef> {
        match self.state.get(ui).and_then(|v| v.get(ci)) {
            Some(Done::Ok(c)) => return Some((**c).clone()),
            Some(Done::Busy | Done::Failed) | None => return None,
            Some(Done::NotYet) => {}
        }
        if let Some(s) = self.state.get_mut(ui).and_then(|v| v.get_mut(ci)) {
            *s = Done::Busy;
        }
        let ast = self.asts.get(ui).and_then(|v| v.get(ci))?;
        let dialect = self.units.get(ui).map_or(Dialect::Drl, |u| u.dialect);
        let result = {
            let mut resolve = |name: &str, line: usize| self.resolve(name, line, dialect);
            compile_chip(ast, dialect, &mut resolve)
        };
        let (done, out) = match result {
            Ok(c) => (Done::Ok(Box::new(c.clone())), Some(c)),
            Err(errors) => {
                if let Some(r) = self.results.get_mut(ui) {
                    r.errors.extend(errors);
                }
                (Done::Failed, None)
            }
        };
        if let Some(s) = self.state.get_mut(ui).and_then(|v| v.get_mut(ci)) {
            *s = done;
        }
        out
    }

    fn resolve(&mut self, name: &str, line: usize, dialect: Dialect) -> Result<Target, FormatError> {
        if let Some(spec) = dialect.lookup(name) {
            return Ok(Target::Builtin(spec));
        }
        let upper = name.to_ascii_uppercase();
        if let Some(&(ui, ci)) = self.index.get(&upper) {
            let busy = matches!(self.state.get(ui).and_then(|v| v.get(ci)), Some(Done::Busy));
            if busy {
                return Err(err(line, format!("chip '{name}' contains itself")));
            }
            return match self.get(ui, ci) {
                Some(c) => Ok(Target::Custom {
                    name: c.name,
                    inputs: c.inputs,
                    outputs: c.outputs,
                }),
                None => Err(err(line, format!("chip '{name}' has errors; fix it first"))),
            };
        }
        if let Some(c) = self.lib.get(name) {
            return Ok(Target::Custom {
                name: c.name.clone(),
                inputs: c.inputs.clone(),
                outputs: c.outputs.clone(),
            });
        }
        if dialect == Dialect::Dbl
            && let Some(why) = dbl::unsupported(name)
        {
            return Err(err(line, format!("{name}: {why}")));
        }
        Err(err(
            line,
            format!(
                "unknown chip '{name}': not a built-in, not in this source and not in the project (see list_chips)"
            ),
        ))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WState {
    Unknown,
    Busy,
    Done(u32, u32, usize),
}

#[derive(Clone, Copy)]
enum Sym<'a> {
    In(usize),
    Out(usize),
    Call(usize),
    Alias(&'a Expr),
}

struct Ctx<'a> {
    ast: &'a ChipAst,
    dialect: Dialect,
    def: ChipDef,
    errors: Vec<FormatError>,
    syms: HashMap<&'a str, Sym<'a>>,
    targets: Vec<Option<Target>>,
    widths: Vec<WState>,
    outs: Vec<Vec<LocalNet>>,
    names: Vec<Option<&'a str>>,
    alias_busy: HashSet<&'a str>,
}

fn compile_chip(
    ast: &ChipAst,
    dialect: Dialect,
    resolve: &mut dyn FnMut(&str, usize) -> Result<Target, FormatError>,
) -> Result<ChipDef, Vec<FormatError>> {
    let mut errors = Vec::new();
    let mut port = |p: &crate::parse::PortAst| {
        if p.width == 0 || p.width > MAX_WIDTH {
            errors.push(err(
                p.line,
                format!("pin '{}': widths go from 1 to {MAX_WIDTH}", p.name),
            ));
        }
        Pin::new(p.name.to_ascii_uppercase(), p.width.clamp(1, MAX_WIDTH))
    };
    let inputs: Vec<Pin> = ast.inputs.iter().map(&mut port).collect();
    let outputs: Vec<Pin> = ast.outputs.iter().map(&mut port).collect();
    let mut def = ChipDef::new(ast.name.to_ascii_uppercase(), inputs, outputs);
    if let Some((rise, fall, line)) = &ast.delay {
        let t = |w: &str| duration_ps(&OptValue::Word(w.to_string()));
        match (t(rise), t(fall)) {
            (Some(r), Some(f)) => def.delay = Some(Delay { rise_ps: r, fall_ps: f }),
            _ => errors.push(err(*line, "a delay is a time such as 10ns or 9500ps (up to 4 ms)")),
        }
    }
    let n = ast.calls.len();
    let mut cx = Ctx {
        ast,
        dialect,
        def,
        errors,
        syms: HashMap::new(),
        targets: vec![None; n],
        widths: vec![WState::Unknown; n],
        outs: vec![Vec::new(); n],
        names: vec![None; n],
        alias_busy: HashSet::new(),
    };
    cx.symbols();
    for (i, call) in ast.calls.iter().enumerate() {
        match resolve(&call.chip, call.line) {
            Ok(t) => {
                if let Some(slot) = cx.targets.get_mut(i) {
                    *slot = Some(t);
                }
            }
            Err(e) => cx.errors.push(e),
        }
    }
    if !cx.errors.is_empty() {
        return Err(cx.errors);
    }
    cx.build();
    if cx.errors.is_empty()
        && let Err(e) = cx.def.validate()
    {
        cx.errors.push(err(ast.line, e));
    }
    if cx.errors.is_empty() {
        Ok(cx.def)
    } else {
        Err(cx.errors)
    }
}

impl<'a> Ctx<'a> {
    fn symbols(&mut self) {
        let ast = self.ast;
        let mut seen: HashMap<String, usize> = HashMap::new();
        for (i, p) in ast.inputs.iter().enumerate() {
            if seen.insert(p.name.clone(), p.line).is_some() {
                self.errors
                    .push(err(p.line, format!("pin '{}' is declared twice", p.name)));
            }
            self.syms.insert(&p.name, Sym::In(i));
        }
        for (i, p) in ast.outputs.iter().enumerate() {
            if seen.insert(p.name.clone(), p.line).is_some() {
                self.errors
                    .push(err(p.line, format!("pin '{}' is declared twice", p.name)));
            }
            self.syms.insert(&p.name, Sym::Out(i));
        }
        for s in &ast.stmts {
            let Stmt::Assign { name, expr, line } = s else { continue };
            match self.syms.get(name.as_str()) {
                Some(Sym::Out(_)) => continue, // drives the output
                Some(Sym::In(_)) => {
                    self.errors
                        .push(err(*line, format!("'{name}' is an input; it cannot be assigned")));
                    continue;
                }
                Some(_) => {
                    self.errors.push(err(*line, format!("'{name}' is defined twice")));
                    continue;
                }
                None => {}
            }
            let sym = match expr {
                Expr::Call(i) => {
                    if let Some(slot) = self.names.get_mut(*i) {
                        *slot = Some(name.as_str());
                    }
                    Sym::Call(*i)
                }
                e => Sym::Alias(e),
            };
            self.syms.insert(name.as_str(), sym);
        }
    }

    fn call(&self, i: usize) -> Option<&'a Call> {
        self.ast.calls.get(i)
    }

    /// Input index each argument goes to (`None`: unconnected `_`).
    fn arg_slots(&mut self, i: usize) -> Vec<(usize, Option<&'a Expr>)> {
        let Some(call) = self.call(i) else { return Vec::new() };
        let Some(target) = self.targets.get(i).cloned().flatten() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        let mut next = 0usize;
        for a in &call.args {
            let slot = match &a.name {
                None => {
                    let k = next;
                    next += 1;
                    Some(k)
                }
                Some(n) => {
                    let found = match &target {
                        Target::Builtin(spec) if spec.variadic => {
                            let up = n.to_ascii_uppercase();
                            match up.as_bytes() {
                                [c] if c.is_ascii_uppercase() => Some(usize::from(c - b'A')),
                                _ => None,
                            }
                        }
                        Target::Builtin(spec) => spec.inputs.iter().position(|(p, _)| p.eq_ignore_ascii_case(n)),
                        Target::Custom { inputs, .. } => inputs.iter().position(|p| p.name.eq_ignore_ascii_case(n)),
                    };
                    if found.is_none() {
                        self.errors
                            .push(err(call.line, format!("{} has no input '{n}'", call.chip)));
                    }
                    found
                }
            };
            if let Some(k) = slot {
                out.push((k, a.value.as_ref()));
            }
        }
        out
    }

    /// `(W, A, input count)` of a built-in call, inferred from its arguments.
    fn builtin_widths(&mut self, i: usize) -> Option<(u32, u32, usize)> {
        match self.widths.get(i).copied() {
            Some(WState::Done(w, a, n)) => return Some((w, a, n)),
            Some(WState::Busy) | None => return None,
            Some(WState::Unknown) => {}
        }
        let Some(Target::Builtin(spec)) = self.targets.get(i).cloned().flatten() else {
            return None;
        };
        if let Some(slot) = self.widths.get_mut(i) {
            *slot = WState::Busy;
        }
        let call = self.call(i)?;
        let slots = self.arg_slots(i);
        let n_inputs = if spec.variadic {
            slots.iter().map(|(k, _)| k + 1).max().unwrap_or(0)
        } else {
            spec.inputs.len()
        };
        let opt_int = |name: &str| {
            call.options
                .iter()
                .find(|o| o.name.eq_ignore_ascii_case(name))
                .and_then(|o| match o.value {
                    OptValue::Int(v) => u32::try_from(v).ok(),
                    _ => None,
                })
        };
        let (w, a) = if spec.fixed {
            (spec.default_width, spec.default_addr)
        } else {
            let mut w = opt_int("width");
            if w.is_none() {
                for &(k, e) in &slots {
                    if spec.input_width(k) == Width::Data
                        && let Some(e) = e
                        && let Some(x) = self.expr_width(e)
                    {
                        w = Some(x);
                        break;
                    }
                }
            }
            let mut a = opt_int("addr");
            if a.is_none() && spec.has_addr_width() {
                for &(k, e) in &slots {
                    if spec.input_width(k) == Width::Addr
                        && let Some(e) = e
                    {
                        a = self.expr_width(e);
                    }
                }
            }
            (w.unwrap_or(spec.default_width), a.unwrap_or(spec.default_addr))
        };
        if let Some(slot) = self.widths.get_mut(i) {
            *slot = WState::Done(w, a, n_inputs);
        }
        Some((w, a, n_inputs))
    }

    /// Pins of call `i`.
    fn pins(&mut self, i: usize) -> Option<(Vec<Pin>, Vec<Pin>)> {
        match self.targets.get(i).cloned().flatten()? {
            Target::Custom { inputs, outputs, .. } => Some((inputs, outputs)),
            Target::Builtin(spec) => {
                let (w, a, n) = self.builtin_widths(i)?;
                let b = Builtin {
                    spec,
                    width: w,
                    addr: a,
                    n_inputs: n,
                    options: Options::default(),
                };
                Some((b.inputs(), b.outputs()))
            }
        }
    }

    /// Width of an expression, if it can be known without lowering it.
    fn expr_width(&mut self, e: &'a Expr) -> Option<u32> {
        match e {
            Expr::Call(i) => {
                let (_, outs) = self.pins(*i)?;
                match outs.as_slice() {
                    [p] => Some(p.width),
                    _ => None,
                }
            }
            Expr::Const { width, .. } => *width,
            Expr::Join(parts, _) => parts.iter().map(|p| self.expr_width(p)).sum(),
            Expr::Signal(r) => {
                if let Some((hi, lo)) = r.slice {
                    return Some(hi - lo + 1);
                }
                match self.syms.get(r.name.as_str()).copied()? {
                    Sym::In(k) => self.ast.inputs.get(k).map(|p| p.width),
                    Sym::Out(k) => self.ast.outputs.get(k).map(|p| p.width),
                    Sym::Call(i) => {
                        let (_, outs) = self.pins(i)?;
                        match &r.pin {
                            Some(PinSel::Index(k)) => outs.get(*k).map(|p| p.width),
                            Some(PinSel::Name(n)) => {
                                outs.iter().find(|p| p.name.eq_ignore_ascii_case(n)).map(|p| p.width)
                            }
                            None => match outs.as_slice() {
                                [p] => Some(p.width),
                                _ => None,
                            },
                        }
                    }
                    Sym::Alias(x) => {
                        if !self.alias_busy.insert(r.name.as_str()) {
                            return None;
                        }
                        let w = self.expr_width(x);
                        self.alias_busy.remove(r.name.as_str());
                        w
                    }
                }
            }
        }
    }

    fn build(&mut self) {
        let ast = self.ast;
        let n = ast.calls.len();
        // Output nets of every call.
        for i in 0..n {
            let Some((_, outs)) = self.pins(i) else { continue };
            let base = self.names.get(i).copied().flatten();
            let mut nets = Vec::with_capacity(outs.len());
            for p in &outs {
                let name = match base {
                    Some(b) if outs.len() == 1 => b.to_string(),
                    Some(b) => format!("{b}.{}", p.name),
                    None => String::new(),
                };
                nets.push(self.def.add_net(name, p.width));
            }
            if let Some(slot) = self.outs.get_mut(i) {
                *slot = nets;
            }
        }
        // Extra drivers of chip inputs, from `wire ... -> chip.INPUT`.
        let mut extra: HashMap<(usize, usize), Vec<&'a Expr>> = HashMap::new();
        for s in &ast.stmts {
            let Stmt::Wire { expr, target, line } = s else { continue };
            match self.syms.get(target.name.as_str()).copied() {
                Some(Sym::Out(k)) if target.pin.is_none() && target.slice.is_none() => {
                    let w = ast.outputs.get(k).map_or(1, |p| p.width);
                    let net = self.def.output_net(k);
                    if let Some(sig) = self.lower(expr, Some(w), &format!("wire to output {}", target.name)) {
                        self.def.connections.push((net, sig));
                    }
                }
                Some(Sym::Call(i)) if target.slice.is_none() => {
                    let Some((ins, _)) = self.pins(i) else { continue };
                    let k = match &target.pin {
                        Some(PinSel::Name(p)) => ins.iter().position(|x| x.name.eq_ignore_ascii_case(p)),
                        Some(PinSel::Index(k)) => Some(*k).filter(|&k| k < ins.len()),
                        None => None,
                    };
                    match k {
                        Some(k) => extra.entry((i, k)).or_default().push(expr),
                        None => self.errors.push(err(
                            *line,
                            format!("wire target '{}' must name an input: {}.PIN", target.name, target.name),
                        )),
                    }
                }
                _ => self.errors.push(err(
                    *line,
                    format!(
                        "wire target '{}' must be an output pin or chip.INPUT",
                        display_ref(target)
                    ),
                )),
            }
        }
        // Instances.
        for i in 0..n {
            let Some(call) = self.call(i) else { continue };
            let Some(target) = self.targets.get(i).cloned().flatten() else {
                continue;
            };
            let Some((ins, _)) = self.pins(i) else { continue };
            let slots = self.arg_slots(i);
            if slots.iter().any(|(k, _)| *k >= ins.len()) {
                self.errors.push(err(
                    call.line,
                    format!("{} takes {} input(s), {} given", call.chip, ins.len(), call.args.len()),
                ));
                continue;
            }
            let mut inputs = Vec::with_capacity(ins.len());
            for (k, pin) in ins.iter().enumerate() {
                let what = format!("input {} of {}", pin.name, call.chip);
                let arg = slots.iter().rev().find(|(s, _)| *s == k).and_then(|(_, e)| *e);
                let mut sig = match arg {
                    Some(e) => self.lower(e, Some(pin.width), &what),
                    None => Some(self.open(pin.width)),
                };
                if let Some(wires) = extra.get(&(i, k)) {
                    let net = self.def.add_net(String::new(), pin.width);
                    if arg.is_some()
                        && let Some(s) = sig.take()
                    {
                        self.def.connections.push((net, s));
                    }
                    for e in wires {
                        if let Some(s) = self.lower(e, Some(pin.width), &what) {
                            self.def.connections.push((net, s));
                        }
                    }
                    sig = Some(Sig::Net(net));
                }
                inputs.push(sig.unwrap_or(Sig::Const(Logic::z(pin.width), pin.width)));
            }
            let name = self
                .names
                .get(i)
                .copied()
                .flatten()
                .map_or_else(|| format!("_{}", i), str::to_string);
            let chip = match target {
                Target::Custom { name, .. } => ChipRef::Custom(name),
                Target::Builtin(spec) => {
                    let Some((w, a, n_inputs)) = self.builtin_widths(i) else {
                        continue;
                    };
                    let options = self.options(call, spec, w);
                    let b = Builtin {
                        spec,
                        width: w,
                        addr: a,
                        n_inputs,
                        options,
                    };
                    if let Err(e) = b.validate() {
                        self.errors.push(err(call.line, e));
                    }
                    ChipRef::Builtin(b)
                }
            };
            let outputs = self.outs.get(i).cloned().unwrap_or_default();
            self.def.instances.push(Instance {
                name,
                chip,
                inputs,
                outputs,
            });
        }
        // Outputs driven by assignments.
        for s in &ast.stmts {
            let Stmt::Assign { name, expr, .. } = s else { continue };
            if let Some(Sym::Out(k)) = self.syms.get(name.as_str()).copied() {
                let w = ast.outputs.get(k).map_or(1, |p| p.width);
                let net = self.def.output_net(k);
                if let Some(sig) = self.lower(expr, Some(w), &format!("output {name}")) {
                    self.def.connections.push((net, sig));
                }
            }
        }
    }

    /// An unconnected input.
    fn open(&self, width: u32) -> Sig {
        match self.dialect {
            Dialect::Drl => Sig::Const(Logic::z(width), width),
            Dialect::Dbl => Sig::Const(Logic::ZERO, width),
        }
    }

    fn options(&mut self, call: &Call, spec: &Spec, width: u32) -> Options {
        let mut o = Options::default();
        for opt in &call.options {
            let name = opt.name.to_ascii_lowercase();
            match (name.as_str(), &opt.value) {
                ("width", OptValue::Int(_)) if !spec.fixed && spec.has_data_width() => {}
                ("addr", OptValue::Int(_)) if !spec.fixed && spec.has_addr_width() => {}
                ("key", _) if spec.kind == Kind::Zero => {}
                ("data", OptValue::List(items)) if spec.kind == Kind::Rom => {
                    for &v in items {
                        let m = mask(width);
                        let ok = if v < 0 {
                            width < 128 && v >= -(1i128 << (width.min(64) - 1))
                        } else {
                            v <= i128::from(m)
                        };
                        if !ok {
                            self.errors
                                .push(err(opt.line, format!("data value {v} does not fit in {width} bits")));
                        }
                        o.data.push((v as u64) & m);
                    }
                }
                ("period", v) if spec.kind == Kind::Clock => match period_ps(v) {
                    Some(p) => o.period_ps = Some(p),
                    None => self.errors.push(err(
                        opt.line,
                        "period is a time such as 500ns, 1us, 2ms or a frequency such as 2MHz",
                    )),
                },
                ("delay" | "rise" | "fall", v) if !matches!(spec.kind, Kind::Model(_)) => match duration_ps(v) {
                    Some(t) => {
                        let mut d = o.delay.unwrap_or_default();
                        match name.as_str() {
                            "rise" => d.rise_ps = t,
                            "fall" => d.fall_ps = t,
                            _ => d = Delay::both(t),
                        }
                        o.delay = Some(d);
                    }
                    None => self
                        .errors
                        .push(err(opt.line, "a delay is a time such as 10ns or 9500ps (up to 4 ms)")),
                },
                ("setup" | "hold", v) if clocked(spec.kind) => match duration_ps(v) {
                    Some(t) if name == "setup" => o.setup_ps = Some(t),
                    Some(t) => o.hold_ps = Some(t),
                    None => self.errors.push(err(opt.line, "setup and hold are times such as 20ns")),
                },
                _ => self.errors.push(err(
                    opt.line,
                    format!(
                        "{} has no option '{}' (or its value is the wrong kind)",
                        spec.name, opt.name
                    ),
                )),
            }
        }
        o
    }

    /// Lowers an expression to a signal of `expected` bits.
    fn lower(&mut self, e: &'a Expr, expected: Option<u32>, what: &str) -> Option<Sig> {
        let (sig, line) = match e {
            Expr::Call(i) => {
                let call = self.call(*i)?;
                let outs = self.outs.get(*i).cloned().unwrap_or_default();
                match outs.as_slice() {
                    [o] => (Sig::Net(*o), call.line),
                    _ => {
                        self.errors.push(err(
                            call.line,
                            format!(
                                "{} has {} outputs: name it and pick one (h = {}(...), then h.PIN)",
                                call.chip,
                                outs.len(),
                                call.chip
                            ),
                        ));
                        return None;
                    }
                }
            }
            Expr::Const { value, width, line } => {
                let w = width
                    .or(expected)
                    .or((self.dialect == Dialect::Dbl && *value <= 1).then_some(1));
                let Some(w) = w else {
                    self.errors
                        .push(err(*line, format!("give the constant {value} a width, e.g. {value}:8")));
                    return None;
                };
                if w == 0 || w > MAX_WIDTH || *value > mask(w) {
                    self.errors
                        .push(err(*line, format!("{value} does not fit in {w} bits")));
                    return None;
                }
                (Sig::Const(Logic::known(*value, w), w), *line)
            }
            Expr::Join(parts, line) => {
                let mut sigs = Vec::with_capacity(parts.len());
                for p in parts {
                    sigs.push(self.lower(p, None, "a part of {...}")?);
                }
                (Sig::Concat(sigs), *line)
            }
            Expr::Signal(r) => (
                self.lower_signal(r, if r.slice.is_none() { expected } else { None })?,
                r.line,
            ),
        };
        let w = sig.width(&self.def);
        if let Some(x) = expected
            && x != w
        {
            self.errors.push(err(
                line,
                format!("width mismatch: {what} is {x} bit(s), the signal is {w} bit(s)"),
            ));
            return None;
        }
        Some(sig)
    }

    fn lower_signal(&mut self, r: &'a SignalRef, expected: Option<u32>) -> Option<Sig> {
        let Some(sym) = self.syms.get(r.name.as_str()).copied() else {
            let hint = self
                .syms
                .keys()
                .find(|k| k.eq_ignore_ascii_case(&r.name))
                .map(|k| format!(" (did you mean '{k}'? names are case-sensitive)"))
                .unwrap_or_default();
            self.errors
                .push(err(r.line, format!("unknown signal '{}'{hint}", r.name)));
            return None;
        };
        if r.pin.is_some() && !matches!(sym, Sym::Call(_)) {
            self.errors.push(err(
                r.line,
                format!("'{}' is not a chip; '.PIN' picks an output of a chip", r.name),
            ));
            return None;
        }
        let base = match sym {
            Sym::In(k) => Sig::Net(self.def.input_net(k)),
            Sym::Out(k) => Sig::Net(self.def.output_net(k)),
            Sym::Call(i) => {
                let call = self.call(i)?;
                let (_, pins) = self.pins(i)?;
                let outs = self.outs.get(i).cloned().unwrap_or_default();
                let k = match &r.pin {
                    Some(PinSel::Index(k)) => Some(*k).filter(|&k| k < outs.len()),
                    Some(PinSel::Name(n)) => pins.iter().position(|p| p.name.eq_ignore_ascii_case(n)),
                    None if outs.len() == 1 => Some(0),
                    None => {
                        let names: Vec<String> = pins.iter().map(|p| p.name.clone()).collect();
                        self.errors.push(err(
                            r.line,
                            format!(
                                "'{}' ({}) has several outputs; pick one: {}",
                                r.name,
                                call.chip,
                                names
                                    .iter()
                                    .map(|n| format!("{}.{n}", r.name))
                                    .collect::<Vec<_>>()
                                    .join(", ")
                            ),
                        ));
                        return None;
                    }
                };
                let Some(net) = k.and_then(|k| outs.get(k)).copied() else {
                    self.errors
                        .push(err(r.line, format!("{} has no output {}", call.chip, display_ref(r))));
                    return None;
                };
                Sig::Net(net)
            }
            Sym::Alias(x) => {
                if !self.alias_busy.insert(r.name.as_str()) {
                    self.errors
                        .push(err(r.line, format!("'{}' is defined in terms of itself", r.name)));
                    return None;
                }
                let s = self.lower(x, expected, &format!("'{}'", r.name));
                self.alias_busy.remove(r.name.as_str());
                s?
            }
        };
        let Some((hi, lo)) = r.slice else { return Some(base) };
        let width = hi - lo + 1;
        let total = base.width(&self.def);
        if hi >= total {
            self.errors.push(err(
                r.line,
                format!("bit {hi} is out of range: '{}' has {total} bit(s)", r.name),
            ));
            return None;
        }
        match base {
            Sig::Net(net) => Some(Sig::Slice { net, lo, width }),
            Sig::Slice { net, lo: l0, .. } => Some(Sig::Slice {
                net,
                lo: l0 + lo,
                width,
            }),
            Sig::Const(v, _) => Some(Sig::Const(v.slice(lo, width), width)),
            Sig::Concat(_) => {
                self.errors.push(err(r.line, "slice the parts of a {...} instead"));
                None
            }
        }
    }
}

fn display_ref(r: &SignalRef) -> String {
    let mut s = r.name.clone();
    match &r.pin {
        Some(PinSel::Name(n)) => s.push_str(&format!(".{n}")),
        Some(PinSel::Index(k)) => s.push_str(&format!(".{k}")),
        None => {}
    }
    if let Some((hi, lo)) = r.slice {
        s.push_str(&format!("[{hi}:{lo}]"));
    }
    s
}

/// True for built-ins that act on a clock edge (and can check setup and hold).
fn clocked(k: Kind) -> bool {
    matches!(k, Kind::Dff | Kind::DffSr | Kind::Reg | Kind::Ram | Kind::Terminal)
}

/// A duration: `10ns`, `9500ps`, `1us`, or a plain number of nanoseconds.
fn duration_ps(v: &OptValue) -> Option<u32> {
    let (num, unit) = match v {
        OptValue::Int(n) => (u64::try_from(*n).ok()?, "ns".to_string()),
        OptValue::Word(w) => word_time(w)?,
        OptValue::List(_) => return None,
    };
    let ps = match unit.as_str() {
        "ps" => Some(num),
        "ns" => num.checked_mul(1_000),
        "us" => num.checked_mul(1_000_000),
        "ms" => num.checked_mul(1_000_000_000),
        _ => None,
    }?;
    u32::try_from(ps).ok()
}

fn word_time(w: &str) -> Option<(u64, String)> {
    let lower = w.to_ascii_lowercase();
    match lower.find(|c: char| !c.is_ascii_digit() && c != '_') {
        Some(split) => {
            let (n, u) = lower.split_at(split);
            Some((n.replace('_', "").parse().ok()?, u.to_string()))
        }
        None => Some((lower.replace('_', "").parse().ok()?, "ns".to_string())),
    }
}

fn period_ps(v: &OptValue) -> Option<u64> {
    let (num, unit) = match v {
        OptValue::Int(n) => (u64::try_from(*n).ok()?, "ns".to_string()),
        OptValue::Word(w) => {
            let lower = w.to_ascii_lowercase();
            let split = lower.find(|c: char| !c.is_ascii_digit() && c != '_')?;
            let (n, u) = lower.split_at(split);
            (n.replace('_', "").parse().ok()?, u.to_string())
        }
        OptValue::List(_) => return None,
    };
    let ps = match unit.as_str() {
        "ps" => Some(num),
        "ns" => num.checked_mul(1_000),
        "us" => num.checked_mul(1_000_000),
        "ms" => num.checked_mul(1_000_000_000),
        "hz" => (num > 0).then(|| 1_000_000_000_000 / num),
        "khz" => (num > 0).then(|| 1_000_000_000 / num),
        "mhz" => (num > 0).then(|| 1_000_000 / num),
        _ => None,
    }?;
    (ps >= 2).then_some(ps)
}
