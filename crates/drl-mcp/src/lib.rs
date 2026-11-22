//! MCP server for DigitalRetroLogic.
//!
//! Lets an AI model design circuits in the `.drl` text format (or DBL's
//! `.dbl`), check them, simulate them and save them into a project. Built
//! with FlyMCPRust, with the tools of `dbl-mcp`. Machine tools (run a
//! program, read memory, compare with a reference) come with the machines.
#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use drl_check::{Case, MAX_CASES, MAX_CYCLES, format_table};
use drl_core::builtins::{self, signature as builtin_signature};
use drl_core::{ChipDef, Library};
use drl_engine_compiled::{Init, Options};
use drl_format::project::{self, PROJECT_FILE, Project};
use drl_format::{Dialect, FormatError, compile};
use flymcprust::prelude::*;
use flymcprust::{BuildError, ServerBuilder};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub mod machines;

/// The `.drl` format reference, served as a resource.
pub const FORMAT_DOC: &str = include_str!("../../../docs/DRL-FORMAT.md");
/// The design document, served as a resource.
pub const DESIGN_DOC: &str = include_str!("../../../docs/DESIGN.md");
/// Basic `.drl` examples.
pub const BASICS: &str = include_str!("../../../examples/drl/basics.drl");

/// Most input bits `truth_table` lists (512 rows), to keep replies small.
pub const TABLE_LIMIT_BITS: u32 = 9;
/// Failures `verify_circuit` shows.
pub const SHOWN_FAILURES: usize = 20;

/// Where projects live, and which one is used when a call names none.
pub struct Workspace {
    projects_dir: PathBuf,
    default_project: Option<PathBuf>,
    write_lock: Mutex<()>,
    pub(crate) sessions: Mutex<machines::Sessions>,
}

impl Workspace {
    /// A workspace over `projects_dir`. `default_project` is a project name
    /// inside it or a path to a project folder (trusted: it comes from the
    /// server's command line, not from the model).
    pub fn new(projects_dir: PathBuf, default_project: Option<&str>) -> Workspace {
        let default_project = default_project.map(|p| {
            let path = Path::new(p);
            if path.join(PROJECT_FILE).is_file() {
                path.to_path_buf()
            } else {
                projects_dir.join(p)
            }
        });
        Workspace {
            projects_dir,
            default_project,
            write_lock: Mutex::new(()),
            sessions: Mutex::new(machines::Sessions::default()),
        }
    }

    /// Folder of the project a call names. Names from the model must be
    /// plain names inside the projects folder: no paths.
    fn project_dir(&self, name: Option<&str>) -> Result<Option<PathBuf>, ToolError> {
        let Some(name) = name.map(str::trim).filter(|n| !n.is_empty()) else {
            return Ok(self.default_project.clone());
        };
        if !project::is_plain_name(name) {
            return Err(ToolError::user(
                "`project` must be a project name from list_projects, not a path",
            ));
        }
        let dir = self.projects_dir.join(name);
        if !dir.join(PROJECT_FILE).is_file() {
            return Err(ToolError::user(format!(
                "there is no project named '{name}'; call list_projects, or create_project to make one"
            )));
        }
        Ok(Some(dir))
    }

    fn open(&self, dir: &Path) -> Result<Project, ToolError> {
        Project::open(dir).map_err(|e| {
            tracing::warn!(error = %e, dir = %dir.display(), "cannot open project");
            ToolError::user("cannot open the project; is it a DigitalRetroLogic project?")
        })
    }

    fn project(&self, name: Option<&str>) -> Result<Option<Project>, ToolError> {
        match self.project_dir(name)? {
            Some(dir) => Ok(Some(self.open(&dir)?)),
            None => Ok(None),
        }
    }

    /// A file of the project's `media/` folder, by plain name.
    pub(crate) fn media(&self, project: Option<&str>, name: &str) -> Result<Vec<u8>, ToolError> {
        let dir = self.require_project(project)?;
        let name = name.trim();
        if !project::is_plain_name(name) {
            return Err(ToolError::user(
                "media files are named by their file name in the project's media folder, not by a path",
            ));
        }
        let path = dir.join("media").join(name);
        let len = std::fs::metadata(&path)
            .map(|m| m.len())
            .map_err(|_| ToolError::user(format!("there is no file '{name}' in the project's media folder")))?;
        if len > machines::MAX_MEDIA_BYTES {
            return Err(ToolError::user(format!(
                "'{name}' is larger than {} bytes",
                machines::MAX_MEDIA_BYTES
            )));
        }
        std::fs::read(&path).map_err(|e| {
            tracing::warn!(error = %e, "cannot read media");
            ToolError::user(format!("cannot read '{name}'"))
        })
    }

    fn require_project(&self, name: Option<&str>) -> Result<PathBuf, ToolError> {
        self.project_dir(name)?.ok_or_else(|| {
            ToolError::user(
                "no project selected: pass `project` (see list_projects) or start the server with --project",
            )
        })
    }
}

