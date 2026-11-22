//! Simulation of the chip being edited.
//!
//! The drawing is written as `.drl` text ([`super::text::to_drl`]),
//! compiled with the project's chips and run on the compiled engine on a
//! thread of its own (as Digital Logic Sim does), advancing simulated time
//! so that clocks tick. Every pin of the drawing reads its value through a
//! [`Probe`].

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use drl_core::{Library, Logic, flatten};
use drl_engine_compiled::{Init, Options, Sim};
use drl_format::{Dialect, compile};

use super::boxes::{ChipLibrary, Key};
use super::model::{ChipDescription, PinAddress};
use super::text::{Names, const_text, parse_number, to_drl};

/// Name of the edited chip while it is simulated.
pub const EDITING: &str = "EDITING__";

/// Where a pin's value comes from.
#[derive(Clone, Debug, PartialEq)]
pub enum Probe {
    /// A named net of the netlist.
    Net(String),
    /// A constant.
    Const(Logic),
    /// Bits `lo..lo+w` of another probe.
    Slice(Box<Probe>, u32, u32),
    /// Probes side by side, the first in the high bits, with their widths.
    Concat(Vec<(Probe, u32)>),
    /// Nothing drives it.
    Float(u32),
}

/// Reads a probe from a simulation.
pub fn read(sim: &Sim, p: &Probe) -> Logic {
    match p {
        Probe::Net(n) => sim.probe(n).unwrap_or_else(|| Logic::x(1)),
        Probe::Const(v) => *v,
        Probe::Slice(inner, lo, w) => read(sim, inner).slice(*lo, *w),
        Probe::Concat(parts) => {
            let mut v = Logic::ZERO;
            let mut lo = 0;
            for (p, w) in parts.iter().rev() {
                v = v.with_slice(lo, *w, read(sim, p));
                lo += w;
            }
            v
        }
        Probe::Float(w) => Logic::z(*w),
    }
}

/// Probes of every pin of the drawing.
pub fn probes(chip: &ChipDescription, lib: &ChipLibrary) -> HashMap<PinAddress, Probe> {
    let names = Names::of(chip);
    let mut out = HashMap::new();
    let mut first_driver: HashMap<PinAddress, PinAddress> = HashMap::new();
    for w in &chip.wires {
        first_driver.entry(w.target_pin_address).or_insert(w.source_pin_address);
    }
    fn source(
        chip: &ChipDescription,
        lib: &ChipLibrary,
        names: &Names,
        first: &HashMap<PinAddress, PinAddress>,
        a: PinAddress,
        depth: usize,
    ) -> Probe {
        if depth > 64 {
            return Probe::Float(1);
        }
        if let Some(p) = chip.input_pins.iter().find(|p| p.id == a.owner) {
            return Probe::Net(names.by_id.get(&p.id).cloned().unwrap_or_default());
        }
        let Some(s) = chip.sub_chips.iter().find(|s| s.id == a.owner) else {
            return Probe::Float(1);
        };
        let (Some(d), Some(k)) = (lib.get(&s.name), lib.key(&s.name)) else {
            return Probe::Float(1);
        };
        let inst = names.by_id.get(&s.id).cloned().unwrap_or_default();
        let Some(idx) = d.output_pins.iter().position(|p| p.id == a.pin) else {
            return Probe::Float(1);
        };
        let input = |k: usize| -> Probe {
            d.input_pins.get(k).map_or(Probe::Float(1), |p| {
                first
                    .get(&PinAddress::new(s.id, p.id))
                    .map_or(Probe::Float(p.width), |src| {
                        source(chip, lib, names, first, *src, depth + 1)
                    })
            })
        };
        match k {
            Key::Const(w) => {
                let v = parse_number(&s.options).unwrap_or(0);
                let _ = const_text;
                Probe::Const(Logic::known(v & drl_core::mask(w), w))
            }
            Key::Split(w, parts) => {
                let hi: u32 = parts[..idx].iter().sum();
                let lo = w - hi - parts[idx];
                Probe::Slice(Box::new(input(0)), lo, parts[idx])
            }
            Key::Bits { lo, n, .. } => Probe::Slice(Box::new(input(0)), lo, n),
            Key::Join(parts) => Probe::Concat(parts.iter().enumerate().map(|(i, w)| (input(i), *w)).collect()),
            Key::Builtin { .. } if d.output_pins.len() == 1 => Probe::Net(inst),
            _ => Probe::Net(format!("{inst}.{}", d.output_pins[idx].name)),
        }
    }
    for p in &chip.input_pins {
        out.insert(
            PinAddress::dev_pin(p.id),
            source(chip, lib, &names, &first_driver, PinAddress::dev_pin(p.id), 0),
        );
    }
    for p in &chip.output_pins {
        let n = names.by_id.get(&p.id).cloned().unwrap_or_default();
        out.insert(PinAddress::dev_pin(p.id), Probe::Net(n));
    }
    for s in &chip.sub_chips {
        let Some(d) = lib.get(&s.name) else { continue };
        for p in &d.output_pins {
            let a = PinAddress::new(s.id, p.id);
            out.insert(a, source(chip, lib, &names, &first_driver, a, 0));
        }
        for p in &d.input_pins {
            let a = PinAddress::new(s.id, p.id);
            let v = first_driver.get(&a).map_or(Probe::Float(p.width), |src| {
                source(chip, lib, &names, &first_driver, *src, 0)
            });
            out.insert(a, v);
        }
    }
    out
}

