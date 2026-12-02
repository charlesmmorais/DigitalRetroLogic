//! `drl`: check, tabulate and verify DigitalRetroLogic circuits, and manage
//! projects, from the command line.
#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use drl_check::{format_table, truth_table, verify};
use drl_core::{ChipDef, Library};
use drl_engine_compiled::{Init, Options};
use drl_format::project::{self, Project, default_projects_dir};
use drl_format::{Dialect, compile};

const HELP: &str = "drl - DigitalRetroLogic command line

USAGE:
  drl check <file>... [-p PROJECT]            compile; print each chip's pins
  drl table <file> [CHIP] [-p PROJECT]        truth table (up to 12 input bits)
  drl verify <file> CHIP 'RULE' [-p PROJECT]  check a rule for every input combination
  drl stats <file> CHIP [-p PROJECT]          size of the flattened netlist
  drl chips -p PROJECT                        chips of a project, with their pins
  drl import <file> -p PROJECT                save a source into the project
  drl export CHIP -p PROJECT                  a project chip's source
  drl new NAME                                create a project
  drl projects                                list projects
  drl yosys <netlist.json> [MODULE] [CHIP]     a Yosys JSON netlist (synthesised Verilog)
                                              as .drl text, on standard output
  drl altair-disk <DBL.HEX> <disk.dsk>... [write]
                                              a disk Altair: the 88-DBL boot PROM at
                                              FF00h, the disks in drives A, B, ...;
                                              EXAMINE FF00h, RUN (CP/M boots); type
                                              at the console. write: save the disks
                                              back to their files on exit
  drl imsai <mpu-a-rom.hex> <disk.dsk>... [write]
                                              an IMSAI 8080: the MPU-A ROM boots the
                                              disks in the FIF (drives A-D); type at
                                              the console. write: save the disks on exit
  drl pdp8 <tape.bin> [START] [K]
                                              a PDP-8/E: the BIN tape loaded, started at
                                              START (octal, default 200), K words of
                                              memory in K (default 8); type at the
                                              teletype (FOCAL,1969: dec-08-ajae-pb)
  drl apple1 <wozmon.bin> [basic.bin] [transistors=DIR]
                                              an Apple I: the Woz Monitor (and Integer
                                              BASIC at E000, start it with E000R);
                                              type at its keyboard (end of input
                                              quits). transistors=DIR runs the
                                              Visual 6502 netlist in DIR (slow)
  drl hw <file> CHIP [family=LS|HC|HCT] [as=PART:FAMILY]... [prices=FILE.csv]
         [kicad=FILE.net] [bom=FILE.csv] [-p PROJECT]
                                              build the chip with real 74-series ICs:
                                              loose gates packed into packages, a
                                              100 nF capacitor per IC, a header with
                                              its pins; print the parts, the bill of
                                              materials and the electrical checks;
                                              write a KiCad netlist. The 74LS chips of
                                              library/ttl74.drl are always available
  drl logisim <file.circ> [CIRCUIT]           a Logisim-evolution circuit (and the
                                              subcircuits it uses) as .drl text
  drl cpm <file.com> [MAX_INSTRUCTIONS]       run a CP/M .COM program on the 8080
                                              simulator (BDOS console output only)
  drl trace <file> CHIP probes=A,B,... [time=10us] [trigger=NAME:rise|fall|change|VALUE]
            [pre=N] [set=NAME:VALUE]... [engine=event|compiled] [out=FILE.vcd]
                                              logic analyzer: run the chip (its clocks
                                              and oscillators run), record the probes,
                                              write a VCD file; report timing problems
  drl altair <tape> <loader.hex> [RAM_KB]     boot an Altair 8800 as in 1975: key the
                                              loader in on the front panel, sense
                                              switches A11/A10 up, RUN, read the tape;
                                              then type at its console (lines end with
                                              RETURN; end of input quits)

OPTIONS:
  -p, --project NAME   project whose chips the file may use
  --projects-dir DIR   where projects live (default: DRL_PROJECTS_DIR, or
                       Documents/DigitalRetroLogic/Projects)

Files ending in .dbl are read as DigitalBinaryLogic circuits, and files
ending in .circ as Logisim-evolution circuits (the main one, with the
subcircuits it uses).
Rule syntax: see docs/DRL-FORMAT.md, e.g. 'S + 256*COUT == X + Y + CIN'.
";

struct Args {
    words: Vec<String>,
    project: Option<String>,
    projects_dir: PathBuf,
}