fn parse_dialect(d: Option<&str>) -> Result<Dialect, ToolError> {
    match d.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
        None | Some("" | "drl") => Ok(Dialect::Drl),
        Some("dbl") => Ok(Dialect::Dbl),
        Some(other) => Err(ToolError::user(format!("dialect '{other}' is not 'drl' or 'dbl'"))),
    }
}

// ------------------------------------------------------------------------
// Shared output types
// ------------------------------------------------------------------------

/// A pin of a chip.
#[derive(Debug, Serialize, JsonSchema)]
pub struct PinInfo {
    /// Pin name (quote it in `.drl` if it has spaces).
    pub name: String,
    /// Width in bits (1..64); 0 when it follows the arguments (W or A).
    pub width: u32,
}

/// A chip and its pins.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ChipInfo {
    /// Chip name.
    pub name: String,
    /// `builtin` or `custom`.
    pub kind: String,
    /// How to call it, e.g. `FULL_ADD(A, B, CIN) -> S, COUT`. For built-ins,
    /// `:W` and `:A` widths follow the arguments.
    pub signature: String,
    /// What it does (built-ins).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub doc: String,
    /// Inputs, in argument order.
    pub inputs: Vec<PinInfo>,
    /// Outputs.
    pub outputs: Vec<PinInfo>,
}

fn chip_info(c: &ChipDef) -> ChipInfo {
    let pins = |p: &[drl_core::Pin]| {
        p.iter()
            .map(|p| PinInfo {
                name: p.name.clone(),
                width: p.width,
            })
            .collect()
    };
    ChipInfo {
        name: c.name.clone(),
        kind: "custom".into(),
        signature: c.signature(),
        doc: String::new(),
        inputs: pins(&c.inputs),
        outputs: pins(&c.outputs),
    }
}

fn builtin_info(s: &builtins::Spec) -> ChipInfo {
    let width = |w: &builtins::Width| match w {
        builtins::Width::One => 1,
        builtins::Width::Fixed(n) => *n,
        _ => 0,
    };
    ChipInfo {
        name: s.name.into(),
        kind: "builtin".into(),
        signature: builtin_signature(s),
        doc: s.doc.into(),
        inputs: s
            .inputs
            .iter()
            .map(|(n, w)| PinInfo {
                name: (*n).into(),
                width: width(w),
            })
            .collect(),
        outputs: s
            .outputs
            .iter()
            .map(|(n, w)| PinInfo {
                name: (*n).into(),
                width: width(w),
            })
            .collect(),
    }
}

/// A problem in a source.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SourceError {
    /// 1-based line (0 when not tied to a line).
    pub line: usize,
    /// What is wrong and how to fix it.
    pub message: String,
}

fn error_text(errors: &[FormatError]) -> String {
    let lines: Vec<String> = errors.iter().map(ToString::to_string).collect();
    format!("the circuit has errors:\n{}", lines.join("\n"))
}

/// The library and chip a call works on, and how to power it up.
struct Target {
    lib: Library,
    chip: ChipDef,
    opts: Options,
}

fn options_for(dialect: Dialect) -> Options {
    Options {
        init: if dialect == Dialect::Dbl { Init::Zero } else { Init::X },
        seed: 1,
    }
}

/// Compiles `source` (if any) on top of the project and picks `chip`, else
/// the last chip of the source.
fn target(
    ws: &Workspace,
    project: Option<&str>,
    source: Option<&str>,
    chip: Option<&str>,
    dialect: Option<&str>,
) -> Result<Target, ToolError> {
    let dialect = parse_dialect(dialect)?;
    let proj = ws.project(project)?;
    let mut lib = proj.as_ref().map(|p| p.library.clone()).unwrap_or_default();
    let mut last = None;
    let mut from_source = Vec::new();
    if let Some(src) = source.filter(|s| !s.trim().is_empty()) {
        let chips = compile(src, &lib, dialect).map_err(|e| ToolError::user(error_text(&e)))?;
        for c in chips {
            from_source.push(c.name.clone());
            last = Some(c.clone());
            lib.insert(c);
        }
    }
    let chip = match chip.map(str::trim).filter(|c| !c.is_empty()) {
        Some(name) => lib.get(name).cloned().ok_or_else(|| {
            ToolError::user(format!(
                "no chip named '{name}' in the source or the project; call list_chips"
            ))
        })?,
        None => {
            last.ok_or_else(|| ToolError::user("pass `source` with at least one chip, or name an existing `chip`"))?
        }
    };
    let chip_dialect = if from_source.iter().any(|n| n.eq_ignore_ascii_case(&chip.name)) {
        dialect
    } else {
        proj.as_ref().and_then(|p| p.dialect_of(&chip.name)).unwrap_or(dialect)
    };
    Ok(Target {
        lib,
        chip,
        opts: options_for(chip_dialect),
    })
}