/// The simulation of the edited chip.
#[derive(Default)]
pub struct Simulator {
    sim: Option<Sim>,
    probes: HashMap<PinAddress, Probe>,
    /// Input pin name and its value.
    inputs: HashMap<i32, (String, Logic)>,
    /// Terminal instance names by subchip id.
    terminals: HashMap<i32, String>,
    /// Why the chip does not simulate.
    pub error: Option<String>,
    /// The text that is simulated.
    pub text: String,
}

impl Simulator {
    /// Builds the simulation of `chip` with the project's chips; with
    /// `unknown`, flip-flops and memories power up as `x`, else as 0.
    pub fn build(chip: &ChipDescription, lib: &ChipLibrary, unknown: bool) -> Simulator {
        let text = to_drl(chip, lib, EDITING);
        let probes = probes(chip, lib);
        let names = Names::of(chip);
        let inputs = chip
            .input_pins
            .iter()
            .map(|p| {
                (
                    p.id,
                    (
                        names.by_id.get(&p.id).cloned().unwrap_or_default(),
                        Logic::known(0, p.width),
                    ),
                )
            })
            .collect();
        let terminals = chip
            .sub_chips
            .iter()
            .filter(|s| {
                lib.get(&s.name)
                    .is_some_and(|d| d.chip_type == super::model::ChipType::Terminal)
            })
            .map(|s| (s.id, names.by_id.get(&s.id).cloned().unwrap_or_default()))
            .collect();
        let mut s = Simulator {
            sim: None,
            probes,
            inputs,
            terminals,
            error: None,
            text,
        };
        match build_sim(&s.text, &lib.drl, unknown) {
            Ok(sim) => s.sim = Some(sim),
            Err(e) => s.error = Some(e),
        }
        // The input pins start at 0.
        let start: Vec<(i32, Logic)> = s.inputs.iter().map(|(k, (_, v))| (*k, *v)).collect();
        for (id, v) in start {
            s.set_dev_input(id, v);
        }
        s
    }

    /// Keeps the input values of `old` for the pins that are still there.
    pub fn keep_inputs(&mut self, old: &HashMap<i32, Logic>) {
        let ids: Vec<i32> = self.inputs.keys().copied().collect();
        for id in ids {
            if let Some(v) = old.get(&id) {
                self.set_dev_input(id, *v);
            }
        }
    }

    /// Sets an input pin of the edited chip.
    pub fn set_dev_input(&mut self, id: i32, v: Logic) {
        let Some((name, cur)) = self.inputs.get_mut(&id) else {
            return;
        };
        *cur = v;
        if let Some(sim) = self.sim.as_mut()
            && let Some(i) = sim.input_index(name)
        {
            sim.set_input(i, v);
            sim.settle();
        }
    }

    /// The value at a pin of the drawing.
    pub fn pin_state(&self, a: PinAddress) -> Option<Logic> {
        let sim = self.sim.as_ref()?;
        if let Some((_, v)) = self.inputs.get(&a.owner).filter(|_| a.pin == 0) {
            return Some(*v);
        }
        self.probes.get(&a).map(|p| read(sim, p))
    }

    /// Runs `ps` picoseconds of circuit time (clocks tick).
    pub fn run_for(&mut self, ps: u64) {
        if let Some(sim) = self.sim.as_mut() {
            sim.run_for(ps);
        }
    }