fn parse_args() -> Result<Args, String> {
    let mut words = Vec::new();
    let mut project = None;
    let mut projects_dir = default_projects_dir();
    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        match a.as_str() {
            "-p" | "--project" => project = Some(it.next().ok_or("-p needs a project name")?),
            "--projects-dir" => projects_dir = PathBuf::from(it.next().ok_or("--projects-dir needs a folder")?),
            "-h" | "--help" => words.insert(0, "help".to_string()),
            _ => words.push(a),
        }
    }
    Ok(Args {
        words,
        project,
        projects_dir,
    })
}

fn open_project(args: &Args) -> Result<Option<Project>, String> {
    let Some(name) = &args.project else { return Ok(None) };
    let dir = if Path::new(name).join(project::PROJECT_FILE).is_file() {
        PathBuf::from(name)
    } else {
        args.projects_dir.join(name)
    };
    let p = Project::open(&dir).map_err(|e| format!("cannot open project '{name}': {e}"))?;
    for (file, e) in p.errors() {
        eprintln!("warning: project file {file}:{e}");
    }
    Ok(Some(p))
}

fn read_source(path: &str) -> Result<(String, Dialect), String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("cannot read {path}: {e}"))?;
    if path.to_ascii_lowercase().ends_with(".circ") {
        // A Logisim circuit: its main circuit and the subcircuits it uses.
        let r = drl_import::logisim::to_drl(&text, None).map_err(|e| format!("{path}: {e}"))?;
        for w in &r.warnings {
            eprintln!("warning: {w}");
        }
        return Ok((r.drl, Dialect::Drl));
    }
    Ok((text, Dialect::of_file(path).unwrap_or_default()))
}

/// Compiles `path` on top of the project; returns the library with its
/// chips, the chips of the file, and its dialect.
fn load(args: &Args, path: &str) -> Result<(Library, Vec<ChipDef>, Dialect), String> {
    let base = open_project(args)?.map(|p| p.library).unwrap_or_default();
    let (text, dialect) = read_source(path)?;
    let chips = compile(&text, &base, dialect).map_err(|errors| {
        errors
            .iter()
            .map(|e| format!("{path}:{e}"))
            .collect::<Vec<_>>()
            .join("\n")
    })?;
    let mut lib = base;
    for c in &chips {
        lib.insert(c.clone());
    }
    Ok((lib, chips, dialect))
}

fn pick<'a>(lib: &'a Library, chips: &'a [ChipDef], name: Option<&str>) -> Result<&'a ChipDef, String> {
    match name {
        Some(n) => lib.get(n).ok_or_else(|| format!("no chip named '{n}'")),
        None => chips.last().ok_or_else(|| "the file has no chips".to_string()),
    }
}

fn options(dialect: Dialect) -> Options {
    Options {
        init: if dialect == Dialect::Dbl { Init::Zero } else { Init::X },
        seed: 1,
    }
}