// ------------------------------------------------------------------------
// Tools
// ------------------------------------------------------------------------

/// Chips that can be used in `.drl` files.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ChipList {
    /// Built-in chips, then the project's own chips.
    pub chips: Vec<ChipInfo>,
}

/// Lists the chips a circuit can use, with their pins in argument order:
/// the built-ins (gates of any width, three-state and open-collector
/// drivers, pull-ups, flip-flops, registers, RAM, ROM, clock, terminal) and
/// the project's own chips.
///
/// # Arguments
/// * `project` - Project name; omit to use the server's default project.
/// * `dialect` - `drl` (default) or `dbl`, for DigitalBinaryLogic's built-ins.
#[tool(read_only, idempotent, open_world = false)]
pub async fn list_chips(
    project: Option<String>,
    dialect: Option<String>,
    ws: State<Workspace>,
) -> Result<Json<ChipList>, ToolError> {
    let dialect = parse_dialect(dialect.as_deref())?;
    let mut chips: Vec<ChipInfo> = dialect.builtins().map(builtin_info).collect();
    if let Some(p) = ws.project(project.as_deref())? {
        chips.extend(p.library.iter().map(chip_info));
    }
    Ok(Json(ChipList { chips }))
}

/// Result of checking a source.
#[derive(Debug, Serialize, JsonSchema)]
pub struct CheckResult {
    /// True when the source compiled.
    pub ok: bool,
    /// The chips it defines (when ok).
    pub chips: Vec<ChipInfo>,
    /// Problems found (when not ok).
    pub errors: Vec<SourceError>,
}

/// Checks a circuit written in `.drl` (see the resource `drl://docs/format`)
/// without saving it. Reports every error with its line and a hint, or the
/// pins of each chip defined.
///
/// # Arguments
/// * `source` - The text: one or more `chip ... end` blocks.
/// * `project` - Project whose chips the source may use; omit for the default.
/// * `dialect` - `drl` (default) or `dbl` (a DigitalBinaryLogic circuit).
#[tool(read_only, idempotent, open_world = false)]
pub async fn check_circuit(
    source: String,
    project: Option<String>,
    dialect: Option<String>,
    ws: State<Workspace>,
) -> Result<Json<CheckResult>, ToolError> {
    let d = parse_dialect(dialect.as_deref())?;
    let lib = ws.project(project.as_deref())?.map(|p| p.library).unwrap_or_default();
    Ok(Json(match compile(&source, &lib, d) {
        Ok(chips) => CheckResult {
            ok: true,
            chips: chips.iter().map(chip_info).collect(),
            errors: Vec::new(),
        },
        Err(errors) => CheckResult {
            ok: false,
            chips: Vec::new(),
            errors: errors
                .into_iter()
                .map(|e| SourceError {
                    line: e.line,
                    message: e.message,
                })
                .collect(),
        },
    }))
}

/// Prints the full truth table of a combinational chip: every input
/// combination and the settled outputs (`0`/`1` for single bits, decimal
/// and binary up to 4 bits, hex and decimal for wider pins, bits with `x`
/// or `z` when not 0/1). Limited to 9 input bits (512 rows); use
/// verify_circuit with a rule for larger chips.
///
/// # Arguments
/// * `source` - Optional text to compile first (not saved).
/// * `chip` - Chip to tabulate; defaults to the last chip of `source`.
/// * `project` - Project whose chips may be used; omit for the default.
/// * `dialect` - `drl` (default) or `dbl`.
#[tool(read_only, idempotent, open_world = false)]
pub async fn truth_table(
    source: Option<String>,
    chip: Option<String>,
    project: Option<String>,
    dialect: Option<String>,
    ws: State<Workspace>,
) -> Result<String, ToolError> {
    let t = target(
        &ws,
        project.as_deref(),
        source.as_deref(),
        chip.as_deref(),
        dialect.as_deref(),
    )?;
    let bits = t.chip.input_bits();
    if bits > TABLE_LIMIT_BITS {
        return Err(ToolError::user(format!(
            "{} has {bits} input bits ({} rows); the limit is {TABLE_LIMIT_BITS}. Use verify_circuit with a rule, or test_circuit",
            t.chip.name,
            1u64 << bits
        )));
    }
    let rows = drl_check::truth_table(&t.lib, &t.chip, t.opts).map_err(|e| ToolError::user(e.to_string()))?;
    let mut text = format!("{}\n{}", t.chip.signature(), format_table(&t.chip, &rows));
    if rows.iter().any(|r| !r.settled) {
        text.push_str("note: rows marked (unstable) never settled: the chip oscillates\n");
    }
    Ok(text)
}

