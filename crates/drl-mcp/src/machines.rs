//! Machine tools: an Altair 8800 session the model operates through its
//! front panel and terminal, and a comparison of the pin-level 8080 with
//! the instruction-set simulator.
//!
//! Media (paper tapes, HEX loaders, `.COM` programs) come only from the
//! project's `media/` folder, by file name.

use std::collections::BTreeMap;

use drl_machines::altair::{Altair, CLOCK_HZ, DEFAULT_RAM, Switch, hex_image};
use drl_machines::cpm_pins::{PinOptions, run_com_pins};
use drl_parts::disasm8080::listing;
use flymcprust::prelude::*;
use schemars::JsonSchema;
use serde::Serialize;

use crate::Workspace;

/// Largest media file read, in bytes.
pub const MAX_MEDIA_BYTES: u64 = 1 << 20;
/// Most machine sessions open at once.
pub const MAX_SESSIONS: usize = 4;
/// Most simulated seconds one `altair_run` call runs (at 2 MHz).
pub const MAX_RUN_SECONDS: f64 = 120.0;
/// Most bytes of terminal output returned by one call.
pub const MAX_OUTPUT: usize = 16 * 1024;
/// Most bytes `read_memory` returns.
pub const MAX_READ: usize = 4096;
/// Most instructions `compare_reference` runs.
pub const MAX_COMPARE: u64 = 50_000_000;

/// Open sessions, by id.
#[derive(Default)]
pub struct Sessions {
    next: u32,
    altairs: BTreeMap<String, Altair>,
}

fn with_altair<T>(
    ws: &Workspace,
    id: &str,
    f: impl FnOnce(&mut Altair) -> Result<T, ToolError>,
) -> Result<T, ToolError> {
    let mut s = ws.sessions.lock().unwrap_or_else(|e| e.into_inner());
    let m = s
        .altairs
        .get_mut(id.trim())
        .ok_or_else(|| ToolError::user(format!("no machine session '{id}'; start one with altair_start")))?;
    f(m)
}

/// What the front panel shows.
#[derive(Debug, Serialize, JsonSchema)]
pub struct PanelState {
    /// Session id.
    pub session: String,
    /// RUN (true) or stopped (WAIT lamp lit).
    pub running: bool,
    /// Address lamps A15-A0, hex.
    pub address: String,
    /// Data lamps D7-D0, hex.
    pub data: String,
    /// Status lamps: the status byte of the last machine cycle, decoded.
    pub status: Vec<String>,
    /// INTE lamp.
    pub inte: bool,
    /// The address/data switches, hex (A15-A8 are the sense switches).
    pub switches: String,
    /// The CPU is halted (HLT).
    pub halted: bool,
    /// 8080 registers: A, BC, DE, HL, SP, PC, flags (S Z AC P CY).
    pub registers: String,
    /// T-states run since power-up.
    pub cycles: u64,
    /// Bytes still waiting in the console's input (keyboard or tape).
    pub input_waiting: usize,
}

fn state(id: &str, m: &Altair) -> PanelState {
    let l = m.lamps();
    let names = ["INTA", "WO", "STACK", "HLTA", "OUT", "M1", "INP", "MEMR"];
    let status = names
        .iter()
        .enumerate()
        .filter(|(i, _)| l.status >> i & 1 == 1)
        .map(|(_, n)| (*n).to_string())
        .collect();
    let c = &m.cpu;
    let f = c.f;
    let flag = |b: bool, ch: char| if b { ch } else { '-' };
    PanelState {
        session: id.to_string(),
        running: m.running(),
        address: format!("{:04X}", l.address),
        data: format!("{:02X}", l.data),
        status,
        inte: l.inte,
        switches: format!("{:04X}", m.switches),
        halted: c.halted,
        registers: format!(
            "A={:02X} BC={:04X} DE={:04X} HL={:04X} SP={:04X} PC={:04X} F={}{}{}{}{}",
            c.a,
            c.bc(),
            c.de(),
            c.hl(),
            c.sp,
            c.pc,
            flag(f.s, 'S'),
            flag(f.z, 'Z'),
            flag(f.ac, 'A'),
            flag(f.p, 'P'),
            flag(f.cy, 'C')
        ),
        cycles: c.cycles,
        input_waiting: m.sio[0].rx_pending(),
    }
}

fn parse_u16(s: &str) -> Result<u16, ToolError> {
    let t = s.trim().to_ascii_lowercase();
    let t = t.trim_end_matches('h');
    let v = if let Some(h) = t.strip_prefix("0x") {
        u16::from_str_radix(h, 16)
    } else if let Some(b) = t.strip_prefix("0b") {
        u16::from_str_radix(b, 2)
    } else {
        u16::from_str_radix(t, 16)
    };
    v.map_err(|_| ToolError::user(format!("'{s}' is not a 16-bit hex value (e.g. 0C00 or 0x0C00)")))
}

