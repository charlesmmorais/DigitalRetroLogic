# DigitalRetroLogic — design

DigitalRetroLogic (DRL) is a digital logic simulator in Rust for rebuilding
real vintage processors and computers (Altair 8800 and other S-100 machines
with an Intel 8080, the IMSAI 8080, the PDP-8, the Apple I) and running their
original software: Altair BASIC, CP/M, and the 8080 test programs CPUDIAG and
8080EXER.

It is the third project in a family:

| Project | What it is | What DRL keeps | What DRL fixes |
| --- | --- | --- | --- |
| DigitalTernaryLogic (DTL) | Balanced-ternary port of Sebastian Lague's Digital Logic Sim, egui app, text format, MCP server | The workflow: text format → check → test → save, driven by people or an AI model | — |
| DigitalBinaryLogic (DBL) | NAND-only binary sibling: flat netlist compiled from a chip hierarchy, SCC ordering, `.dbl` format, CLI, `dbl-mcp`, B8 computer | The flattener, SCC ordering, the rule checker, the MCP server shape and its safety limits, the "verify every chip before the next uses it" method | Zero delay (RAM needed `NOT(CLK)`), fixed widths 1/4/8/12/16, NAND only, no real chips, random resolution of bus conflicts |

Sections marked **Choice** list options for a decision with lasting impact.
The recommended option comes first; the owner's answer is recorded under
[Decisions](#13-decisions).

---

## 1. Goals and non-goals

**Goals**

1. Model real chips by their datasheets, at the pins, with real timing where
   it matters, and real machines by their schematics.
2. Run original software unmodified, at real speed (2 MHz 8080) or faster.
3. Let one design mix levels of detail: a behavioral 8080 on a board of
   gate-level 74xx chips, or a transistor-level 6502 next to behavioral RAM.
4. Prove levels equivalent instead of trusting them.
5. Stay drivable by an AI model through MCP and text files, as DBL is.
6. Efficiency, simplicity, security: no `unsafe`, few dependencies, bounded
   inputs, deterministic runs.

**Non-goals (for now)**

- Analog simulation (SPICE). Switch-level is the lowest level.
- Shipping copyrighted ROMs or software. Users supply them (see §11).
- A full HDL. Verilog comes in through Yosys netlists, not a Verilog parser.

---

## 2. Evolve DBL or start fresh?

| Option | For | Against |
| --- | --- | --- |
| **A. New repository, port DBL code module by module (recommended)** | DBL stays a finished, verified project (B8, its tests, its MCP users). DRL's core types differ from the first line: 64-bit 4-state values, strengths, time. Porting lets each module be rewritten for those types and keep its tests | Some code is copied; fixes in one do not reach the other automatically |
| B. Evolve DBL in place (new crates beside `dbl-core`) | One codebase, history kept | Every core type changes (`PinState` is 16 bits + floating, `Op::Nand` is the only gate, the clock is a step counter); the B8 and the "NAND only" idea would have to be kept working through a rewrite; the result is neither project |
| C. Fresh, without DBL code | Clean slate | Throws away tested work: the flattener, SCC ordering, the `.dbl` parser structure, the rule language, the MCP sandbox |

**Recommendation: A.** What is ported, and from where:

| From DBL | To DRL | Change |
| --- | --- | --- |
| `sim.rs` flattener (pins as aliases, merges for multiple drivers, state carried over by hierarchy key) | `drl-core::netlist` (the IR every engine compiles from) | Widths 1..64, strengths, delays; merges become resolution functions that report conflicts |
| `sim.rs` Tarjan SCC + depth-first order inside loops | `drl-engine-compiled` | Unchanged algorithm |
| `sim.rs` PCG generator | `drl-core::rng` | Unchanged (no `rand` dependency) |
| `netlist.rs` lexer/parser/exporter | `drl-format` (`.drl`) | New declarations (§9) |
| `verify.rs` rule language | `drl-core::rules` | 64-bit values; runs on the bit-parallel engine |
| `dbl-mcp` workspace, path sandbox, limits, tool set | `drl-mcp` | More tools (§10) |
| `dbl-app` canvas and editor | `drl-app` (phase 6½) | Keeps the DLS-derived code under `LICENSE-DLS` |

DBL and DTL circuits stay usable through import (§8).

---

## 3. Signal model

### 3.1 Values

A net has a width from **1 to 64 bits**, any number (DBL allowed only
1/4/8/12/16). Each bit is one of four values: `0`, `1`, `X` (unknown or
conflict) and `Z` (not driven). A net's value is stored as bit planes, so
operations work on all bits at once:

```rust
pub struct Logic {
    val: u64, // bit value where known
    unk: u64, // 1 = X or Z
    z:   u64, // 1 = Z (implies unk)
}
```

Gates see `Z` as `X` on an input (a TTL input left open reads high; that is
modelled by a pull-up part where a schematic relies on it, not by a hidden
rule).

### 3.2 Strengths and resolution

Every **driver** of a net has, per bit, a strength:

| Strength | Comes from | Example |
| --- | --- | --- |
| `Strong` | totem-pole output, NMOS pull-down | 74LS00 output |
| `Weak` | resistor pull-up/down, bus keeper, NMOS depletion load | 1 kΩ pull-up on an S-100 line |
| `Charge` | a floating node keeping its last value for a while | NMOS dynamic latch, precharged bus |
| `Z` | output disabled | 74LS244 with `/G` high |

Resolution per bit: the strongest drivers win; if winners disagree the bit is
`X` and the engine records a **conflict** (time, net, drivers). DBL picked OR
or AND at random; DRL reports instead, with a per-project option to mimic
DBL for imported circuits.

This gives, without special cases:

- **Tri-state buses**: several drivers, at most one not `Z`.
- **Open collector / wired-AND**: an OC output drives `Strong 0` or `Z`; a
  pull-up part drives `Weak 1`. S-100 lines such as `PRDY`, `XRDY` and the
  interrupt lines work this way.
- **Pull-ups** as explicit parts (`PULLUP(net)`, or `pull up` in `.drl`).
- **Bidirectional pins**: a pin is in, out or inout; an inout pin is a driver
  of the net and reads the resolved value (the 8080 data bus).
- **NMOS dynamic logic**: `Charge` with a decay time in the event engine; at
  switch level, node capacitance is handled by the switch solver (§4.4).

### Choice 1 — signal model

| Option | Cost | Covers |
| --- | --- | --- |
| **A. 4-state bit planes + per-driver strength (Strong/Weak/Charge/Z) (recommended)** | ~2–3× the work of 2-state per gate; the compiled engine keeps a 2-state fast path for nets that can never be X or Z | TTL and NMOS gate-level boards, OC/wired-OR, pull-ups, X propagation (uninitialised registers, reset checks), conflict detection |
| B. 2-state + floating, 64 bits (DBL widened) | Fastest, simplest | No OC/pull-up semantics, no X, conflicts still random; would not model an S-100 bus honestly |
| C. Full IEEE 1164 9-value (or Verilog's 8 strengths) per bit | Heaviest; per-bit enums, not planes | Exact, but the extra values are only needed at switch level, which has its own model anyway |

---

## 4. Levels of description

### 4.1 One interface, several views

A **part type** (e.g. `8080`, `74LS74`, `2102`) has one interface: named pins
with widths and directions, plus an optional *transaction interface* (§6.4).
It can have several **views**, any of which an instance may use:

| View | What it is | Engines |
| --- | --- | --- |
| `switch` | Transistor netlist (Visual 6502 style) solved by a switch-level solver | event |
| `gate` | A `.drl` circuit of gates and smaller parts (or a Yosys import) | event, compiled, bitpar |
| `pin` | Rust code that reads input pins and drives output pins, with declared delays | event, compiled |
| `txn` | Rust code at bus-transaction level (read/write cycles, no pins) | transaction tier only |

A design chooses views per instance, with a per-design default
(`view 8080 = pin`, `view U12 = gate`). The flattener expands `gate` views
into the netlist, and keeps `switch` and `pin` views as single macro
operations with their pins attached to nets. Changing a view only rebuilds
the netlist; nothing else in the design changes.

Behavioral (`pin`/`txn`) views are Rust code compiled into `drl-parts`
(Choice 5): no runtime code loading.

### 4.2 Mixing levels

Boundaries are always pins. A `switch` island converts at its edge: a node
driven by the island's strong pull-down/pull-up becomes `Strong 0/1`,
depletion loads `Weak 1`, isolated nodes `Charge`. Logic entering the
island becomes a forced node. So a transistor-level 6502 sits on a board of
gate-level and behavioral parts like any other chip.

### 4.3 Equivalence checking between levels

Three methods, cheapest first:

1. **Exhaustive bit-parallel** for combinational blocks up to ~24 inputs
   (64 vectors per pass, §6.3) — DBL's `verify_circuit`, 64× faster.
2. **Lockstep co-simulation** ("shadow mode") for sequential parts: two views
   of one instance run on the same input stream; outputs are compared at
   each settle point (each clock phase, or each bus cycle). The first
   divergence is reported with time, pins, both values and a waveform window.
   Inputs come from a real program (CPUDIAG, BASIC) or from random stimulus
   with constraints.
3. **Formal** (SAT-based combinational equivalence, or bounded model
   checking): later, only if 1–2 prove insufficient, with a pure-Rust SAT
   solver.

`X` is compared conservatively: a reference `0/1` against a `X` is a
divergence unless the test marks that output don't-care in that state.

### 4.4 Switch level

The Visual 6502 / perfect6502 algorithm: transistors are switches between
nodes, gated by a node; on each input change, the solver groups nodes
connected through on-transistors, decides each group's value (ground or
power present, else pulled-up, else keep the stored charge) and repeats until
stable. It runs far below real speed and is for verification and study.
Netlists are imported from the Visual 6502 data (segment/transistor lists)
under their own licences, stored outside the repo if not redistributable.

---

## 5. Timing

### 5.1 Time and delays

Time is a `u64` count of **picoseconds** (≈ 213 days of simulated time;
TTL delays of 10 ns are 10 000 ps). Each gate or `pin` view output has rise
and fall delays (`tPLH`, `tPHL`) from the datasheet, typical by default, with
min/max per project for corner runs. Delays are **inertial** by default
(pulses shorter than the delay are swallowed, as real gates do); `transport`
per part is available for delay lines.

### 5.2 Engines and time

The event engine (§6.1) is the timing reference: a time-ordered queue of
value changes, delta cycles for zero-delay parts, inertial cancellation.

The compiled engine (§6.2) has no delays but is **edge-ordered**: time
advances from clock edge to clock edge, and at each edge

1. every edge-triggered part samples its inputs from the *settled* values
   before the edge,
2. all of them update their state together,
3. combinational logic settles in dependency order (DBL's SCC ordering).

This two-phase update is what DBL lacked: registers and RAM clocked on the
same edge no longer race, so the `NOT(CLK)` workaround goes away.

### 5.3 Multi-phase clocks

A clock source is a part that produces a schedule of edges (period, duty,
phase). The 8224 makes φ1 and φ2 from an 18 MHz crystal (÷9): in the event
engine it is the real counter (gate view) or a `pin` view with datasheet
timing; in the compiled engine it is a schedule of four edges per cycle
(φ1↑, φ1↓, φ2↑, φ2↓), each processed as above. Non-overlap matters to the
8080, which latches on φ1 and φ2 separately; both engines respect it.

### 5.4 Checks

| Check | How | Engine |
| --- | --- | --- |
| Setup / hold | Each clocked part declares `(data pins, clock pin, edge, tSU, tH)`; the engine compares last-change times with the edge | event |
| Minimum pulse width | Declared per clock/strobe input | event |
| Bus conflict | Resolution reports equal-strength disagreement (§3.2), with its duration; glitches shorter than a threshold can be ignored | all (event: with timing) |
| Floating input | A gate reads `Z`: warning once per net | all |
| X at a sampled input | A register samples `X`: warning (often a missing reset) | all |

Violations go to a log (time, part, pins) and can be breakpoints (§7).

### Choice 2 — engines and timing

| Option | For | Against |
| --- | --- | --- |
| **A. Event-driven engine with delays as the reference, plus a compiled edge-ordered zero-delay engine and a bit-parallel engine, all from one netlist IR (recommended)** | Timing truth when debugging; DBL-class speed when running; fast exhaustive verification; one IR keeps them consistent and checkable against each other | Three engines to maintain (they share the IR, parts and tests) |
| B. Event-driven only (zero delay = delta cycles) | One engine | 5–20× slower than compiled for gate-level boards; real time harder |
| C. Compiled only, edge-ordered (DBL plus two-phase update) | Simplest and fast | No glitches, setup/hold or real delays: the timing goals are dropped |

---

## 6. Performance tiers

`#![forbid(unsafe_code)]` everywhere. Speed comes from data layout (flat
arrays, bit planes, indices instead of pointers), not from `unsafe`.

| Tier | Engine | Use | Expected speed (order of magnitude) |
| --- | --- | --- | --- |
| 1 | event (`drl-engine-event`) | Debugging timing, glitches, setup/hold | 1–10 M events/s |
| 2 | compiled zero-delay (`drl-engine-compiled`) | Running gate-level boards | DBL: ~500 M gate evals/s (2-state); somewhat less with 4-state |
| 3 | bit-parallel (`drl-engine-bitpar`) | Verification: 64 input vectors per pass | 64× tier 2 per vector, 2-state only |
| 4 | transaction (`drl-machines`) | Real-time and faster machines | 8080 + memory + serial: ≫ 2 MHz |

### 6.1 Event engine

A binary heap (or calendar queue later) of `(time, net, value, driver)`;
per-driver pending event for inertial cancellation; parts are re-evaluated
when an input changes. Deterministic order for equal times (by sequence
number), so runs repeat.

### 6.2 Compiled engine

DBL's flat op list, generalised: `Op::Gate { kind, inputs, out }` over
`Logic`, `Op::Resolve` for multi-driver nets, `Op::Part` for `pin` views.
Nets that can only be driven by one strong 2-state source are stored as
plain `u64` (the fast path). Feedback loops keep DBL's SCC ordering and
iterate to a fixed point with a cap (reported as oscillation).

### 6.3 Bit-parallel engine

Each 1-bit net holds a `u64`: bit *k* is the net's value in test vector *k*.
A gate is one bitwise operation for 64 vectors. Only 2-state, zero-delay,
combinational or clocked synchronous logic; used by `verify`, truth tables
and equivalence method 1. A 20-input rule (DBL's limit, 1 M combinations)
becomes 16 384 passes.

### 6.4 Transaction tier

For real time, a machine can run its parts through their `txn` views: the
CPU calls `bus.read(addr)`, `bus.write(addr, v)`, `bus.io_in(port)`,
`bus.io_out(port, v)` and counts T-states; cards answer directly. The 8080's
`txn` view is an instruction-set simulator that reports cycle counts, so
timing-sensitive software (serial bit-banging, delay loops) still sees the
right speed. A machine can also mix: transaction-level CPU and memory, but a
gate-level card on the bus, by putting a pin-level adapter between the bus
and that card (slower, but only that card's activity costs).

---

## 7. Parts library (`drl-parts`)

Each part: datasheet pins, timing table, at least one view, and a test file.
Priority is what the first machines need.

| Group | Parts | First view |
| --- | --- | --- |
| Primitives | `AND/OR/NAND/NOR/XOR/XNOR/NOT/BUF` (any input count, any width), `TRIBUF`, `OC` driver, `PULLUP`/`PULLDOWN`, `DFF`, `DLATCH`, `CLOCK`, `CRYSTAL` | `pin` |
| 74xx TTL | 7400/02/04/08/10/20/30/32/74/86, 74LS138/139/151/153/157/161/163/173/174/175/244/245/257/273/367/368/373/374 | `gate` (from datasheet logic diagram) and `pin` |
| Intel 8080 family | 8080A CPU, 8224 clock generator, 8228 system controller, 8212 I/O port, 8251 USART, 8255 PPI | `pin` + `txn` for the 8080; `pin` for the others |
| Motorola | 6850 ACIA (Altair 88-2SIO) | `pin` |
| Memory | 2102 (1K×1 SRAM), 2114, 1702 (256×8 EPROM), 2708, generic RAM/ROM of any size | `pin` (contents loadable) |
| Later | 6502 (switch view from Visual 6502), Z80, PDP-8 modules (Flip-Chip), 8080 gate view (Yosys import, §8) | — |

### 7.1 Buses and boards

- A **bus** is a named group of nets with declared terminations (pull-ups,
  active-low lines). `S100` declares the 100 lines with their Altair names
  (`A0..A15`, `DI0..7`, `DO0..7`, `PSYNC`, `PDBIN`, `PWR*`, `SMEMR`, `SM1`,
  `SINP`, `SOUT`, `PRDY`, `XRDY`, `PINT*`, `POC*`, `PRESET*`, `φ1`, `φ2`, …).
- A **board** (card) is a chip with an edge connector: its pins bind to the
  bus lines by name.
- A **backplane** is a bus with slots; a **machine** is a backplane with
  cards, a front panel, peripherals and media (`drl-machines`).

First cards, for the Altair 8800:

| Card | Real board | First view |
| --- | --- | --- |
| CPU | MITS 8800 CPU board (8080, 8224, 8212s, bus drivers) | `pin` parts on a `gate` board |
| Front panel | Altair front panel (switches, LEDs; EXAMINE jams a `JMP` onto the data bus, as the real one does) | `pin`, later `gate` from schematics |
| Memory | 88-MM / 88-4MCS (2102-based), and a generic 64 KiB card | `pin` |
| Serial | 88-2SIO (two 6850 ACIAs) | `pin` |
| Later | 88-ACR cassette, 88-DCDD floppy controller + drive | `pin` |

---

## 8. Peripherals and media

| Peripheral | Host side |
| --- | --- |
| Front panel | App widget: toggle switches, momentary switches, LEDs, drawn from the real layout; also scriptable (`DRL_PANEL`, as `DBL_PANEL`) |
| Serial terminal | In-app terminal (ADM-3A/VT52-like glass TTY; Teletype mode with upper case and 10 cps option). Optional host bridge: TCP on `127.0.0.1` only, off by default |
| Paper tape / cassette | Reader/punch from `.bin`/`.tap` files in the project's `media/` folder |
| Floppy | 88-DCDD 8" images (77 tracks × 32 sectors × 137 bytes, as SIMH's format) |
| Loaders | Intel HEX, raw binary at an address, both into a memory part or through the front panel's DEPOSIT (slow, faithful) |

Media files are opened only from the project folder; sizes are checked
against the medium's geometry before loading.

---

## 9. File formats and import

### 9.1 Native formats

- **Project**: a folder like DBL's (`ProjectDescription.json`, `Chips/`,
  `Circuits/`), plus `machines/`, `media/` (user-supplied images, gitignored
  by default) and a `media.lock` with SHA-256 hashes of known-good images.
- **`.drl` text** (Choice 4): `.dbl` extended:

```text
chip LS00                       # 74LS00, one gate shown
  in  A, B
  out Y
  delay rise 9ns fall 10ns      # typical tPLH/tPHL
  Y = NAND(A, B)
end

chip SYSBUS
  inout D:8
  in    OE_N, A:16
  pull  up D                    # weak pull-ups
  ...
end

machine ALTAIR
  bus S100
  slot 1 = CPU8800
  slot 2 = MM88_4K(base=0x0000)
  slot 3 = SIO88_2(port=0x10)
  view 8080 = pin
end
```

Widths are any `:n` from 1 to 64; `inout` pins, `pull up/down`, `delay`,
`oc` outputs, `bus`, `machine`, `slot` and `view` are new; the rest is
DBL's syntax, so `.dbl` files mostly read as `.drl`.

### 9.1b The editor's layouts

The editor keeps no logic of its own. A drawn chip is saved as `.drl` text
(every placed chip a named call, every wire an argument or a `wire ... ->`
line, splitters as slices and joins) where the chip already lives, or in
`Circuits/<CHIP>.drl`. Next to it, `Layout/<CHIP>.json` keeps the drawing
(positions, rotations, wire paths, colours) and a hash of the chip's text;
`Layout/editor.json` keeps the editor's settings and bottom bar. A layout
whose hash no longer matches is rebuilt from the text, keeping the
positions of the parts whose names are unchanged.

### 9.2 Import (`drl-import`)

| Source | How | Notes |
| --- | --- | --- |
| `.dbl` | Parse with the DBL grammar, map NAND and DBL built-ins to DRL parts | Optional "DBL mode": random conflict resolution, zero delay |
| `.dtl` | Only by encoding each trit in 2 bits | Low value; last |
| Yosys JSON | `yosys -p "synth -flatten; abc -g AND,NAND,OR,NOR,XOR,MUX; write_json x.json"` on an open Verilog core; cells `$_AND_`, `$_DFF_P_`, … map to primitives | The road to a gate-level 8080 (e.g. an open, die-derived 8080 core; licence checked per core) |
| Logisim-evolution `.circ` | XML (`roxmltree`); wires joined by coordinates; port positions as in Logisim-evolution's source; gates, buffers, controlled buffers, pins, splitters, tunnels, constants, D flip-flops, subcircuits | Subset; several drivers on one wire become a `JOIN__k` chip of `wire`s, so three-state buses keep `z` |

Every importer has size limits and returns line/element-located errors; none
executes anything from the file.

---

## 10. Debugging

- **Logic analyzer**: probes on nets or buses; a ring buffer of changes
  (time, net, value); triggers on value, edge, pattern over several nets,
  sequence (A then B within *t*), count; pre/post-trigger depth. Shown in the
  app as waveforms; exported as **VCD** (GTKWave, Surfer).
- **Breakpoints**: on a signal condition, a timing violation or conflict,
  a bus address with cycle type (memory read/write, I/O, M1 fetch — from the
  8080 status byte), or a PC value (transaction tier).
- **Memory viewer** (hex + ASCII, edit), register view of the CPU part,
  I/O port log.
- **Disassembler**: 8080 first (Intel mnemonics), later 6502 and PDP-8;
  instruction trace with cycle counts.
- **Determinism**: seeded generator, input record/replay (key presses and
  switch changes with timestamps), so any run can be replayed exactly —
  useful for bug reports and for the MCP server.

---

## 11. MCP server (`drl-mcp`), from day one

Built on FlyMCPRust 0.1.1 like `dbl-mcp`, stdio only, with the same safety
rules: project names only (no paths), bounded sources, cases and cycles,
errors without file paths, write tools marked destructive.

| Tool | Does |
| --- | --- |
| `list_chips`, `check_circuit`, `truth_table`, `verify_circuit`, `test_circuit`, `save_circuit`, `get_chip`, `delete_chip`, `list_projects`, `create_project` | As in `dbl-mcp`, for `.drl` (`verify_circuit` runs on the bit-parallel engine) |
| `list_machines` | Machines in the project, with their cards and media slots |
| `run_program` | Load an image (HEX or binary from `media/`, by name) into a machine, run until halt, breakpoint, output pattern or cycle limit; return terminal output, CPU state and why it stopped |
| `machine_start` / `machine_step` / `machine_stop` | A stateful machine session (id), for multi-step work |
| `terminal_send`, `terminal_read` | Type into and read the serial terminal of a session |
| `read_memory`, `write_memory` | Bytes of a session's memory (bounded length) |
| `disassemble` | 8080 code from memory or an image |
| `capture_waveform` | Run with probes and a trigger; return a compact change list (or save a VCD into the project) |
| `compare_reference` | Run a part or machine in lockstep against a reference (another view, or the 8080 instruction-set simulator) and report the first divergence |

Resources: the `.drl` reference, part datasheets summaries, machine guides
(Altair: toggling in the boot loader, loading BASIC).

---

## 12. Crate layout

```text
crates/
  drl-core            signal model (Logic, strengths), part interface, views,
                      design hierarchy, flattener → netlist IR, rules, rng
  drl-engine-event    event-driven engine with delays and timing checks
  drl-engine-compiled edge-ordered zero-delay engine (DBL's, generalised)
  drl-engine-bitpar   64-vector bit-parallel engine for verification
  drl-check           truth tables, rule verification, test cases (bitpar, else compiled)
  drl-parts           primitives, 74xx, 8080 family, memories, UARTs
  drl-machines        buses, backplanes, cards, Altair 8800, transaction tier
  drl-format          .drl parser/printer, project storage, HEX/binary/media loaders
  drl-import          .dbl, .dtl, Yosys JSON, Logisim importers
  drl-hw              hardware builder: IC catalog, packing into 74xx packages,
                      BOM, KiCad netlist, electrical rule checks
  drl-cli             `drl` command line (check, table, verify, run, trace)
  drl-mcp             MCP server
  drl-app             egui app: front panels, terminal, analyzer, editor
```

Dependencies point down only: `core` ← engines, `parts` ← `machines` ←
`cli`/`mcp`/`app`. Engines do not know parts; parts do not know engines
(they see the `Part` trait from `core`). External dependencies are kept to
`serde`/`serde_json` (formats), `flymcprust`/`tokio`/`schemars` (MCP only),
`eframe`/`egui` (app only), `quick-xml` (import only).

Workspace settings as DBL: edition 2024, `unsafe_code = "forbid"`, clippy
`unwrap_used`/`expect_used`/`panic` = warn (allowed in tests), CI with
`cargo fmt --check`, `cargo clippy -- -D warnings`, `cargo test`.

---

## 13. Roadmap

Every part and card is tested before the next uses it, as in B8.

| Phase | Content | Done when |
| --- | --- | --- |
| 0 ✓ | Workspace skeleton, this document, CI | `fmt`, `clippy -D warnings`, `test` pass |
| 1 ✓ | `drl-core` (Logic, strengths, IR, flattener), `drl-engine-compiled` (ported from DBL with edge ordering), `drl-engine-bitpar`, `drl-check`, `.drl` format, `drl-cli check/table/verify`, `drl-mcp` with the DBL tool set | Done: DBL's example circuits import and pass their DBL tests (the B8 ALU over all 2^20 inputs, bit-parallel); B8 runs its programs against the reference model with its RAM on `CLK` instead of `NOT(CLK)` |
| 2 ✓ | 8080: instruction-set simulator (`txn` view) | Done: CPUDIAG, 8080PRE, SuperSoft CPUTEST, 8080EXER and 8080EXM pass (all 25 CRC groups, about 15 s for 23.8 G T-states, 3.3 h of a real 2 MHz 8080) |
| 3 ✓ | 8080 `pin` view (T-states, SYNC/status, φ1/φ2, READY/WAIT, HOLD, INT), 8224, 8228; lockstep against the ISS | Done: CPUDIAG, 8080PRE and CPUTEST run on the pins (also with wait states) with every instruction's accesses, T-states and registers equal to the ISS's; CPUDIAG and 8080PRE also on an 8224 + 8080 + 8228 + RAM system written in `.drl`. The pin view executes through the ISS (bus cycles replayed from it), so it checks bus timing, not instruction semantics; `HOLD` acts between machine cycles |
| 4 ✓ | **Milestone 1 — Altair 8800**: S-100 bus, CPU card, memory, 88-2SIO, front panel; app window with panel and terminal; `run_program`, `read_memory`, `compare_reference` in MCP | Done: 8K BASIC 3.2 boots from the 2SIO loader keyed in on the front panel (sense switches A11/A10, RUN, tape through the console) and answers at the terminal, on the transaction-level Altair (in the app, `drl altair` and the MCP machine tools) and on the pin-level Altair in `.drl` (8224 + 8080 + 8212, RAM and 2SIO cards on an S-100 bus), whose boot matches the transaction level instruction by instruction. The pin-level panel gives only MWRITE and the sense switches; it runs about 30 times slower than the real machine |
| 5 ✓ | `drl-engine-event`: delays, inertial filtering, setup/hold, conflicts; logic analyzer, VCD; 74xx gate views; front panel as gate-level TTL from schematics | Done: the event engine (inertial delays, delta steps, pre-edge sampling, setup/hold, conflicts with durations) shares every part's behaviour with the compiled engine; the logic analyzer records around a trigger into VCD (`drl trace`, `capture_waveform`, the app's analyzer tab); `library/ttl74.drl` has 17 74LS parts with data sheet delays. The Altair's front panel is built from 74LS parts to the behaviour its manual describes (a design of ours, not the MITS schematic): programs keyed in with EXAMINE / DEPOSIT / DEPOSIT NEXT, SINGLE STEP and RUN match the transaction-level Altair lamp for lamp on both engines, with no setup/hold violation or bus conflict at data sheet delays; 8K BASIC boots through it (loader keyed in with DEPOSIT NEXT, sense switches, RUN, tape) on both engines, timing clean on the event engine |
| 6 ✓ | Imports: Yosys JSON (gate-level 8080 from an open core), `.dbl`, Logisim | Done: `drl yosys` imports Yosys JSON (single-bit gates, muxes, flip-flops with asynchronous set/reset, latches); vm80a (a die-derived 8080 in Verilog, CC-BY 3.0) synthesises to 1 522 gates and 253 flip-flops and runs CPUDIAG and 8080PRE with the same bus cycles and T-states as the `pin` view, instruction for instruction. `drl logisim` imports Logisim-evolution circuits (the essential subset: gates, buffers, controlled buffers, pins, wires by coordinates, splitters, tunnels, constants, D flip-flops, subcircuits with their default or custom appearance); every command reads `.circ` files |
| 6½ ✓ | The editor: DBL's canvas, bottom bar, wiring and menus on DRL's core | Done: chips drawn with boxes and wires simulate as they are drawn (compiled engine on its own thread, clocks in circuit time; widths 1–64, `x`/`z` shown, several drivers on a wire, SPLIT/JOIN/BITS, constants, terminals); saved as `.drl` text in `Circuits/` with the drawing in `Layout/<CHIP>.json` (with a hash of the chip's text); chips written as text open laid out in columns and follow changes to their text, keeping positions by part name; chips over 600 parts are used as boxes only |
| 7 ✓ | Switch level: solver, Visual 6502 netlist; Apple I (6502, 6820 PIA, terminal) | Done: `drl-parts::mos6502` simulates the NMOS 6502 bus cycle by bus cycle (dummy accesses, NMOS decimal flags) and passes Klaus Dormann's functional test; `drl-engine-switch` is the Visual 6502 / perfect6502 switch-level solver and loads the Visual 6502 netlist at run time from `media/` (it is CC BY-NC-SA 3.0, so it is not in the repository); the transistor-level 6502 makes the same accesses as the simulator over 100 000 instructions of the functional test. The Apple I (`drl-machines::apple1`: PIA decoded as on the board, keyboard strobe, display port) runs the Woz Monitor and Integer BASIC in the app and with `drl apple1`, and shows the same screen on the transistor-level 6502 |
| 8 ✓ | Floppy (88-DCDD) and CP/M; IMSAI 8080; PDP-8 | Done: the 88-DCDD (status, sector and data ports; 77 × 32 hard sectors of 137 bytes) boots CP/M 2.2B on the Altair through the 88-DBL PROM (DIR, STAT, SAVE/ERA, warm boot, MBASIC). The IMSAI 8080 (MPU-A ROM with jump-start, SIO-2 8251 console, programmed I/O, the FIF floppy interface working by DMA on 8" IBM 3740 disks) boots IMSAI CP/M 1.31 and CP/M 2.2, with its own front panel in the app. The PDP-8/E (KM8-E extension, interrupts, KL8-E) passes the MAINDEC-8E instruction diagnostics D0AB–D0GC as SIMH runs them and runs FOCAL,1969 from its BIN tape, with an 8/E panel and an ASR-33 in the app. Disk images, ROMs and tapes are user-supplied in `media/` |
| 9 (started) | Hardware builder: designs as boards of real 74LS/74HC/74HCT ICs | Started: `drl-hw` packs a design's gates, flip-flops, multiplexers, latches and buffers into the packages of `library/ic74.txt` (57 parts, from the 74LS00 to the 74LS181 ALU and 74LS670 register file, pinouts and delays from the TI data sheets) (and keeps the 74LS chips it places), adds decoupling, pull-ups, oscillators and a header, checks the board per family (floating inputs, fighting outputs, open collectors, fan-out, LS→HC levels), prices it from a user-kept CSV and writes a KiCad netlist (`drl hw`). Next: a KiCad schematic, recognising counters/adders/registers to use fewer ICs, and an 8-bit TTL CPU of under 40 ICs built and simulated in DRL |

### Software and licences

Altair BASIC, CP/M and most period ROMs are copyrighted. The repository
ships none of them: users put images in the project's `media/` folder; DRL
checks them against published SHA-256 hashes when known. Test programs are
included only when their licence allows it; otherwise the tests skip with a
message saying which file to supply.

---

## 14. Choices for the owner

| # | Choice | Recommended |
| --- | --- | --- |
| 1 | Signal model (§3) | 4-state bit planes + strengths |
| 2 | Engines and timing (§5) | Event + compiled + bit-parallel from one IR |
| 3 | First 8080 level (§13) | Instruction-set simulator, then pin-level, then gate-level |
| 4 | Native text format (§9) | `.drl` derived from `.dbl` |
| 5 | Behavioral parts (§4) | Rust code in `drl-parts`; no runtime plugins |
| 6 | DBL relationship (§2) | New repository, port DBL code |

### Choice 3 — first 8080 level

| Option | For | Against |
| --- | --- | --- |
| **A. Behavioral first (ISS → pin-level), gate level later (recommended)** | Altair BASIC soonest; the ISS becomes the reference every lower level is checked against | The first Altair is not "rebuilt from gates" yet |
| B. Gate level first (Yosys import of an open 8080 core) | Hardware-faithful from the start | Needs Yosys, the importer and the compiled engine before any software runs; no reference to check it against |
| C. Transistor level first | Most faithful | An 8080 transistor netlist is far less available than the 6502's; slowest path |

### Choice 4 — native text format

| Option | For | Against |
| --- | --- | --- |
| **A. `.drl`, extending `.dbl` (recommended)** | Familiar, short, proven with AI models; DBL files mostly readable as-is | Another format of our own |
| B. Structural Verilog subset as the native format | Standard; other tools read it | Larger parser; less readable for boards and machines; behavioral Verilog would be expected and not supported |
| C. JSON only | No parser | Not writable by hand; poor for AI models |

### Choice 5 — behavioral parts

| Option | For | Against |
| --- | --- | --- |
| **A. Rust code compiled into `drl-parts` (recommended)** | Fast, type-checked, tested, no code loaded at run time (secure) | A new behavioral part needs a rebuild |
| B. Embedded scripting (e.g. Rhai) for user parts | Users and AI models add parts without rebuilding | Slower; one more dependency and a sandbox to keep sound |
| C. WebAssembly plugins | Sandboxed, any language | Large runtime dependency; complexity |

## 15. Decisions

Answered by the owner on 2026-11-21; all recommended options were chosen.

| # | Choice | Decision |
| --- | --- | --- |
| 1 | Signal model | 4-state bit planes (1..64 bits) + per-driver strengths |
| 2 | Engines and timing | Event-driven (reference) + compiled edge-ordered + bit-parallel, from one netlist IR |
| 3 | First 8080 level | Instruction-set simulator, then pin-level, then gate-level |
| 4 | Native text format | `.drl`, extending `.dbl`; Verilog through Yosys import |
| 5 | Behavioral parts | Rust code in `drl-parts`; no runtime plugins |
| 6 | DBL relationship | New repository; DBL code ported module by module |

The repository is private.