/// One step of a test: inputs to apply and outputs expected after them.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(inline)]
pub struct TestCase {
    /// Input values by pin name, as unsigned integers (a 1-bit pin: 0 or 1;
    /// n bits: 0..2^n-1). Inputs not given keep their previous value (0 at
    /// the start).
    #[serde(default)]
    pub inputs: BTreeMap<String, u64>,
    /// Expected output values by pin name. Outputs not listed are reported
    /// but not checked.
    #[serde(default)]
    pub expect: BTreeMap<String, u64>,
    /// With `clock`: how many clock cycles this case runs before `expect` is
    /// checked (default 1).
    #[serde(default)]
    pub repeat: Option<u32>,
}

/// Outcome of one test case.
#[derive(Debug, Serialize, JsonSchema)]
pub struct CaseResult {
    /// Position of the case in the list (0-based).
    pub index: usize,
    /// True when every expected output matched.
    pub ok: bool,
    /// False if the logic did not settle (it oscillates).
    pub settled: bool,
    /// All outputs (null when some bit is x or z).
    pub outputs: BTreeMap<String, Option<u64>>,
    /// Human-readable differences.
    pub mismatches: Vec<String>,
}

/// Summary of a test run.
#[derive(Debug, Serialize, JsonSchema)]
pub struct TestReport {
    /// Chip tested.
    pub chip: String,
    /// Cases that passed.
    pub passed: usize,
    /// Cases that failed.
    pub failed: usize,
    /// Every failed case first, then up to 20 passing ones.
    pub results: Vec<CaseResult>,
    /// Passing cases left out of `results`.
    pub omitted_passing: usize,
    /// Bus conflicts (strong drivers disagreeing) seen during the run.
    pub conflicts: u64,
}

/// Runs test cases against a chip, in order, on one simulation: state
/// carries from case to case, so sequential circuits can be tested.
///
/// Each case: `{"inputs": {"A": 1, "B": 0}, "expect": {"Y": 1}}`. Values
/// are unsigned integers; inputs not given keep their previous value.
/// Wires and registers start as x (unknown) in `.drl` circuits, so reset
/// registers first; `.dbl` circuits start at 0.
///
/// With `clock` set to the name of the clock input, each case is one whole
/// clock cycle: inputs are applied while the clock is 0, then the clock
/// rises (every register and memory takes its input at once) and falls,
/// and `expect` is checked at the end. `repeat` runs that many cycles in
/// one case. Do not give the clock in `inputs` then.
///
/// # Arguments
/// * `cases` - Inputs to apply and outputs to expect, in order.
/// * `clock` - Optional clock input: each case becomes one or more full clock cycles.
/// * `source` - Optional text to compile first (not saved).
/// * `chip` - Chip to test; defaults to the last chip of `source`.
/// * `project` - Project whose chips may be used; omit for the default.
/// * `dialect` - `drl` (default) or `dbl`.
#[tool(read_only, idempotent, open_world = false)]
pub async fn test_circuit(
    cases: Vec<TestCase>,
    clock: Option<String>,
    source: Option<String>,
    chip: Option<String>,
    project: Option<String>,
    dialect: Option<String>,
    ws: State<Workspace>,
) -> Result<Json<TestReport>, ToolError> {
    if cases.is_empty() || cases.len() > MAX_CASES {
        return Err(ToolError::user(format!("give between 1 and {MAX_CASES} cases")));
    }
    let cycles: u64 = cases.iter().map(|c| u64::from(c.repeat.unwrap_or(1).max(1))).sum();
    if cycles > MAX_CYCLES {
        return Err(ToolError::user(format!(
            "the cases ask for {cycles} cycles; the limit is {MAX_CYCLES}"
        )));
    }
    let t = target(
        &ws,
        project.as_deref(),
        source.as_deref(),
        chip.as_deref(),
        dialect.as_deref(),
    )?;
    let cases: Vec<Case> = cases
        .into_iter()
        .map(|c| Case {
            inputs: c.inputs,
            expect: c.expect,
            repeat: c.repeat,
        })
        .collect();
    let r = drl_check::run_cases(&t.lib, &t.chip, &cases, clock.as_deref(), t.opts)
        .map_err(|e| ToolError::user(e.to_string()))?;
    Ok(Json(TestReport {
        chip: r.chip,
        passed: r.passed,
        failed: r.failed,
        omitted_passing: r.omitted_passing,
        conflicts: r.conflicts,
        results: r
            .results
            .into_iter()
            .map(|c| CaseResult {
                index: c.index,
                ok: c.ok,
                settled: c.settled,
                outputs: c.outputs,
                mismatches: c.mismatches,
            })
            .collect(),
    }))
}

/// A combination that broke the rule.
#[derive(Debug, Serialize, JsonSchema)]
pub struct VerifyFailure {
    /// Every pin value (null for an output with x or z bits).
    pub values: BTreeMap<String, Option<u64>>,
    /// Which rule failed, with both sides evaluated.
    pub message: String,
}