/// Starts an Altair 8800 (8080 at 2 MHz, RAM from 0000h, an 88-2SIO with
/// its port A at 10h/11h as the console, front panel), stopped, as at
/// power-up. Returns the session id used by the other machine tools.
///
/// # Arguments
/// * `ram_kb` - RAM in KiB, 1 to 64 (default 56: Altair BASIC's MEMORY SIZE probe wraps on a full 64).
#[tool(idempotent = false, open_world = false)]
pub async fn altair_start(ram_kb: Option<u32>, ws: State<Workspace>) -> Result<Json<PanelState>, ToolError> {
    let ram = match ram_kb {
        Some(k) if (1..=64).contains(&k) => k as usize * 1024,
        Some(_) => return Err(ToolError::user("ram_kb goes from 1 to 64")),
        None => DEFAULT_RAM,
    };
    let mut s = ws.sessions.lock().unwrap_or_else(|e| e.into_inner());
    if s.altairs.len() >= MAX_SESSIONS {
        return Err(ToolError::user(format!(
            "{MAX_SESSIONS} sessions are open; close one with machine_stop"
        )));
    }
    s.next += 1;
    let id = format!("altair-{}", s.next);
    let m = Altair::new(ram);
    let st = state(&id, &m);
    s.altairs.insert(id, m);
    Ok(Json(st))
}

/// Keys bytes into memory through the front panel, as a person would:
/// EXAMINE the address, DEPOSIT the first byte, DEPOSIT NEXT the rest. The
/// processor must be stopped. Give either `bytes` (hex, e.g.
/// "3E 03 D3 10") or `hex_file` (an Intel HEX file in the project's media
/// folder, e.g. a bootloader).
///
/// # Arguments
/// * `session` - From altair_start.
/// * `address` - Hex address to start at (ignored with hex_file, which carries its own).
/// * `bytes` - Hex bytes separated by spaces.
/// * `hex_file` - Intel HEX file name in the project's media folder.
/// * `project` - Project holding the media; omit for the default.
#[tool(open_world = false)]
pub async fn altair_key_in(
    session: String,
    address: Option<String>,
    bytes: Option<String>,
    hex_file: Option<String>,
    project: Option<String>,
    ws: State<Workspace>,
) -> Result<Json<PanelState>, ToolError> {
    let (addr, data) = match (bytes, hex_file) {
        (Some(b), None) => {
            let data: Vec<u8> = b
                .split(|c: char| c.is_whitespace() || c == ',')
                .filter(|t| !t.is_empty())
                .map(|t| u8::from_str_radix(t.trim_start_matches("0x"), 16))
                .collect::<Result<_, _>>()
                .map_err(|_| ToolError::user("bytes are hex values separated by spaces, e.g. \"3E 03 D3 10\""))?;
            (parse_u16(address.as_deref().unwrap_or("0"))?, data)
        }
        (None, Some(f)) => {
            let text = ws.media(project.as_deref(), &f)?;
            let text = String::from_utf8(text).map_err(|_| ToolError::user("the HEX file is not text"))?;
            hex_image(&text).map_err(ToolError::user)?
        }
        _ => return Err(ToolError::user("give either `bytes` or `hex_file`")),
    };
    if data.is_empty() || data.len() > 4096 {
        return Err(ToolError::user("key in 1 to 4096 bytes"));
    }
    with_altair(&ws, &session, |m| {
        if m.running() {
            return Err(ToolError::user(
                "the processor is running: press STOP first (altair_panel)",
            ));
        }
        m.key_in(addr, &data);
        Ok(Json(state(&session, m)))
    })
}

/// Sets the address/data switches and operates the control switches, in
/// order: STOP, RUN, SINGLE STEP, EXAMINE, EXAMINE NEXT, DEPOSIT,
/// DEPOSIT NEXT, RESET. EXAMINE loads the address switches into the
/// program counter; DEPOSIT writes the low eight switches. A15-A8 are also
/// the sense switches (`IN 0FFh`): for 8K BASIC on the 2SIO set A11 and A10
/// (switches 0C00) after EXAMINE 0000 and before RUN.
///
/// # Arguments
/// * `session` - From altair_start.
/// * `switches` - Optional new switch positions, hex (applied before `press`).
/// * `press` - Control switches to operate, in order.
#[tool(open_world = false)]
pub async fn altair_panel(
    session: String,
    switches: Option<String>,
    press: Option<Vec<String>>,
    ws: State<Workspace>,
) -> Result<Json<PanelState>, ToolError> {
    let sw = switches.as_deref().map(parse_u16).transpose()?;
    let mut actions = Vec::new();
    for p in press.unwrap_or_default() {
        let names: Vec<&str> = Switch::ALL.iter().map(|(_, n)| *n).collect();
        actions.push(
            Switch::by_name(&p)
                .ok_or_else(|| ToolError::user(format!("'{p}' is not a panel switch; use {}", names.join(", "))))?,
        );
    }
    with_altair(&ws, &session, |m| {
        if let Some(v) = sw {
            m.switches = v;
        }
        for a in actions {
            m.press(a);
        }
        Ok(Json(state(&session, m)))
    })
}