fn run(args: &Args) -> Result<(), String> {
    let w: Vec<&str> = args.words.iter().map(String::as_str).collect();
    match w.as_slice() {
        [] | ["help", ..] => print!("{HELP}"),
        ["check", files @ ..] if !files.is_empty() => {
            let mut failed = false;
            for f in files {
                match load(args, f) {
                    Ok((_, chips, _)) => {
                        for c in chips {
                            println!("{}", c.signature());
                        }
                    }
                    Err(e) => {
                        eprintln!("{e}");
                        failed = true;
                    }
                }
            }
            if failed {
                return Err("errors found".into());
            }
        }
        ["table", file, rest @ ..] if rest.len() <= 1 => {
            let (lib, chips, d) = load(args, file)?;
            let c = pick(&lib, &chips, rest.first().copied())?;
            let rows = truth_table(&lib, c, options(d)).map_err(|e| e.to_string())?;
            println!("{}", c.signature());
            print!("{}", format_table(c, &rows));
        }
        ["verify", file, chip, rule] => {
            let (lib, chips, d) = load(args, file)?;
            let c = pick(&lib, &chips, Some(chip))?;
            let r = verify(&lib, c, rule, 10, options(d)).map_err(|e| e.to_string())?;
            println!(
                "{}: {} of {} combinations pass ({} engine)",
                c.name, r.passed, r.combinations, r.engine
            );
            for f in &r.failures {
                let vals: Vec<String> = f
                    .values
                    .iter()
                    .map(|(k, v)| format!("{k}={}", v.map_or("x".into(), |v| v.to_string())))
                    .collect();
                println!("  FAIL {}: {}", vals.join(" "), f.message);
            }
            if r.failed > 0 {
                return Err(format!("{} combinations fail", r.failed));
            }
        }
        ["stats", file, chip] => {
            let (lib, chips, _) = load(args, file)?;
            let c = pick(&lib, &chips, Some(chip))?;
            let nl = drl_check::build(&lib, c).map_err(|e| e.to_string())?;
            let s = nl.stats();
            println!(
                "{}: {} nets, {} gates, {} resolved nets, {} other operations, {} parts",
                c.name, s.nets, s.gates, s.resolves, s.other_ops, s.parts
            );
        }
        ["chips"] => {
            let p = open_project(args)?.ok_or("give a project with -p")?;
            for c in p.library.iter() {
                println!("{}", c.signature());
            }
        }
        ["import", file] => {
            let mut p = open_project(args)?.ok_or("give a project with -p")?;
            let (text, dialect) = read_source(file)?;
            let stem = Path::new(file)
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("circuit")
                .to_string();
            let (name, chips) = p.save_source(&stem, &text, dialect)?;
            println!("saved {} into {} (Circuits/{name})", chips.join(", "), p.name());
        }
        ["export", chip] => {
            let p = open_project(args)?.ok_or("give a project with -p")?;
            print!(
                "{}",
                p.chip_source(chip)
                    .ok_or_else(|| format!("no project chip named '{chip}'"))?
            );
        }
        ["new", name] => {
            let dir = project::create(&args.projects_dir, name).map_err(|e| format!("cannot create '{name}': {e}"))?;
            println!("created {}", dir.display());
        }
        ["projects"] => {
            for p in project::list(&args.projects_dir) {
                println!("{p}");
            }
        }
        ["trace", file, chip, rest @ ..] => {
            let (lib, chips, d) = load(args, file)?;
            let c = pick(&lib, &chips, Some(chip))?.clone();
            trace(&lib, &c, rest, options(d))?;
        }
        ["altair", tape, loader, rest @ ..] if rest.len() <= 1 => {
            let ram_kb: usize = match rest.first() {
                Some(n) => n.parse().map_err(|_| format!("'{n}' is not a RAM size in KiB"))?,
                None => drl_machines::altair::DEFAULT_RAM / 1024,
            };
            altair(tape, loader, ram_kb)?;
        }
        ["altair-disk", prom, disks @ ..] if !disks.is_empty() => {
            let write = disks.last() == Some(&"write");
            let disks: Vec<&str> = disks.iter().copied().filter(|d| *d != "write").collect();
            altair_disk(prom, &disks, write)?;
        }
        ["imsai", rom, disks @ ..] if !disks.is_empty() => {
            let write = disks.last() == Some(&"write");
            let disks: Vec<&str> = disks.iter().copied().filter(|d| *d != "write").collect();
            imsai(rom, &disks, write)?;
        }
        ["pdp8", tape, rest @ ..] if rest.len() <= 2 => {
            let start = match rest.first() {
                Some(s) => u16::from_str_radix(s, 8).map_err(|_| format!("'{s}' is not an octal address"))?,
                None => 0o200,
            };
            let k: usize = match rest.get(1) {
                Some(k) => k.parse().map_err(|_| format!("'{k}' is not a memory size in K"))?,
                None => 8,
            };
            pdp8(tape, start, k)?;
        }
        ["apple1", monitor, rest @ ..] if rest.len() <= 2 => {
            let mut basic = None;
            let mut netlist = None;
            for r in rest {
                match r.strip_prefix("transistors=") {
                    Some(d) => netlist = Some(d.to_string()),
                    None => basic = Some(r.to_string()),
                }
            }
            apple1(monitor, basic.as_deref(), netlist.as_deref())?;
        }
        ["yosys", file, rest @ ..] if rest.len() <= 2 => {
            let json = std::fs::read_to_string(file).map_err(|e| format!("cannot read {file}: {e}"))?;
            let r = drl_import::yosys::to_drl(&json, rest.first().copied(), rest.get(1).copied())?;
            print!("{}", r.drl);
            eprintln!("{}: {} cells", r.chip, r.cells.values().sum::<usize>());
        }
        ["logisim", file, rest @ ..] if rest.len() <= 1 => {
            let xml = std::fs::read_to_string(file).map_err(|e| format!("cannot read {file}: {e}"))?;
            let r = drl_import::logisim::to_drl(&xml, rest.first().copied())?;
            print!("{}", r.drl);
            for w in &r.warnings {
                eprintln!("warning: {w}");
            }
            eprintln!("{}: chips {}", r.top, r.chips.join(", "));
        }
        ["cpm", file, rest @ ..] if rest.len() <= 1 => {
            let max: u64 = match rest.first() {
                Some(n) => n
                    .parse()
                    .map_err(|_| format!("'{n}' is not a number of instructions"))?,
                None => 50_000_000_000,
            };
            let bytes = std::fs::read(file).map_err(|e| format!("cannot read {file}: {e}"))?;
            let r = drl_machines::cpm::run_com(&bytes, max)?;
            print!("{}", r.output);
            eprintln!(
                "\n[{:?}: {} instructions, {} T-states = {:.1} s on a 2 MHz 8080; sha256 {}]",
                r.stop,
                r.instructions,
                r.cycles,
                r.cycles as f64 / 2e6,
                drl_machines::sha256::hex(&bytes)
            );
        }
        ["hw", file, chip, rest @ ..] => hw(args, file, chip, rest)?,
        _ => return Err(format!("unknown command\n\n{HELP}")),
    }
    Ok(())
}