/// Result of checking a rule over every input combination.
#[derive(Debug, Serialize, JsonSchema)]
pub struct VerifyResult {
    /// Chip checked.
    pub chip: String,
    /// Input combinations tried.
    pub combinations: u64,
    /// Combinations where every rule held.
    pub passed: u64,
    /// Combinations where a rule failed.
    pub failed: u64,
    /// Up to 20 example failures, spread over all the failing combinations.
    pub failures: Vec<VerifyFailure>,
    /// Engine used: `bit-parallel` (64 combinations per pass) or `compiled`.
    pub engine: String,
}

/// Checks a combinational chip against a rule for EVERY input combination
/// (up to 22 input bits) and reports only the failures: the count, plus up
/// to 20 examples spread over them.
///
/// The rule is an integer relation over pin names (unsigned values) with
/// `==`, `!=`, `<`, `<=`, `>`, `>=`; separate several rules with `;`.
/// Operators (C-like precedence): `+ - * / %`, `& | ^ ~ !`, `<< >>`,
/// parentheses; inside parentheses a comparison is 1 or 0. Functions:
/// `wrap(x, n)`, `bit(x, i)`, `bits(x, lo, n)`, `signed(x, n)`, `ones(x)`,
/// `select(c, a, b)`, `min`, `max`, `abs`. Quote pin names with spaces.
///
/// Examples: `S + 256*COUT == X + Y + CIN` (adder), `Y == wrap(X + 1, 8)`,
/// `OUT == select(SEL, B, A)` (mux), `Z == (R == 0)` (zero flag).
///
/// # Arguments
/// * `rule` - The rule(s) every combination must satisfy.
/// * `source` - Optional text to compile first (not saved).
/// * `chip` - Chip to check; defaults to the last chip of `source`.
/// * `project` - Project whose chips may be used; omit for the default.
/// * `dialect` - `drl` (default) or `dbl`.
#[tool(read_only, idempotent, open_world = false)]
pub async fn verify_circuit(
    rule: String,
    source: Option<String>,
    chip: Option<String>,
    project: Option<String>,
    dialect: Option<String>,
    ws: State<Workspace>,
) -> Result<Json<VerifyResult>, ToolError> {
    let t = target(
        &ws,
        project.as_deref(),
        source.as_deref(),
        chip.as_deref(),
        dialect.as_deref(),
    )?;
    let r = drl_check::verify(&t.lib, &t.chip, &rule, SHOWN_FAILURES, t.opts)
        .map_err(|e| ToolError::user(e.to_string()))?;
    Ok(Json(VerifyResult {
        chip: t.chip.name,
        combinations: r.combinations,
        passed: r.passed,
        failed: r.failed,
        engine: r.engine.into(),
        failures: r
            .failures
            .into_iter()
            .map(|f| VerifyFailure {
                values: f.values,
                message: f.message,
            })
            .collect(),
    }))
}

/// One change seen by the logic analyzer.
#[derive(Debug, Serialize, JsonSchema)]
pub struct WaveChange {
    /// Time in nanoseconds.
    pub ns: f64,
    /// Probe name.
    pub probe: String,
    /// New value: bits for 1-bit probes, else hex; x/z bits shown as bits.
    pub value: String,
}

/// A setup or hold violation.
#[derive(Debug, Serialize, JsonSchema)]
pub struct TimingProblem {
    /// `setup` or `hold`.
    pub kind: String,
    /// When, in nanoseconds.
    pub ns: f64,
    /// The part (hierarchical path).
    pub part: String,
    /// Input pin index that changed too close to the clock edge.
    pub input: usize,
    /// How far from the edge it changed, ns.
    pub margin_ns: f64,
    /// What the part needs, ns.
    pub required_ns: f64,
}

/// Result of a capture.
#[derive(Debug, Serialize, JsonSchema)]
pub struct WaveformResult {
    /// `event` (delays, timing checks) or `compiled` (zero delay).
    pub engine: String,
    /// Simulated time at the end, ns.
    pub end_ns: f64,
    /// When the trigger fired, ns (null without a trigger or if it never fired).
    pub triggered_ns: Option<f64>,
    /// Value of every probe at the start of the window.
    pub initial: BTreeMap<String, String>,
    /// The changes (up to 500; see `total_changes`).
    pub changes: Vec<WaveChange>,
    /// Changes recorded in all.
    pub total_changes: usize,
    /// Setup/hold violations (event engine).
    pub violations: Vec<TimingProblem>,
    /// Count of violations.
    pub violation_count: u64,
    /// Bus conflicts (strong drivers disagreeing).
    pub conflict_count: u64,
    /// The VCD file written in the project (when `save_as` was given).
    pub vcd_file: Option<String>,
}

