//! Checking chips: truth tables, rules over every input combination, and
//! test cases run in order (for sequential chips).
//!
//! Combinational chips run on the bit-parallel engine (64 combinations per
//! pass) when they can; everything else runs on the compiled engine.
#![forbid(unsafe_code)]

pub mod capture;

use std::collections::BTreeMap;
use std::fmt;

use drl_core::rules::Rules;
use drl_core::{ChipDef, Library, Logic, Netlist, flatten};
use drl_engine_bitpar::{BitSim, pattern};
use drl_engine_compiled::{Options, Sim};

/// Most input bits a truth table lists (4096 rows).
pub const MAX_TABLE_BITS: u32 = 12;
/// Most input bits `verify` enumerates (4 Mi combinations).
pub const MAX_VERIFY_BITS: u32 = 22;
/// Most test cases in one run.
pub const MAX_CASES: usize = 2000;
/// Most clock cycles in one test run, over all cases.
pub const MAX_CYCLES: u64 = 1_000_000;
/// Passing cases kept in a [`TestReport`] (failures are always kept).
pub const PASSING_KEPT: usize = 20;

/// Why a check could not run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CheckError(pub String);

impl fmt::Display for CheckError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for CheckError {}

fn fail<T>(msg: impl Into<String>) -> Result<T, CheckError> {
    Err(CheckError(msg.into()))
}

/// Flattens a chip for simulation.
pub fn build(lib: &Library, chip: &ChipDef) -> Result<Netlist, CheckError> {
    flatten(lib, chip).map_err(|e| CheckError(e.to_string()))
}

/// Input values of combination `n`: the last input pin holds the least
/// significant bits.
pub fn combination(chip: &ChipDef, n: u64) -> Vec<u64> {
    let mut rest = n;
    let mut v = vec![0; chip.inputs.len()];
    for (i, p) in chip.inputs.iter().enumerate().rev() {
        if let Some(slot) = v.get_mut(i) {
            *slot = rest & drl_core::mask(p.width);
        }
        rest = rest.checked_shr(p.width).unwrap_or(0);
    }
    v
}

/// A value as people read it: `1`, `5 (0101)`, `0x3F (63)`; `x`/`z` bits
/// shown as bits.
pub fn format_value(v: Logic, width: u32) -> String {
    match v.value(width) {
        Some(n) if width == 1 => n.to_string(),
        Some(n) if width <= 4 => format!("{n} ({})", v.to_bits(width)),
        Some(n) => format!("0x{n:0d$X} ({n})", d = width.div_ceil(4) as usize),
        None => v.to_bits(width),
    }
}

/// One row of a truth table.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    /// Input values, in pin order.
    pub inputs: Vec<u64>,
    /// Outputs, in pin order.
    pub outputs: Vec<Logic>,
    /// False if the logic did not settle.
    pub settled: bool,
}

/// Every input combination and its outputs (compiled engine).
pub fn truth_table(lib: &Library, chip: &ChipDef, opts: Options) -> Result<Vec<Row>, CheckError> {
    let bits = chip.input_bits();
    if bits > MAX_TABLE_BITS {
        return fail(format!(
            "{} has {bits} input bits; a truth table lists up to {MAX_TABLE_BITS}. Use verify with a rule",
            chip.name
        ));
    }
    let mut sim = Sim::new(build(lib, chip)?, opts);
    let mut rows = Vec::new();
    for n in 0..1u64 << bits {
        let inputs = combination(chip, n);
        let vals: Vec<Logic> = chip
            .inputs
            .iter()
            .zip(&inputs)
            .map(|(p, &v)| Logic::known(v, p.width))
            .collect();
        let settled = sim.apply(&vals);
        rows.push(Row {
            inputs,
            outputs: sim.outputs(),
            settled,
        });
    }
    Ok(rows)
}

