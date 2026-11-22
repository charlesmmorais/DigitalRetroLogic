//! The logic analyzer: run a chip with its clocks for a while, record
//! probes around a trigger, and report timing problems.

use drl_core::trace::{Condition, MAX_CHANGES, Recorder, Trigger};
use drl_core::{ChipDef, Library, Logic};
use drl_engine_compiled::{Options, Sim};
use drl_engine_event::{ConflictSpan, EventSim, Violation};

use crate::{CheckError, build};

/// Longest capture, picoseconds (10 ms).
pub const MAX_CAPTURE_PS: u64 = 10_000_000_000;

/// What to capture.
#[derive(Clone, Debug, Default)]
pub struct CaptureSpec {
    /// Nets to probe: pins of the chip or named nets (`cpu.SYNC`).
    pub probes: Vec<String>,
    /// How long to record (after the trigger, if any), picoseconds.
    pub time_ps: u64,
    /// Trigger: a probe name and a condition.
    pub trigger: Option<(String, Condition)>,
    /// Changes kept from before the trigger.
    pub pre: usize,
    /// Input values held during the run, by pin name.
    pub inputs: Vec<(String, u64)>,
    /// Use the event-driven engine (delays, timing checks); else compiled.
    pub event: bool,
}

/// A finished capture.
#[derive(Clone, Debug)]
pub struct Capture {
    /// The recording.
    pub recorder: Recorder,
    /// Simulated time at the end, picoseconds.
    pub end_ps: u64,
    /// `event` or `compiled`.
    pub engine: &'static str,
    /// Events processed (event engine).
    pub events: u64,
    /// Setup/hold violations (event engine).
    pub violation_count: u64,
    /// The first violations.
    pub violations: Vec<Violation>,
    /// Bus conflicts.
    pub conflict_count: u64,
    /// The first conflicts with their durations (event engine).
    pub conflicts: Vec<ConflictSpan>,
}

/// Runs `chip` and records its probes.
pub fn capture(lib: &Library, chip: &ChipDef, spec: &CaptureSpec, opts: Options) -> Result<Capture, CheckError> {
    if spec.probes.is_empty() {
        return Err(CheckError(
            "give at least one probe (a pin, or a named net such as cpu.SYNC)".into(),
        ));
    }
    if spec.time_ps == 0 || spec.time_ps > MAX_CAPTURE_PS {
        return Err(CheckError("capture from 1 ps to 10 ms".into()));
    }
    let nl = build(lib, chip)?;
    let names: Vec<&str> = spec.probes.iter().map(String::as_str).collect();
    let mut rec = Recorder::new(&nl, &names, MAX_CHANGES).map_err(CheckError)?;
    if let Some((n, cond)) = &spec.trigger {
        let probe = spec
            .probes
            .iter()
            .position(|p| p.eq_ignore_ascii_case(n))
            .ok_or_else(|| CheckError(format!("the trigger {n} must be one of the probes")))?;
        rec = rec.with_trigger(
            Trigger {
                probe,
                condition: *cond,
            },
            spec.pre,
            spec.time_ps,
        );
    }
    let mut inputs: Vec<(usize, Logic)> = Vec::new();
    for (n, v) in &spec.inputs {
        let i = chip
            .inputs
            .iter()
            .position(|p| p.name.eq_ignore_ascii_case(n))
            .ok_or_else(|| CheckError(format!("{} has no input {n}", chip.name)))?;
        inputs.push((i, Logic::known(*v, chip.inputs.get(i).map_or(1, |p| p.width))));
    }
    let step = (spec.time_ps / 100).max(1);
    // With a trigger, wait for it up to 100 times the window (within the cap).
    let limit = if spec.trigger.is_some() {
        spec.time_ps.saturating_mul(100).min(MAX_CAPTURE_PS)
    } else {
        spec.time_ps
    };
    if spec.event {
        let mut sim = EventSim::new(nl, opts);
        for &(i, v) in &inputs {
            sim.set_input(i, v);
        }
        sim.settle();
        sim.attach_trace(rec);
        let start = sim.time_ps();
        while sim.time_ps() - start < limit && !sim.trace().is_some_and(|r| r.finished(sim.time_ps())) {
            sim.run_for(step);
        }
        let recorder = sim.take_trace().ok_or_else(|| CheckError("no recording".into()))?;
        Ok(Capture {
            recorder,
            end_ps: sim.time_ps(),
            engine: "event",
            events: sim.events(),
            violation_count: sim.violation_count(),
            violations: sim.violations().to_vec(),
            conflict_count: sim.conflict_count(),
            conflicts: sim.conflicts().to_vec(),
        })
    } else {
        let mut sim = Sim::new(nl, opts);
        for &(i, v) in &inputs {
            sim.set_input(i, v);
        }
        sim.settle();
        sim.attach_trace(rec);
        let start = sim.time_ps();
        while sim.time_ps() - start < limit && !sim.trace().is_some_and(|r| r.finished(sim.time_ps())) {
            sim.run_for(step);
        }
        let recorder = sim.take_trace().ok_or_else(|| CheckError("no recording".into()))?;
        Ok(Capture {
            recorder,
            end_ps: sim.time_ps(),
            engine: "compiled",
            events: 0,
            violation_count: 0,
            violations: Vec::new(),
            conflict_count: sim.conflict_count(),
            conflicts: Vec::new(),
        })
    }
}

/// Parses a trigger condition: `rise`, `fall`, `change` or a value (`0x3F`, `12`).
pub fn parse_condition(s: &str) -> Result<Condition, CheckError> {
    Ok(match s.trim().to_ascii_lowercase().as_str() {
        "rise" | "rising" => Condition::Rising,
        "fall" | "falling" => Condition::Falling,
        "change" | "changes" => Condition::Changes,
        x => {
            let v = if let Some(h) = x.strip_prefix("0x") {
                u64::from_str_radix(h, 16)
            } else {
                x.parse()
            };
            Condition::Equals(v.map_err(|_| CheckError(format!("{s}: use rise, fall, change or a value")))?)
        }
    })
}

/// Parses a time: `10us`, `500ns`, `2ms`, `100ps`, or nanoseconds.
pub fn parse_time(t: &str) -> Result<u64, CheckError> {
    let lower = t.trim().to_ascii_lowercase();
    let split = lower.find(|c: char| !c.is_ascii_digit()).unwrap_or(lower.len());
    let (n, unit) = lower.split_at(split);
    let n: u64 = n.parse().map_err(|_| CheckError(format!("{t} is not a time")))?;
    let mul = match unit {
        "ps" => 1,
        "" | "ns" => 1_000,
        "us" => 1_000_000,
        "ms" => 1_000_000_000,
        _ => return Err(CheckError(format!("{t}: use ps, ns, us or ms"))),
    };
    n.checked_mul(mul).ok_or_else(|| CheckError(format!("{t} is too long")))
}