/// Logic analyzer: runs a chip with its clocks and oscillators (CLOCK,
/// I8224) for a while, records the probes (pins or named nets such as
/// `cpu.SYNC`, `clk.PHI1`) and returns their changes, the setup/hold
/// violations and bus conflicts. The event engine uses the parts' delays
/// (`delay`, `with delay=`) and checks `setup=`/`hold=`; the compiled engine
/// is zero-delay and faster.
///
/// # Arguments
/// * `probes` - Nets to record.
/// * `time` - How long to record, e.g. "20us" (after the trigger if any; at most 10ms).
/// * `trigger` - Optional probe name that starts the window.
/// * `condition` - Trigger condition: rise, fall, change or a value (default rise).
/// * `pre` - Changes kept from before the trigger (default 100).
/// * `inputs` - Values held on the chip's inputs, by pin name.
/// * `engine` - `event` (default) or `compiled`.
/// * `save_as` - Write a VCD file into the project's traces/ folder under this name.
/// * `source` - Optional text to compile first (not saved).
/// * `chip` - Chip to run; defaults to the last chip of `source`.
/// * `project` - Project whose chips may be used; omit for the default.
/// * `dialect` - `drl` (default) or `dbl`.
#[tool(open_world = false)]
#[allow(clippy::too_many_arguments)]
pub async fn capture_waveform(
    probes: Vec<String>,
    time: String,
    trigger: Option<String>,
    condition: Option<String>,
    pre: Option<usize>,
    inputs: Option<BTreeMap<String, u64>>,
    engine: Option<String>,
    save_as: Option<String>,
    source: Option<String>,
    chip: Option<String>,
    project: Option<String>,
    dialect: Option<String>,
    ws: State<Workspace>,
) -> Result<Json<WaveformResult>, ToolError> {
    use drl_check::capture::{CaptureSpec, capture, parse_condition, parse_time};
    let t = target(
        &ws,
        project.as_deref(),
        source.as_deref(),
        chip.as_deref(),
        dialect.as_deref(),
    )?;
    let event = match engine.as_deref().unwrap_or("event") {
        "event" => true,
        "compiled" => false,
        _ => return Err(ToolError::user("engine is event or compiled")),
    };
    let trig = match trigger {
        Some(n) => Some((
            n,
            parse_condition(condition.as_deref().unwrap_or("rise")).map_err(|e| ToolError::user(e.to_string()))?,
        )),
        None => None,
    };
    let spec = CaptureSpec {
        probes,
        time_ps: parse_time(&time).map_err(|e| ToolError::user(e.to_string()))?,
        trigger: trig,
        pre: pre.unwrap_or(100).min(100_000),
        inputs: inputs.unwrap_or_default().into_iter().collect(),
        event,
    };
    let vcd_name = match save_as.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(n) if project::is_plain_name(n) => Some(if n.ends_with(".vcd") {
            n.to_string()
        } else {
            format!("{n}.vcd")
        }),
        Some(_) => return Err(ToolError::user("save_as is a file name, not a path")),
        None => None,
    };
    let dir = match &vcd_name {
        Some(_) => Some(ws.require_project(project.as_deref())?),
        None => None,
    };
    let cap = capture(&t.lib, &t.chip, &spec, t.opts).map_err(|e| ToolError::user(e.to_string()))?;
    let rec = &cap.recorder;
    let show = |v: drl_core::Logic, w: u32| match v.value(w) {
        Some(n) if w == 1 => n.to_string(),
        Some(n) => format!("0x{n:0d$X}", d = w.div_ceil(4) as usize),
        None => v.to_bits(w),
    };
    let names: Vec<(String, u32)> = rec.probes().iter().map(|p| (p.name.clone(), p.width)).collect();
    let initial = names
        .iter()
        .zip(rec.initial())
        .map(|((n, w), &v)| (n.clone(), show(v, *w)))
        .collect();
    let changes = rec
        .changes()
        .take(500)
        .map(|c| {
            let (n, w) = names.get(c.probe).cloned().unwrap_or_default();
            WaveChange {
                ns: c.time_ps as f64 / 1e3,
                probe: n,
                value: show(c.value, w),
            }
        })
        .collect();
    let mut vcd_file = None;
    if let (Some(name), Some(dir)) = (vcd_name, dir) {
        let folder = dir.join("traces");
        std::fs::create_dir_all(&folder).map_err(|_| ToolError::user("cannot create the traces folder"))?;
        std::fs::write(folder.join(&name), rec.to_vcd()).map_err(|_| ToolError::user("cannot write the VCD file"))?;
        vcd_file = Some(format!("traces/{name}"));
    }
    Ok(Json(WaveformResult {
        engine: cap.engine.into(),
        end_ns: cap.end_ps as f64 / 1e3,
        triggered_ns: rec.triggered_at().map(|t| t as f64 / 1e3),
        initial,
        total_changes: rec.changes().count(),
        changes,
        violations: cap
            .violations
            .iter()
            .take(50)
            .map(|v| TimingProblem {
                kind: v.kind.into(),
                ns: v.time_ps as f64 / 1e3,
                part: v.part.clone(),
                input: v.input,
                margin_ns: v.margin_ps as f64 / 1e3,
                required_ns: v.required_ps as f64 / 1e3,
            })
            .collect(),
        violation_count: cap.violation_count,
        conflict_count: cap.conflict_count,
        vcd_file,
    }))
}