/// Puts a paper tape (a file in the project's media folder, e.g.
/// "8K BASIC Ver 3-2.tap") in the console's reader: its bytes arrive on
/// 2SIO port A, as from a Teletype's tape reader.
///
/// # Arguments
/// * `session` - From altair_start.
/// * `file` - Tape file name in the project's media folder.
/// * `project` - Project holding the media; omit for the default.
#[tool(open_world = false)]
pub async fn altair_load_tape(
    session: String,
    file: String,
    project: Option<String>,
    ws: State<Workspace>,
) -> Result<Json<PanelState>, ToolError> {
    let tape = ws.media(project.as_deref(), &file)?;
    with_altair(&ws, &session, |m| {
        if !m.type_bytes(&tape) {
            return Err(ToolError::user("the console input is full"));
        }
        Ok(Json(state(&session, m)))
    })
}

/// What a run printed.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RunResult {
    /// What the console printed during the run.
    pub output: String,
    /// True if the output was cut at 16 KiB.
    pub truncated: bool,
    /// Simulated seconds run (at 2 MHz).
    pub seconds: f64,
    /// Why the run ended: `until` (the text appeared), `time`, `halted` or `stopped`.
    pub stopped_by: String,
    /// The panel afterwards.
    pub panel: PanelState,
}

/// Types `input` on the console's keyboard (a newline becomes RETURN) and
/// runs the machine (the RUN switch must be on) for up to `seconds` of
/// 2 MHz time, or until the console prints `until`. Returns what the
/// console printed. Use it to talk to BASIC: e.g. input "PRINT 2+2\n",
/// until "OK".
///
/// # Arguments
/// * `session` - From altair_start.
/// * `input` - Keys to type first (optional).
/// * `seconds` - Most simulated seconds to run (default 10, at most 120).
/// * `until` - Stop as soon as the output contains this text.
#[tool(open_world = false)]
pub async fn altair_run(
    session: String,
    input: Option<String>,
    seconds: Option<f64>,
    until: Option<String>,
    ws: State<Workspace>,
) -> Result<Json<RunResult>, ToolError> {
    let secs = seconds.unwrap_or(10.0);
    if !(secs > 0.0 && secs <= MAX_RUN_SECONDS) {
        return Err(ToolError::user(format!("seconds goes from 0 to {MAX_RUN_SECONDS}")));
    }
    let budget = (secs * CLOCK_HZ as f64) as u64;
    with_altair(&ws, &session, |m| {
        if let Some(text) = input {
            let keys: Vec<u8> = text.bytes().map(|b| if b == b'\n' { b'\r' } else { b }).collect();
            if !m.type_bytes(&keys) {
                return Err(ToolError::user("the console input is full"));
            }
        }
        let mut out = String::new();
        let mut ran = 0u64;
        let stopped_by = loop {
            if !m.running() {
                break "stopped";
            }
            if ran >= budget {
                break "time";
            }
            let n = m.run((CLOCK_HZ / 100).min(budget - ran));
            ran += n;
            out.push_str(&String::from_utf8_lossy(&m.take_output()));
            if until.as_deref().is_some_and(|u| !u.is_empty() && out.contains(u)) {
                break "until";
            }
            if n == 0 {
                break "halted";
            }
        };
        let truncated = out.len() > MAX_OUTPUT;
        if truncated {
            let mut cut = out.len() - MAX_OUTPUT;
            while !out.is_char_boundary(cut) {
                cut += 1;
            }
            out = out.split_off(cut);
        }
        Ok(Json(RunResult {
            output: out,
            truncated,
            seconds: ran as f64 / CLOCK_HZ as f64,
            stopped_by: stopped_by.into(),
            panel: state(&session, m),
        }))
    })
}

/// The front panel, the 8080's registers and counters of a session.
///
/// # Arguments
/// * `session` - From altair_start.
#[tool(read_only, idempotent, open_world = false)]
pub async fn machine_state(session: String, ws: State<Workspace>) -> Result<Json<PanelState>, ToolError> {
    with_altair(&ws, &session, |m| Ok(Json(state(&session, m))))
}