fn hw(args: &Args, file: &str, chip: &str, rest: &[&str]) -> Result<(), String> {
    use drl_hw::{Family, bom, kicad};
    let family = |s: &str| Family::parse(s).ok_or_else(|| format!("'{s}' is not LS, HC or HCT"));
    let mut opts = drl_hw::Options::default();
    let (mut prices, mut net_out, mut bom_out) = (None, None, None);
    for r in rest {
        match r.split_once('=') {
            Some(("family", f)) => opts.family = family(f)?,
            Some(("as", pf)) => {
                let (p, f) = pf.split_once(':').ok_or_else(|| format!("as={pf}: give PART:FAMILY"))?;
                let catalog = drl_hw::Catalog::builtin()?;
                let part = catalog
                    .by_number(p)
                    .ok_or_else(|| format!("no part {p} in the catalog"))?;
                opts.per_part.insert(part.number.clone(), family(f)?);
            }
            Some(("prices", f)) => prices = Some(f.to_string()),
            Some(("kicad", f)) => net_out = Some(f.to_string()),
            Some(("bom", f)) => bom_out = Some(f.to_string()),
            _ => return Err(format!("unknown option '{r}'")),
        }
    }
    let base = open_project(args)?.map(|p| p.library).unwrap_or_default();
    let base = drl_hw::with_ttl(&base)?;
    let (text, dialect) = read_source(file)?;
    let chips = compile(&text, &base, dialect).map_err(|e| {
        e.iter().map(|e| format!("{file}:{e}")).collect::<Vec<_>>().join(
            "
",
        )
    })?;
    let mut lib = base;
    for c in chips {
        lib.insert(c);
    }
    let b = drl_hw::build(&lib, chip, &opts)?;
    let prices = match prices {
        Some(f) => bom::parse_prices(&std::fs::read_to_string(&f).map_err(|e| format!("cannot read {f}: {e}"))?),
        None => Default::default(),
    };
    let lines = bom::bom(&b.board, &prices);
    let ics: usize = b
        .board
        .comps
        .iter()
        .filter(|c| matches!(c.kind, drl_hw::pack::CompKind::Ic { .. }))
        .count();
    println!(
        "{}: {} ICs, {} components, {} wires",
        chip.to_ascii_uppercase(),
        ics,
        b.board.comps.len(),
        b.board.flat.wires()
    );
    if !b.board.packed.is_empty() {
        let p: Vec<String> = b.board.packed.iter().map(|(k, n)| format!("{n} {k}")).collect();
        println!("packed: {}", p.join(", "));
    }
    println!();
    for l in &lines {
        let price = l.price.as_ref().map_or_else(String::new, |p| {
            format!("  ${:.2} = ${:.2} ({})", p.unit, p.unit * l.quantity as f64, p.supplier)
        });
        println!(
            "{:>3} x {:<12} {:<40} {}{}",
            l.quantity,
            l.value,
            l.description,
            l.references.join(" "),
            price
        );
    }
    let (sum, missing) = bom::total(&lines);
    if !prices.is_empty() {
        println!(
            "
total ${sum:.2}{}",
            if missing > 0 {
                format!(" ({missing} lines without a price)")
            } else {
                String::new()
            }
        );
    }
    for (k, n) in &b.board.unsupported {
        println!("not built: {n} {k} (no 74-series part; put a memory or ROM chip on the board by hand)");
    }
    if b.findings.is_empty() {
        println!(
            "
electrical checks: no problems"
        );
    } else {
        println!();
        for f in &b.findings {
            println!("{:?}: {}: {}", f.severity, f.net, f.message);
        }
    }
    if let Some(f) = net_out {
        std::fs::write(&f, kicad::netlist(&b.board, file)).map_err(|e| format!("cannot write {f}: {e}"))?;
        eprintln!("wrote {f}");
    }
    if let Some(f) = bom_out {
        std::fs::write(&f, bom::to_csv(&lines)).map_err(|e| format!("cannot write {f}: {e}"))?;
        eprintln!("wrote {f}");
    }
    Ok(())
}