/// Result of saving a circuit.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SaveResult {
    /// Project the chips were saved into.
    pub project: String,
    /// Chips the file defines.
    pub saved: Vec<String>,
    /// The file written in the project's Circuits folder.
    pub file: String,
}

/// Saves a circuit into a project as `Circuits/<file>.drl` (or `.dbl`),
/// replacing that file. Its chips join the project library; a chip already
/// defined in another file is refused (change it there). Check and test
/// the circuit first.
///
/// # Arguments
/// * `source` - The text.
/// * `file` - File name in Circuits/ (without extension); defaults to the first chip's name.
/// * `project` - Project name; omit for the server's default project.
/// * `dialect` - `drl` (default) or `dbl`.
#[tool(destructive, idempotent, open_world = false)]
pub async fn save_circuit(
    source: String,
    file: Option<String>,
    project: Option<String>,
    dialect: Option<String>,
    ws: State<Workspace>,
) -> Result<Json<SaveResult>, ToolError> {
    let d = parse_dialect(dialect.as_deref())?;
    let dir = ws.require_project(project.as_deref())?;
    let _guard = ws.write_lock.lock().unwrap_or_else(|e| e.into_inner());
    let mut p = ws.open(&dir)?;
    let base = match file.as_deref().map(str::trim).filter(|f| !f.is_empty()) {
        Some(f) => f.to_string(),
        None => {
            let lib = p.library.clone();
            let chips = compile(&source, &lib, d).map_err(|e| ToolError::user(error_text(&e)))?;
            chips
                .first()
                .map_or_else(|| "circuit".into(), |c| c.name.to_ascii_lowercase())
        }
    };
    let (file, saved) = p.save_source(&base, &source, d).map_err(|e| {
        tracing::warn!(error = %e, "save failed");
        ToolError::user(e)
    })?;
    Ok(Json(SaveResult {
        project: p.name(),
        saved,
        file: format!("Circuits/{file}"),
    }))
}

/// Returns a project chip's source text (ready to edit and save again), or
/// the signature of a built-in chip.
///
/// # Arguments
/// * `name` - Chip name.
/// * `project` - Project name; omit for the server's default project.
#[tool(read_only, idempotent, open_world = false)]
pub async fn get_chip(name: String, project: Option<String>, ws: State<Workspace>) -> Result<String, ToolError> {
    if let Some(p) = ws.project(project.as_deref())?
        && let Some(src) = p.chip_source(&name)
    {
        return Ok(src);
    }
    if let Some(s) = Dialect::Drl.lookup(&name) {
        return Ok(format!("built-in chip: {} ({})", builtin_signature(s), s.doc));
    }
    Err(ToolError::user(format!("no chip named '{name}'; call list_chips")))
}

/// Deletes a chip from its source file in the project. Refused while other
/// chips use it.
///
/// # Arguments
/// * `name` - Chip name.
/// * `project` - Project name; omit for the server's default project.
#[tool(destructive, open_world = false)]
pub async fn delete_chip(name: String, project: Option<String>, ws: State<Workspace>) -> Result<String, ToolError> {
    let dir = ws.require_project(project.as_deref())?;
    let _guard = ws.write_lock.lock().unwrap_or_else(|e| e.into_inner());
    let mut p = ws.open(&dir)?;
    p.delete_chip(&name).map_err(ToolError::user)?;
    Ok(format!("deleted {name}"))
}

/// Projects on this machine.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ProjectList {
    /// Project names.
    pub projects: Vec<String>,
    /// The project used when a call names none, if any.
    pub default_project: Option<String>,
}

/// Lists the DigitalRetroLogic projects.
#[tool(read_only, idempotent, open_world = false)]
pub async fn list_projects(ws: State<Workspace>) -> Json<ProjectList> {
    let default_project = ws
        .default_project
        .as_ref()
        .and_then(|p| p.file_name())
        .and_then(|n| n.to_str())
        .map(str::to_string);
    Json(ProjectList {
        projects: project::list(&ws.projects_dir),
        default_project,
    })
}

/// Creates an empty project.
///
/// # Arguments
/// * `name` - Project name (letters, digits, spaces; no slashes).
#[tool(idempotent = false, open_world = false)]
pub async fn create_project(name: String, ws: State<Workspace>) -> Result<String, ToolError> {
    let name = name.trim();
    if !project::is_plain_name(name) {
        return Err(ToolError::user(
            "use a plain name of up to 64 characters, without slashes",
        ));
    }
    let _guard = ws.write_lock.lock().unwrap_or_else(|e| e.into_inner());
    project::create(&ws.projects_dir, name).map_err(|e| {
        tracing::warn!(error = %e, "cannot create project");
        ToolError::user(if e.kind() == std::io::ErrorKind::AlreadyExists {
            "a project with this name already exists"
        } else {
            "cannot create the project"
        })
    })?;
    Ok(format!("created project '{name}'"))
}