/// Memory of a session as a hex dump (16 bytes a line, with ASCII).
///
/// # Arguments
/// * `session` - From altair_start.
/// * `address` - Hex start address.
/// * `length` - Bytes, 1 to 4096 (default 256).
#[tool(read_only, idempotent, open_world = false)]
pub async fn read_memory(
    session: String,
    address: String,
    length: Option<usize>,
    ws: State<Workspace>,
) -> Result<String, ToolError> {
    let start = parse_u16(&address)?;
    let len = length.unwrap_or(256);
    if !(1..=MAX_READ).contains(&len) {
        return Err(ToolError::user(format!("length goes from 1 to {MAX_READ}")));
    }
    with_altair(&ws, &session, |m| {
        let mut out = String::new();
        for row in (0..len).step_by(16) {
            let a = start.wrapping_add(row as u16);
            let bytes: Vec<u8> = (0..16.min(len - row))
                .map(|k| m.mem[usize::from(a.wrapping_add(k as u16))])
                .collect();
            let hex: Vec<String> = bytes.iter().map(|b| format!("{b:02X}")).collect();
            let ascii: String = bytes
                .iter()
                .map(|&b| if (0x20..0x7F).contains(&b) { char::from(b) } else { '.' })
                .collect();
            out.push_str(&format!("{a:04X}  {:<47}  {ascii}\n", hex.join(" ")));
        }
        Ok(out)
    })
}

/// Disassembles 8080 code in a session's memory (Intel mnemonics).
///
/// # Arguments
/// * `session` - From altair_start.
/// * `address` - Hex start address (default: the program counter).
/// * `count` - Instructions, 1 to 200 (default 20).
#[tool(read_only, idempotent, open_world = false)]
pub async fn disassemble(
    session: String,
    address: Option<String>,
    count: Option<usize>,
    ws: State<Workspace>,
) -> Result<String, ToolError> {
    let n = count.unwrap_or(20);
    if !(1..=200).contains(&n) {
        return Err(ToolError::user("count goes from 1 to 200"));
    }
    let addr = address.as_deref().map(parse_u16).transpose()?;
    with_altair(&ws, &session, |m| Ok(listing(&m.mem, addr.unwrap_or(m.cpu.pc), n)))
}

/// Closes a machine session.
///
/// # Arguments
/// * `session` - From altair_start.
#[tool(open_world = false)]
pub async fn machine_stop(session: String, ws: State<Workspace>) -> Result<String, ToolError> {
    let mut s = ws.sessions.lock().unwrap_or_else(|e| e.into_inner());
    match s.altairs.remove(session.trim()) {
        Some(_) => Ok(format!("closed {session}")),
        None => Err(ToolError::user(format!("no machine session '{session}'"))),
    }
}

/// Result of a comparison.
#[derive(Debug, Serialize, JsonSchema)]
pub struct CompareResult {
    /// True if every instruction matched.
    pub ok: bool,
    /// Instructions compared.
    pub instructions: u64,
    /// T-states run on the pins.
    pub states: u64,
    /// What the program printed (BDOS functions 2 and 9).
    pub output: String,
    /// The first difference, if any.
    pub divergence: Option<String>,
}

/// Runs a CP/M `.COM` program (from the project's media folder) on the
/// pin-level 8080 and on the instruction-set simulator side by side,
/// comparing every instruction's bus cycles, T-states and registers. Use
/// it to check the pin view against the reference (e.g. with TST8080.COM).
///
/// # Arguments
/// * `program` - `.COM` file name in the project's media folder.
/// * `max_instructions` - Most instructions to compare (default 10 000 000).
/// * `wait_states` - Wait states to insert in every memory read (default 0).
/// * `project` - Project holding the media; omit for the default.
#[tool(read_only, open_world = false)]
pub async fn compare_reference(
    program: String,
    max_instructions: Option<u64>,
    wait_states: Option<u8>,
    project: Option<String>,
    ws: State<Workspace>,
) -> Result<Json<CompareResult>, ToolError> {
    let bytes = ws.media(project.as_deref(), &program)?;
    let max = max_instructions.unwrap_or(10_000_000).min(MAX_COMPARE);
    let opts = PinOptions {
        wait_states: wait_states.unwrap_or(0).min(8),
        lockstep: true,
    };
    Ok(Json(match run_com_pins(&bytes, max, opts) {
        Ok(r) => CompareResult {
            ok: true,
            instructions: r.instructions,
            states: r.cycles,
            output: r.output,
            divergence: None,
        },
        Err(d) => CompareResult {
            ok: false,
            instructions: d.instruction,
            states: 0,
            output: String::new(),
            divergence: Some(d.message),
        },
    }))
}