fn main() -> ExitCode {
    let args = match parse_args() {
        Ok(a) => a,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::FAILURE;
        }
    };
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

/// Boots an Altair 8800 from a tape and a HEX loader, then connects its
/// console to stdin/stdout, running at the real 2 MHz.
fn altair_disk(prom: &str, disks: &[&str], write: bool) -> Result<(), String> {
    use std::io::{BufRead, Write};
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    use drl_machines::altair::{Altair, CLOCK_HZ, Switch, hex_image};

    let hex = std::fs::read_to_string(prom).map_err(|e| format!("cannot read {prom}: {e}"))?;
    let (start, rom) = hex_image(&hex)?;
    if start != 0xFF00 {
        return Err(format!("{prom} starts at {start:04X}h; the boot PROM sits at FF00h"));
    }
    let mut m = Altair::default();
    m.prom = Some(rom);
    for (n, d) in disks.iter().enumerate().take(drl_machines::dcdd::DRIVES) {
        let image = std::fs::read(d).map_err(|e| format!("cannot read {d}: {e}"))?;
        m.disk.mount(n, image);
    }
    m.switches = 0xFF00;
    m.press(Switch::Examine);
    m.press(Switch::Run);
    eprintln!(
        "[Altair 8800 with an 88-DCDD: boot PROM at FF00h, {} disk(s); EXAMINE FF00h, RUN]",
        disks.len()
    );
    let (tx, rx) = mpsc::channel::<Option<String>>();
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines() {
            if tx.send(line.ok()).is_err() {
                return;
            }
        }
        let _ = tx.send(None);
    });
    let slice = CLOCK_HZ / 100;
    let mut out = std::io::stdout();
    let mut pending: std::collections::VecDeque<String> = std::collections::VecDeque::new();
    let mut eof = false;
    let mut quiet = 0u32;
    let mut tail: Vec<u8> = Vec::new();
    loop {
        let t = Instant::now();
        m.run(slice);
        let text = m.take_output();
        if text.is_empty() {
            quiet = quiet.saturating_add(1);
        } else {
            quiet = 0;
            let shown: Vec<u8> = text.into_iter().filter(|&b| b != 0).collect();
            tail.extend(&shown);
            let cut = tail.len().saturating_sub(8);
            tail.drain(..cut);
            out.write_all(&shown).map_err(|e| e.to_string())?;
            out.flush().map_err(|e| e.to_string())?;
        }
        while let Ok(line) = rx.try_recv() {
            match line {
                Some(l) => pending.push_back(l),
                None => eof = true,
            }
        }
        // Type the next line at a prompt (CP/M's A>, BASIC's Ok, a ? or :)
        // after a quiet moment, or after 3 s of quiet: typing while a
        // program loads or lists would interrupt it.
        let text = String::from_utf8_lossy(&tail).trim_end().to_string();
        let prompt = text.ends_with('>') || text.ends_with("Ok") || text.ends_with('?') || text.ends_with(':');
        if (prompt && quiet > 20) || quiet > 300 {
            if let Some(l) = pending.pop_front() {
                let mut keys = l.into_bytes();
                keys.push(0x0D);
                m.type_bytes(&keys);
                quiet = 0;
            } else if eof && quiet > 100 {
                break;
            }
        }
        if let Some(rest) = Duration::from_millis(10).checked_sub(t.elapsed()) {
            std::thread::sleep(rest);
        }
    }
    println!();
    if write {
        for (n, d) in disks.iter().enumerate() {
            if let Some(Some(drive)) = m.disk.drives.get(n)
                && drive.dirty
            {
                std::fs::write(d, &drive.image).map_err(|e| format!("cannot write {d}: {e}"))?;
                eprintln!("[saved {d}]");
            }
        }
    }
    Ok(())
}

/// Feeds stdin lines to a console at its prompts; shared by the disk
/// machines' commands.
struct Console {
    rx: std::sync::mpsc::Receiver<Option<String>>,
    pending: std::collections::VecDeque<String>,
    eof: bool,
    quiet: u32,
    tail: Vec<u8>,
}

impl Console {
    fn new() -> Console {
        use std::io::BufRead;
        let (tx, rx) = std::sync::mpsc::channel::<Option<String>>();
        std::thread::spawn(move || {
            for line in std::io::stdin().lock().lines() {
                if tx.send(line.ok()).is_err() {
                    return;
                }
            }
            let _ = tx.send(None);
        });
        Console {
            rx,
            pending: std::collections::VecDeque::new(),
            eof: false,
            quiet: 0,
            tail: Vec::new(),
        }
    }