// ------------------------------------------------------------------------
// Resources and prompts
// ------------------------------------------------------------------------

/// Complete reference of the `.drl` circuit format: values, syntax,
/// built-in chips, buses, clocks, rules and workflow. Read this first.
#[resource("drl://docs/format", mime_type = "text/markdown")]
fn format_reference() -> String {
    FORMAT_DOC.to_string()
}

/// DigitalRetroLogic's design: levels, timing, engines, parts, machines, roadmap.
#[resource("drl://docs/design", mime_type = "text/markdown")]
fn design_reference() -> String {
    DESIGN_DOC.to_string()
}

/// Basic `.drl` circuits: adders with slices and joins, wired-AND, a
/// three-state bus, a counter, a RAM next to a register.
#[resource("drl://examples/basics", mime_type = "text/plain")]
fn example_basics() -> String {
    BASICS.to_string()
}

/// 74LS TTL parts (gates, flip-flops, latches, decoders, multiplexers,
/// buffers) with the typical delays and setup/hold times of their data
/// sheets. Save it into a project to use the parts.
#[resource("drl://library/ttl74", mime_type = "text/plain")]
fn library_ttl74() -> String {
    include_str!("../../../library/ttl74.drl").to_string()
}

/// DigitalBinaryLogic's gates from NAND (a `.dbl` file: use dialect `dbl`).
#[resource("drl://examples/dbl/gates", mime_type = "text/plain")]
fn example_dbl_gates() -> String {
    include_str!("../../../examples/dbl/gates.dbl").to_string()
}

/// DigitalBinaryLogic's B8 computer (`.dbl`; needs gates, wide, arithmetic
/// and storage from the same examples).
#[resource("drl://examples/dbl/b8", mime_type = "text/plain")]
fn example_dbl_b8() -> String {
    include_str!("../../../examples/dbl/b8.dbl").to_string()
}

/// Guides the model through designing, verifying and saving a chip.
///
/// # Arguments
/// * `goal` - What the chip should do.
#[prompt]
fn design_chip(goal: String) -> String {
    format!(
        "Design a chip for DigitalRetroLogic.\n\
         Goal: {goal}\n\n\
         1. Read the resource drl://docs/format and the examples in drl://examples/basics.\n\
         2. Call list_chips to see the built-ins and the project's chips.\n\
         3. Write the circuit in .drl. Prefer small helper chips you can test one by one.\n\
         4. Call check_circuit and fix every error.\n\
         5. Verify behaviour: truth_table for small chips, verify_circuit with a rule for larger combinational chips, test_circuit (with `clock`) for sequential chips. Reset registers before checking them: they start unknown (x).\n\
         6. When the results are right, call save_circuit and summarise the chip's pins and behaviour."
    )
}

/// The server, with every tool, resource and prompt registered.
pub fn builder(ws: Workspace) -> ServerBuilder {
    Server::builder("digital-retro-logic", env!("CARGO_PKG_VERSION"))
        .title("DigitalRetroLogic")
        .instructions(
            "Design and verify digital circuits for the DigitalRetroLogic simulator (wires of 1 to 64 bits, \
             values 0/1/x/z, three-state and open-collector buses). Read drl://docs/format first. Workflow: \
             list_chips -> write .drl -> check_circuit -> truth_table / verify_circuit / test_circuit -> save_circuit. \
             Examples: drl://examples/basics. DigitalBinaryLogic .dbl circuits work too, with dialect 'dbl'.",
        )
        .state(ws)
        .tool::<list_chips>()
        .tool::<check_circuit>()
        .tool::<truth_table>()
        .tool::<test_circuit>()
        .tool::<verify_circuit>()
        .tool::<save_circuit>()
        .tool::<get_chip>()
        .tool::<delete_chip>()
        .tool::<list_projects>()
        .tool::<create_project>()
        .tool::<capture_waveform>()
        .tool::<machines::altair_start>()
        .tool::<machines::altair_key_in>()
        .tool::<machines::altair_panel>()
        .tool::<machines::altair_load_tape>()
        .tool::<machines::altair_run>()
        .tool::<machines::machine_state>()
        .tool::<machines::read_memory>()
        .tool::<machines::disassemble>()
        .tool::<machines::machine_stop>()
        .tool::<machines::compare_reference>()
        .resource::<format_reference>()
        .resource::<design_reference>()
        .resource::<example_basics>()
        .resource::<library_ttl74>()
        .resource::<example_dbl_gates>()
        .resource::<example_dbl_b8>()
        .prompt::<design_chip>()
}

/// Builds the server.
///
/// # Errors
///
/// Fails only if the tool definitions are invalid.
pub fn server(ws: Workspace) -> Result<Server, BuildError> {
    builder(ws).build()
}