    /// Simulated time, picoseconds.
    pub fn time_ps(&self) -> u64 {
        self.sim.as_ref().map_or(0, Sim::time_ps)
    }

    /// Bus conflicts so far.
    pub fn conflicts(&self) -> u64 {
        self.sim.as_ref().map_or(0, Sim::conflict_count)
    }

    /// What a terminal placed as subchip `id` printed.
    pub fn printed(&self, id: i32) -> Vec<u8> {
        let (Some(sim), Some(path)) = (self.sim.as_ref(), self.terminals.get(&id)) else {
            return Vec::new();
        };
        sim.printed(path).map(<[u8]>::to_vec).unwrap_or_default()
    }

    /// Types a key into the terminal placed as subchip `id`.
    pub fn type_into_terminal(&mut self, id: i32, byte: u8) -> bool {
        let (Some(sim), Some(path)) = (self.sim.as_mut(), self.terminals.get(&id)) else {
            return false;
        };
        let ok = sim.type_key(path, byte);
        sim.settle();
        ok
    }
}

fn build_sim(text: &str, project: &Library, unknown: bool) -> Result<Sim, String> {
    let chips = compile(text, project, Dialect::Drl)
        .map_err(|e| e.iter().map(ToString::to_string).collect::<Vec<_>>().join("; "))?;
    let top = chips.into_iter().next().ok_or("nothing to simulate")?;
    let nl = flatten(project, &top).map_err(|e| e.0)?;
    let init = if unknown { Init::X } else { Init::Zero };
    Ok(Sim::new(
        nl,
        Options {
            init,
            ..Options::default()
        },
    ))
}

// ------------------------------------------------------------------------
// The simulation thread
// ------------------------------------------------------------------------

const MAX_BATCH: Duration = Duration::from_millis(4);

/// What the UI and the simulation thread share.
pub struct Shared {
    /// The simulation.
    pub sim: Simulator,
    /// Time stands still.
    pub paused: bool,
    /// Run one step while paused.
    pub step_once: bool,
    /// Circuit time per real second, picoseconds.
    pub ps_per_second: u64,
    /// Circuit time per real second reached, picoseconds.
    pub measured_ps_per_second: f64,
}

/// Runs the simulation on its own thread.
pub struct SimRunner {
    shared: Arc<Mutex<Shared>>,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl SimRunner {
    /// Starts the thread.
    pub fn start(sim: Simulator, ps_per_second: u64, paused: bool) -> SimRunner {
        let shared = Arc::new(Mutex::new(Shared {
            sim,
            paused,
            step_once: false,
            ps_per_second,
            measured_ps_per_second: 0.0,
        }));
        let stop = Arc::new(AtomicBool::new(false));
        let handle = {
            let shared = Arc::clone(&shared);
            let stop = Arc::clone(&stop);
            std::thread::Builder::new()
                .name("drl-editor-sim".into())
                .spawn(move || run(&shared, &stop))
                .ok()
        };
        SimRunner { shared, stop, handle }
    }

    /// The shared state.
    pub fn lock(&self) -> MutexGuard<'_, Shared> {
        self.shared.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

impl Drop for SimRunner {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

fn run(shared: &Mutex<Shared>, stop: &AtomicBool) {
    let mut last = Instant::now();
    let mut window = (Instant::now(), 0u64);
    while !stop.load(Ordering::Relaxed) {
        {
            let mut s = shared.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            let now = Instant::now();
            let dt = (now - last).as_secs_f64().min(0.1);
            last = now;
            if s.paused {
                if s.step_once {
                    // One step: a tenth of a second of circuit time.
                    let ps = (s.ps_per_second / 10).max(1);
                    s.sim.run_for(ps);
                    s.step_once = false;
                }
                s.measured_ps_per_second = 0.0;
            } else {
                let ps = (s.ps_per_second as f64 * dt) as u64;
                let start = Instant::now();
                let t0 = s.sim.time_ps();
                // Big jumps in small pieces, so the lock is let go often.
                let piece = (ps / 8).max(1);
                let mut done = 0;
                while done < ps && start.elapsed() < MAX_BATCH {
                    s.sim.run_for(piece.min(ps - done));
                    done += piece;
                }
                window.1 += s.sim.time_ps() - t0;
                let el = window.0.elapsed().as_secs_f64();
                if el >= 0.5 {
                    s.measured_ps_per_second = window.1 as f64 / el;
                    window = (Instant::now(), 0);
                }
            }
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}