    /// Shows output; returns the next line to type (with RETURN), or `None`;
    /// sets `done` when input has ended and the machine is quiet.
    fn step(&mut self, output: &[u8], done: &mut bool) -> Result<Option<Vec<u8>>, String> {
        use std::io::Write;
        if output.is_empty() {
            self.quiet = self.quiet.saturating_add(1);
        } else {
            self.quiet = 0;
            let shown: Vec<u8> = output.iter().copied().filter(|&b| b != 0).collect();
            self.tail.extend(&shown);
            let cut = self.tail.len().saturating_sub(8);
            self.tail.drain(..cut);
            let mut out = std::io::stdout();
            out.write_all(&shown).map_err(|e| e.to_string())?;
            out.flush().map_err(|e| e.to_string())?;
        }
        while let Ok(line) = self.rx.try_recv() {
            match line {
                Some(l) => self.pending.push_back(l),
                None => self.eof = true,
            }
        }
        let text = String::from_utf8_lossy(&self.tail).trim_end().to_string();
        // CP/M's A>, BASIC's Ok, FOCAL's *, a question.
        let prompt = text.ends_with('>')
            || text.ends_with("Ok")
            || text.ends_with('?')
            || text.ends_with(':')
            || text.ends_with('*');
        if (prompt && self.quiet > 20) || self.quiet > 300 {
            if let Some(l) = self.pending.pop_front() {
                self.quiet = 0;
                let mut keys = l.into_bytes();
                keys.push(0x0D);
                return Ok(Some(keys));
            }
            if self.eof && self.quiet > 100 {
                *done = true;
            }
        }
        Ok(None)
    }
}

fn imsai(rom: &str, disks: &[&str], write: bool) -> Result<(), String> {
    use std::time::{Duration, Instant};

    use drl_machines::altair::{Switch, hex_image};
    use drl_machines::imsai::{CLOCK_HZ, Imsai, ROM_BASE};

    let hex = std::fs::read_to_string(rom).map_err(|e| format!("cannot read {rom}: {e}"))?;
    let (start, image) = hex_image(&hex)?;
    if usize::from(start) != ROM_BASE {
        return Err(format!("{rom} starts at {start:04X}h; the MPU-A ROM sits at D800h"));
    }
    let mut m = Imsai::new(Some(image));
    for (n, d) in disks.iter().enumerate().take(4) {
        let image = std::fs::read(d).map_err(|e| format!("cannot read {d}: {e}"))?;
        m.fif.mount(n, image);
    }
    m.press(Switch::Run);
    eprintln!(
        "[IMSAI 8080: MPU-A ROM at D800h, {} disk(s) in the FIF; RUN]",
        disks.len()
    );
    let mut con = Console::new();
    let mut done = false;
    while !done {
        let t = Instant::now();
        m.run(CLOCK_HZ / 100);
        let out = m.take_output();
        if let Some(keys) = con.step(&out, &mut done)? {
            m.type_bytes(&keys);
        }
        if let Some(rest) = Duration::from_millis(10).checked_sub(t.elapsed()) {
            std::thread::sleep(rest);
        }
    }
    println!();
    if write {
        for (n, d) in disks.iter().enumerate().take(4) {
            if m.fif.dirty[n]
                && let Some(img) = &m.fif.drives[n]
            {
                std::fs::write(d, img).map_err(|e| format!("cannot write {d}: {e}"))?;
                eprintln!("[saved {d}]");
            }
        }
    }
    Ok(())
}

fn pdp8(tape: &str, start: u16, k: usize) -> Result<(), String> {
    use std::time::{Duration, Instant};

    use drl_machines::pdp8::Machine;

    let bytes = std::fs::read(tape).map_err(|e| format!("cannot read {tape}: {e}"))?;
    let mut m = Machine::new(k.clamp(4, 32));
    let n = m.load_tape(&bytes)?;
    m.start(start & 0o7777);
    eprintln!(
        "[PDP-8/E, {}K: {n} words from {tape}, started at {start:04o}]",
        k.clamp(4, 32)
    );
    let mut con = Console::new();
    let mut done = false;
    while !done && !m.cpu.halted {
        let t = Instant::now();
        m.run_for(10_000_000);
        let out = m.take_output();
        if let Some(keys) = con.step(out.as_bytes(), &mut done)? {
            let line: String = keys.iter().map(|&b| char::from(b)).collect();
            m.type_str(&line.replace('\r', "\n"));
        }
        if let Some(rest) = Duration::from_millis(10).checked_sub(t.elapsed()) {
            std::thread::sleep(rest);
        }
    }
    println!();
    if m.cpu.halted {
        eprintln!("[halted at {}:{:04o}]", m.cpu.if_, m.cpu.pc);
    }
    Ok(())
}