/// A truth table as aligned text.
pub fn format_table(chip: &ChipDef, rows: &[Row]) -> String {
    let mut lines: Vec<Vec<String>> = Vec::new();
    let mut header: Vec<String> = chip.inputs.iter().map(|p| p.name.clone()).collect();
    header.push("|".into());
    header.extend(chip.outputs.iter().map(|p| p.name.clone()));
    lines.push(header);
    for r in rows {
        let mut cells: Vec<String> = chip
            .inputs
            .iter()
            .zip(&r.inputs)
            .map(|(p, &v)| format_value(Logic::known(v, p.width), p.width))
            .collect();
        cells.push("|".into());
        cells.extend(
            chip.outputs
                .iter()
                .zip(&r.outputs)
                .map(|(p, &v)| format_value(v, p.width)),
        );
        if !r.settled {
            cells.push("(unstable)".into());
        }
        lines.push(cells);
    }
    let cols = lines.iter().map(Vec::len).max().unwrap_or(0);
    let widths: Vec<usize> = (0..cols)
        .map(|c| {
            lines
                .iter()
                .filter_map(|l| l.get(c))
                .map(|s| s.chars().count())
                .max()
                .unwrap_or(0)
        })
        .collect();
    let mut out = String::new();
    for l in &lines {
        let cells: Vec<String> = l
            .iter()
            .enumerate()
            .map(|(i, s)| format!("{s:>w$}", w = widths.get(i).copied().unwrap_or(0)))
            .collect();
        out.push_str(cells.join(" ").trim_end());
        out.push('\n');
    }
    out
}

/// A combination that broke a rule.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure {
    /// Every pin value; `None` for an output with unknown bits.
    pub values: BTreeMap<String, Option<u64>>,
    /// The rule that failed, with both sides evaluated.
    pub message: String,
}

/// Result of [`verify`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Report {
    /// Combinations checked.
    pub combinations: u64,
    /// Combinations that met every rule.
    pub passed: u64,
    /// Combinations that broke a rule.
    pub failed: u64,
    /// Example failures, spread over all of them.
    pub failures: Vec<Failure>,
    /// `bit-parallel` or `compiled`.
    pub engine: &'static str,
}

/// Checks `rules` for every input combination of a combinational chip.
/// Keeps up to `max_failures` examples, spread over all failures.
pub fn verify(
    lib: &Library,
    chip: &ChipDef,
    rules: &str,
    max_failures: usize,
    opts: Options,
) -> Result<Report, CheckError> {
    let rules = Rules::parse(rules).map_err(CheckError)?;
    let bits = chip.input_bits();
    if bits > MAX_VERIFY_BITS {
        return fail(format!(
            "{} has {bits} input bits; verify handles up to {MAX_VERIFY_BITS}. Use test cases instead",
            chip.name
        ));
    }
    let names: Vec<String> = chip
        .inputs
        .iter()
        .chain(&chip.outputs)
        .map(|p| p.name.to_ascii_uppercase())
        .collect();
    rules.check_names(&names, &chip.name).map_err(CheckError)?;
    let nl = build(lib, chip)?;
    let rows = 1u64 << bits;
    let mut failures = Vec::new();
    let (mut passed, mut failed) = (0u64, 0u64);
    let mut judge = |n: u64, outs: &[Option<u64>]| {
        let inputs = combination(chip, n);
        let mut values: BTreeMap<String, Option<u64>> = BTreeMap::new();
        for (p, &v) in chip.inputs.iter().zip(&inputs) {
            values.insert(p.name.to_ascii_uppercase(), Some(v));
        }
        for (p, &v) in chip.outputs.iter().zip(outs) {
            values.insert(p.name.to_ascii_uppercase(), v);
        }
        let unknown: Vec<&str> = values
            .iter()
            .filter(|(_, v)| v.is_none())
            .map(|(k, _)| k.as_str())
            .collect();
        let message = if unknown.is_empty() {
            let vars: BTreeMap<String, i128> = values
                .iter()
                .filter_map(|(k, v)| v.map(|v| (k.clone(), i128::from(v))))
                .collect();
            match rules.check(&vars) {
                Ok(m) => m,
                Err(e) => Some(e),
            }
        } else {
            Some(format!("output(s) not 0/1 (x or z): {}", unknown.join(", ")))
        };
        match message {
            None => passed += 1,
            Some(message) => {
                failed += 1;
                failures.push(Failure { values, message });
            }
        }
    };
    let engine = match BitSim::compile(&nl) {
        Ok(mut bs) => {
            // Bit j of the combination index belongs to some input pin bit.
            let mut map: Vec<(usize, usize)> = Vec::new(); // (pin, bit), least significant first
            for (i, p) in chip.inputs.iter().enumerate().rev() {
                for b in 0..p.width as usize {
                    map.push((i, b));
                }
            }
            for pass in 0..rows.div_ceil(64) {
                for (j, &(pin, bit)) in map.iter().enumerate() {
                    bs.set_input_bit(pin, bit, pattern(j as u32, pass));
                }
                bs.run();
                for k in 0..64u32 {
                    let n = pass * 64 + u64::from(k);
                    if n >= rows {
                        break;
                    }
                    let outs: Vec<Option<u64>> = (0..chip.outputs.len()).map(|o| Some(bs.output_value(o, k))).collect();
                    judge(n, &outs);
                }
            }
            "bit-parallel"
        }
        Err(_) => {
            let mut sim = Sim::new(nl, opts);
            for n in 0..rows {
                let vals: Vec<Logic> = chip
                    .inputs
                    .iter()
                    .zip(combination(chip, n))
                    .map(|(p, v)| Logic::known(v, p.width))
                    .collect();
                sim.apply(&vals);
                let outs: Vec<Option<u64>> = chip
                    .outputs
                    .iter()
                    .enumerate()
                    .map(|(i, p)| sim.output(i).value(p.width))
                    .collect();
                judge(n, &outs);
            }
            "compiled"
        }
    };
    let n = failures.len();
    let shown = n.min(max_failures);
    let picks: Vec<usize> = match shown {
        0 => Vec::new(),
        1 => vec![0],
        k => (0..k).map(|i| i * (n - 1) / (k - 1)).collect(),
    };
    let failures = picks.into_iter().filter_map(|i| failures.get(i).cloned()).collect();
    Ok(Report {
        combinations: rows,
        passed,
        failed,
        failures,
        engine,
    })
}