fn apple1(monitor: &str, basic: Option<&str>, netlist: Option<&str>) -> Result<(), String> {
    use std::io::{BufRead, Write};
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    use drl_machines::apple1::{Apple1, BASIC, CLOCK_HZ};

    let mon = std::fs::read(monitor).map_err(|e| format!("cannot read {monitor}: {e}"))?;
    let mut m = match netlist {
        Some(d) => Apple1::with_transistors(&mon, std::path::Path::new(d))?,
        None => Apple1::new(&mon),
    };
    if let Some(b) = basic {
        let bytes = std::fs::read(b).map_err(|e| format!("cannot read {b}: {e}"))?;
        m.load(BASIC, &bytes);
    }
    eprintln!(
        "[Apple I, {}: the Woz Monitor{}]",
        if m.transistors() {
            "6502 at transistor level"
        } else {
            "6502 simulator"
        },
        if basic.is_some() {
            ", Integer BASIC at E000 (E000R)"
        } else {
            ""
        }
    );
    let (tx, rx) = mpsc::channel::<Option<String>>();
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines() {
            if tx.send(line.ok()).is_err() {
                return;
            }
        }
        let _ = tx.send(None);
    });
    let slice = CLOCK_HZ / 100; // 10 ms
    let mut out = std::io::stdout();
    let mut pending: std::collections::VecDeque<String> = std::collections::VecDeque::new();
    let mut eof = false;
    let mut quiet = 0u32;
    loop {
        let t = Instant::now();
        m.run_cycles(if m.transistors() { 500 } else { slice });
        let text = m.take_output();
        if text.is_empty() {
            quiet = quiet.saturating_add(1);
        } else {
            quiet = 0;
            out.write_all(text.as_bytes()).map_err(|e| e.to_string())?;
            out.flush().map_err(|e| e.to_string())?;
        }
        while let Ok(line) = rx.try_recv() {
            match line {
                Some(l) => pending.push_back(l),
                None => eof = true,
            }
        }
        // Type the next line once the machine has read the last one.
        if m.keys_waiting() == 0 && quiet > 3 {
            if let Some(l) = pending.pop_front() {
                m.type_str(&l);
                m.type_str("\n");
                quiet = 0;
            } else if eof && quiet > 50 {
                println!();
                return Ok(());
            }
        }
        if !m.transistors()
            && let Some(rest) = Duration::from_millis(10).checked_sub(t.elapsed())
        {
            std::thread::sleep(rest);
        }
    }
}

fn altair(tape: &str, loader: &str, ram_kb: usize) -> Result<(), String> {
    use std::io::{BufRead, Write};
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    use drl_machines::altair::{Altair, CLOCK_HZ, Switch, hex_image};

    if !(1..=64).contains(&ram_kb) {
        return Err("RAM goes from 1 to 64 KiB".into());
    }
    let tape = std::fs::read(tape).map_err(|e| format!("cannot read {tape}: {e}"))?;
    let hex = std::fs::read_to_string(loader).map_err(|e| format!("cannot read {loader}: {e}"))?;
    let (start, boot) = hex_image(&hex)?;
    let mut m = Altair::new(ram_kb * 1024);
    m.key_in(start, &boot);
    m.switches = 0x0C00;
    m.press(Switch::Run);
    if !m.type_bytes(&tape) {
        return Err("the tape is too long".into());
    }
    eprintln!(
        "[Altair 8800, {ram_kb} KiB: loader keyed in at {start:04X}h, sense switches 0Ch, RUN, tape in the reader]"
    );
    let (tx, rx) = mpsc::channel::<Option<String>>();
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines() {
            if tx.send(line.ok()).is_err() {
                return;
            }
        }
        let _ = tx.send(None);
    });
    let slice = CLOCK_HZ / 100; // 10 ms of 8080 time
    let mut out = std::io::stdout();
    let mut pending: std::collections::VecDeque<Vec<u8>> = std::collections::VecDeque::new();
    let mut eof = false;
    let mut quiet = 0u32; // 10 ms slices without output
    loop {
        let t = Instant::now();
        let ran = m.run(slice);
        let text = m.take_output();
        if text.is_empty() {
            quiet = quiet.saturating_add(1);
        } else {
            quiet = 0;
            let shown: Vec<u8> = text.into_iter().filter(|&b| b != 0).collect();
            out.write_all(&shown).map_err(|e| e.to_string())?;
            out.flush().map_err(|e| e.to_string())?;
        }
        while let Ok(line) = rx.try_recv() {
            match line {
                Some(l) => {
                    let mut keys = l.into_bytes();
                    keys.push(0x0D); // RETURN
                    pending.push_back(keys);
                }
                None => eof = true,
            }
        }
        // Type the next line once the machine has read everything and gone
        // quiet, as a person typing after a prompt.
        if quiet >= 10 && m.sio[0].rx_pending() == 0 {
            match pending.pop_front() {
                Some(keys) => {
                    m.type_bytes(&keys);
                    quiet = 0;
                }
                None if eof || ran == 0 => {
                    println!();
                    return Ok(());
                }
                None => {}
            }
        }
        // Real time: 10 ms of 2 MHz per 10 ms of wall time.
        if let Some(rest) = Duration::from_millis(10).checked_sub(t.elapsed()) {
            std::thread::sleep(rest);
        }
    }
}

/// The logic analyzer on the command line.
fn trace(lib: &Library, c: &ChipDef, opts: &[&str], engine_opts: Options) -> Result<(), String> {
    use drl_check::capture::{CaptureSpec, capture, parse_condition, parse_time};

    let mut spec = CaptureSpec {
        time_ps: 10_000_000,
        pre: 1000,
        event: true,
        ..CaptureSpec::default()
    };
    let mut out = format!("{}.vcd", c.name.to_ascii_lowercase());
    let num = |x: &str| -> Result<u64, String> {
        let r = if let Some(h) = x.strip_prefix("0x") {
            u64::from_str_radix(h, 16)
        } else {
            x.parse()
        };
        r.map_err(|_| format!("{x} is not a number"))
    };
    for o in opts {
        let (k, v) = o.split_once('=').ok_or_else(|| format!("{o}: options are key=value"))?;
        match k {
            "probes" => {
                spec.probes = v
                    .split(',')
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect()
            }
            "time" => spec.time_ps = parse_time(v).map_err(|e| e.to_string())?,
            "pre" => spec.pre = v.parse().map_err(|_| format!("pre={v} is not a number"))?,
            "out" => out = v.to_string(),
            "engine" => {
                spec.event = match v {
                    "event" => true,
                    "compiled" => false,
                    _ => return Err("engine is event or compiled".into()),
                }
            }
            "set" => {
                let (n, x) = v.split_once(':').ok_or("set=NAME:VALUE")?;
                spec.inputs.push((n.to_string(), num(x)?));
            }
            "trigger" => {
                let (n, cond) = v.split_once(':').ok_or("trigger=NAME:rise|fall|change|VALUE")?;
                spec.trigger = Some((n.to_string(), parse_condition(cond).map_err(|e| e.to_string())?));
            }
            _ => return Err(format!("unknown option {k}")),
        }
    }
    let started = std::time::Instant::now();
    let cap = capture(lib, c, &spec, engine_opts).map_err(|e| e.to_string())?;
    std::fs::write(&out, cap.recorder.to_vcd()).map_err(|e| format!("cannot write {out}: {e}"))?;
    println!(
        "{} engine: {:.3} us simulated, {} events, {} setup/hold violations, {} bus conflicts",
        cap.engine,
        cap.end_ps as f64 / 1e6,
        cap.events,
        cap.violation_count,
        cap.conflict_count
    );
    for v in cap.violations.iter().take(10) {
        println!(
            "  {} violation at {:.3} us: {} input {} changed {:.1} ns from the edge (needs {:.1} ns)",
            v.kind,
            v.time_ps as f64 / 1e6,
            v.part,
            v.input,
            v.margin_ps as f64 / 1e3,
            v.required_ps as f64 / 1e3
        );
    }
    for k in cap.conflicts.iter().take(10) {
        let dur = k.end_ps.map_or("still on".to_string(), |e| {
            format!("{:.1} ns", (e - k.start_ps) as f64 / 1e3)
        });
        println!(
            "  conflict on net {} at {:.3} us, {dur}",
            k.net,
            k.start_ps as f64 / 1e6
        );
    }
    match (&spec.trigger, cap.recorder.triggered_at()) {
        (Some(_), None) => println!("the trigger did not fire"),
        (Some(_), Some(t)) => println!("triggered at {:.3} us", t as f64 / 1e6),
        _ => {}
    }
    println!(
        "{} changes on {} probes written to {out} ({:.2} s)",
        cap.recorder.changes().count(),
        cap.recorder.probes().len(),
        started.elapsed().as_secs_f64()
    );
    Ok(())
}