/// One step of a test: inputs to apply and outputs expected after them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Case {
    /// Input values by pin name; inputs not given keep their value (0 at first).
    pub inputs: BTreeMap<String, u64>,
    /// Expected outputs by pin name; others are reported but not checked.
    pub expect: BTreeMap<String, u64>,
    /// With a clock: cycles this case runs before checking (default 1).
    pub repeat: Option<u32>,
}

/// Outcome of one case.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CaseResult {
    /// Position in the list (0-based).
    pub index: usize,
    /// Every expected output matched.
    pub ok: bool,
    /// The logic settled.
    pub settled: bool,
    /// Every output; `None` when some bit is x or z.
    pub outputs: BTreeMap<String, Option<u64>>,
    /// What differed.
    pub mismatches: Vec<String>,
}

/// Result of [`run_cases`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TestReport {
    /// Chip tested.
    pub chip: String,
    /// Cases that passed.
    pub passed: usize,
    /// Cases that failed.
    pub failed: usize,
    /// Every failure, then up to [`PASSING_KEPT`] passing cases.
    pub results: Vec<CaseResult>,
    /// Passing cases left out.
    pub omitted_passing: usize,
    /// Bus conflicts seen during the run.
    pub conflicts: u64,
}

/// Runs `cases` in order on one simulation, so state carries over. With
/// `clock` (a 1-bit input), each case is whole clock cycles: inputs applied
/// with the clock at 0, then 1, then 0 again, `repeat` times.
pub fn run_cases(
    lib: &Library,
    chip: &ChipDef,
    cases: &[Case],
    clock: Option<&str>,
    opts: Options,
) -> Result<TestReport, CheckError> {
    if cases.is_empty() || cases.len() > MAX_CASES {
        return fail(format!("give between 1 and {MAX_CASES} cases"));
    }
    let find_in = |name: &str| chip.inputs.iter().position(|p| p.name.eq_ignore_ascii_case(name));
    let find_out = |name: &str| chip.outputs.iter().position(|p| p.name.eq_ignore_ascii_case(name));
    let clock_pin = match clock.map(str::trim).filter(|c| !c.is_empty()) {
        Some(name) => match find_in(name) {
            Some(i) if chip.inputs.get(i).is_some_and(|p| p.width == 1) => Some(i),
            Some(_) => return fail(format!("clock '{name}' must be a 1-bit input")),
            None => return fail(format!("{} has no input '{name}' to use as the clock", chip.name)),
        },
        None => None,
    };
    let cycles: u64 = cases.iter().map(|c| u64::from(c.repeat.unwrap_or(1).max(1))).sum();
    if clock_pin.is_some() && cycles > MAX_CYCLES {
        return fail(format!(
            "the cases ask for {cycles} clock cycles; the limit is {MAX_CYCLES}"
        ));
    }
    // Check every name before running anything.
    for (index, case) in cases.iter().enumerate() {
        if case.repeat.is_some() && clock_pin.is_none() {
            return fail(format!("case {index}: `repeat` needs a clock input"));
        }
        for (name, &v) in &case.inputs {
            let Some(i) = find_in(name) else {
                return fail(format!("case {index}: {} has no input '{name}'", chip.name));
            };
            if Some(i) == clock_pin {
                return fail(format!(
                    "case {index}: '{name}' is the clock; each case already runs full cycles"
                ));
            }
            let w = chip.inputs.get(i).map_or(1, |p| p.width);
            if v > drl_core::mask(w) {
                return fail(format!(
                    "case {index}: input '{name}' has {w} bit(s); values go from 0 to {}",
                    drl_core::mask(w)
                ));
            }
        }
        if let Some(name) = case.expect.keys().find(|n| find_out(n).is_none()) {
            return fail(format!("case {index}: {} has no output '{name}'", chip.name));
        }
    }
    let mut sim = Sim::new(build(lib, chip)?, opts);
    let mut current: Vec<u64> = vec![0; chip.inputs.len()];
    let apply = |sim: &mut Sim, current: &[u64]| {
        for (i, (p, &v)) in chip.inputs.iter().zip(current).enumerate() {
            sim.set_input(i, Logic::known(v, p.width));
        }
        sim.settle()
    };
    let (mut passed, mut failed) = (0, 0);
    let (mut bad, mut good) = (Vec::new(), Vec::new());
    for (index, case) in cases.iter().enumerate() {
        for (name, &v) in &case.inputs {
            if let Some(slot) = find_in(name).and_then(|i| current.get_mut(i)) {
                *slot = v;
            }
        }
        let settled = match clock_pin {
            None => apply(&mut sim, &current),
            Some(ci) => {
                let mut ok = true;
                for _ in 0..case.repeat.unwrap_or(1).max(1) {
                    for level in [0, 1, 0] {
                        if let Some(slot) = current.get_mut(ci) {
                            *slot = level;
                        }
                        ok &= apply(&mut sim, &current);
                    }
                }
                ok
            }
        };
        let mut outputs = BTreeMap::new();
        let mut mismatches = Vec::new();
        for (i, p) in chip.outputs.iter().enumerate() {
            let v = sim.output(i);
            let value = v.value(p.width);
            if let Some((_, &want)) = case.expect.iter().find(|(n, _)| n.eq_ignore_ascii_case(&p.name))
                && value != Some(want)
            {
                mismatches.push(format!(
                    "{}: expected {}, got {}",
                    p.name,
                    format_value(Logic::known(want, p.width), p.width),
                    format_value(v, p.width)
                ));
            }
            outputs.insert(p.name.clone(), value);
        }
        let ok = mismatches.is_empty();
        let r = CaseResult {
            index,
            ok,
            settled,
            outputs,
            mismatches,
        };
        if ok {
            passed += 1;
            if good.len() < PASSING_KEPT {
                good.push(r);
            }
        } else {
            failed += 1;
            bad.push(r);
        }
    }
    let omitted_passing = passed - good.len();
    bad.extend(good);
    Ok(TestReport {
        chip: chip.name.clone(),
        passed,
        failed,
        results: bad,
        omitted_passing,
        conflicts: sim.conflict_count(),
    })
}
