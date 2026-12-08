# DigitalRetroLogic

A digital logic simulator in Rust for rebuilding real vintage processors and
computers — the Altair 8800 and other S-100 machines with an Intel 8080, the
IMSAI 8080, the PDP-8, the Apple I — and running their original software:
Altair BASIC, CP/M, the 8080 test programs CPUDIAG and 8080EXER.

It follows [Digital Ternary Logic](https://github.com/charlesmmorais/DigitalTernaryLogic)
and [Digital Binary Logic](https://github.com/charlesmmorais/DigitalBinaryLogic),
and lifts DBL's limits: any width from 1 to 64 bits, 4-state values with
driver strengths (tri-state, open collector, pull-ups), real gate delays and
multi-phase clocks, real chips (74xx, 8080 family), and several levels of
detail — transistor, gate, behavioral — interchangeable per chip and checked
against each other.

**Status:** phases 1–8 of the [roadmap](docs/DESIGN.md#13-roadmap) are
done. An Altair 8800 boots Altair 8K BASIC 3.2 from its front panel and
paper tape, at transaction level (real time and faster) and at pin level on
an S-100 bus, where its front panel is built from 74LS TTL parts. An
event-driven engine runs it with data sheet gate delays and checks setup
and hold times; a logic analyzer records waveforms into VCD. Verilog comes
in through Yosys and Logisim-evolution circuits import directly; a
gate-level 8080, synthesised from a die-derived Verilog core, runs the CPU
tests bus cycle for bus cycle like the pin-level one. The app has a circuit
editor in the manner of DigitalBinaryLogic, drawing chips that are saved as
`.drl` text. An Apple I runs the Woz Monitor and Integer BASIC, on a
simulated 6502 or on the 6502's 3 510 transistors, switch by switch. CP/M
boots from 8" floppies on the Altair (88-DCDD) and on an IMSAI 8080 (FIF),
and a PDP-8/E that passes DEC's instruction diagnostics runs FOCAL,1969.

## The editor

![The editor: a half adder, a clock divided by a flip-flop, a nibble taken apart](docs/editor.png)

`cargo run --release -p drl-app` opens on the main menu: create or open a
project, or start the Altair 8800. The editor is DigitalBinaryLogic's (after
Sebastian Lague's Digital Logic Sim) on DigitalRetroLogic's core: place
chips from the bottom bar or the search field, draw wires, click inputs, and
the circuit runs as you draw it, with its clocks ticking in circuit time.

- Any width from 1 to 64 bits: right-click a gate, pin or memory to change
  its width, a gate's number of inputs, a memory's address bits, or a
  built-in's options (`period=1us`, `delay=10ns`, `data=[...]`). Typing a
  key such as `AND:16x4` or `RAM:8@12` in the search places that box.
- Wires show 1, 0, `z` (black: nothing drives it) and `x` (magenta:
  unknown or a bus conflict); several outputs may drive one wire.
- SPLIT and JOIN boxes take buses apart and put them together; a TERMINAL
  shows what it prints, and takes keys after a click on its screen.
- Saving writes the chip as `.drl` text into the project's `Circuits/`
  folder, like every other circuit, and how it is drawn into `Layout/`.
  Chips written as text (by hand, by the command line or by an AI model
  through MCP) open drawn in columns from inputs to outputs; when their
  text changes, the open chip follows, keeping the positions of parts whose
  names did not change. **Show .drl Text** in the menu shows the text.
- The parts the editor powers up at 0, as DigitalBinaryLogic does;
  Preferences can make them start unknown (`x`), as real chips do.
- Chips of more than 600 parts (such as the gate-level 8080) are used as
  boxes; their insides are not drawn.

| Action | How |
| --- | --- |
| Place a chip | click it in the bottom bar (or search), then click the canvas (Shift keeps placing) |
| Wire | click a pin, click to add bends, click the target pin (Shift: straight) |
| Branch a wire | click an existing wire |
| Toggle an input | click it; on a bus, click the bit (most significant top left) |
| Select / move | click or drag a box; drag to move (Ctrl snaps to the grid) |
| Delete | Delete / Backspace, or right-click → Delete |
| Undo / redo, duplicate, rotate | Ctrl+Z / Ctrl+Y, Ctrl+D, R / Shift+R |
| Save chip | Ctrl+S |
| Pan / zoom | middle or right drag / mouse wheel |

## Altair 8800

![The Altair 8800 in DigitalRetroLogic running 8K BASIC 3.2](docs/altair.png)

In the app, **Altair 8800** on the main menu opens the machine
(`DRL_ALTAIR=1 cargo run --release -p drl-app` goes straight to it).

The window shows the front panel (status, address and data lamps; the 16
address/data switches, A15-A8 doubling as sense switches; STOP/RUN,
SINGLE STEP, EXAMINE, DEPOSIT, RESET) above the console terminal (click it
to type). **Boot 8K BASIC** does what an owner did in 1975: keys the
2SIO bootloader in at 0000h with EXAMINE and DEPOSIT NEXT, sets sense
switches A11 and A10, presses RUN and puts the BASIC tape in the reader.
Or do it by hand: **Key in loader (HEX)…**, set the switches, RUN,
**Load paper tape…**.

### CP/M from an 8" floppy

![CP/M 2.2 booted from an 8" disk on the Altair](docs/altair-cpm.png)

**Boot CP/M (8" disk)** fits the MITS disk boot loader PROM at FF00h and a
CP/M 2.2 disk in the 88-DCDD floppy controller, then does what an owner
did: EXAMINE FF00h, RUN. The controller is modelled on its three I/O ports
(status, sector position and head commands, data), with 77 tracks of 32
hard sectors of 137 bytes; the disk turns one sector each time the
software polls it. CP/M 2.2b boots, lists its disk, runs `STAT`, `PIP`,
`ED`, `MBASIC`, `SAVE`s and erases files and warm-boots from the disk.
From the command line (`write` saves the disks back on exit):

```bash
drl altair-disk media/altair/DBL.HEX media/altair/cpm22b-cpm22b23-56k.dsk
```

Altair BASIC is Microsoft's and is not included: put
`8K BASIC Ver 3-2.tap` and the loader `LDR8K32.HEX` (from Mike Douglas's
archive at [deramp.com](https://deramp.com/altair.html)) in
`media/altair/` (ignored by git), or point `DRL_MEDIA` at their folder.
Answer `MEMORY SIZE?` with RETURN: the machine has 56 KiB, because BASIC's
memory probe wraps around a full 64 KiB and overwrites itself, as it did
on real Altairs.

Without the window:

```bash
drl altair "media/altair/8K BASIC Ver 3-2.tap" media/altair/LDR8K32.HEX
```

The MCP server operates the same machine (see [docs/MCP.md](docs/MCP.md)).
At pin level, [examples/drl/altair.drl](examples/drl/altair.drl) builds the
Altair from its chips on an S-100 bus (8224, 8080, 8212 on the CPU card; a
RAM card; the 88-2SIO with two 6850s) and boots the same tape, in step with
the transaction-level machine.

## Circuits as text (`.drl`)

```text
chip ADD8
  in  X:8, Y:8, CIN
  out S:8, COUT
  a0 = FULL_ADD(X[0], Y[0], CIN)
  ...
  a7 = FULL_ADD(X[7], Y[7], a6.COUT)
  S = {a7.S, a6.S, a5.S, a4.S, a3.S, a2.S, a1.S, a0.S}
  COUT = a7.COUT
end
```

Wires are 1 to 64 bits; each bit is `0`, `1`, `x` (unknown) or `z` (not
driven). Several drivers on one wire are resolved by strength, so
three-state buses, open-collector wired-AND and pull-ups work, and
disagreeing drivers are reported as bus conflicts. At a clock edge every
register and memory takes its input at once, so a RAM on the registers'
clock needs no `NOT(CLK)`. Full reference, written to be handed to an AI:
[docs/DRL-FORMAT.md](docs/DRL-FORMAT.md); examples in
[examples/drl/basics.drl](examples/drl/basics.drl).

DigitalBinaryLogic `.dbl` files compile unchanged (`examples/dbl/`): DBL's
whole example library passes its checks, and its B8 computer runs its
programs against the reference model, also with its RAM clocked by `CLK`.

## Command line

| Command | Does |
| --- | --- |
| `drl check <file>...` | compile; print each chip's pins |
| `drl table <file> [CHIP]` | truth table |
| `drl verify <file> CHIP 'RULE'` | check a rule for every input combination |
| `drl stats <file> CHIP` | size of the flattened netlist |
| `drl chips`, `drl import <file>`, `drl export CHIP` | a project's chips (`-p PROJECT`) |
| `drl new NAME`, `drl projects` | create and list projects |
| `drl cpm <file.com>` | run a CP/M program on the 8080 simulator |
| `drl altair <tape> <loader.hex>` | boot an Altair 8800 and use its console |
| `drl altair-disk <DBL.HEX> <disk.dsk>...` | boot CP/M from 8" disks on the Altair |
| `drl imsai <mpu-a-rom.hex> <disk.dsk>...` | an IMSAI 8080 booting CP/M from its FIF |
| `drl apple1 <wozmon.bin> [basic.bin]` | an Apple I with the Woz Monitor (and Integer BASIC) |
| `drl pdp8 <tape.bin> [START] [K]` | a PDP-8/E running a BIN paper tape (FOCAL,1969) |
| `drl trace <file> CHIP probes=... time=...` | logic analyzer: record probes, write a VCD, report timing problems |
| `drl yosys <netlist.json> [MODULE] [CHIP]` | a Yosys JSON netlist as `.drl` |
| `drl logisim <file.circ> [CIRCUIT]` | a Logisim-evolution circuit as `.drl` |

```bash
cargo run -p drl-cli -- verify examples/drl/basics.drl ADD8 "S + 256*COUT == X + Y + CIN"
```

Projects live in `Documents/DigitalRetroLogic/Projects` (Windows) or
`~/.local/share/DigitalRetroLogic/Projects`; `DRL_PROJECTS_DIR` overrides it.

## MCP server

`drl-mcp` lets an AI model design, check, test and save circuits, with the
tools of DBL's `dbl-mcp`. Setup: [docs/MCP.md](docs/MCP.md).

## Timing and the logic analyzer

Parts can have delays (`delay rise 9ns fall 10ns`, `with delay=13ns,
setup=20ns, hold=5ns`); [`library/ttl74.drl`](library/ttl74.drl) has 74LS
parts with their data sheet values. Every project has them: a `.drl` source
can place `SN74LS161(...)` without defining it, and the editor lists them in
its 74LS group (they cannot be edited or deleted there). The event-driven engine runs them with
inertial delays, checks setup and hold times at every clock edge, and keeps
bus conflicts with their durations.

![EXAMINE 0100h on the Altair's TTL front panel, in the app's logic analyzer](docs/analyzer.png)

The logic analyzer records probes around a trigger and writes VCD files
(GTKWave, Surfer):

```bash
drl trace examples/drl/i8080_system.drl I8080_SYSTEM probes=clk.PHI1,clk.PHI2,SYNC,A set=RESIN_N:1 time=20us trigger=SYNC:rise
```

In the app, the **Logic analyzer** tab captures an EXAMINE on the Altair's
74LS front panel with every gate delay (above: the panel turns the memory
off and puts C3h, 00h, 01h on the data bus for the CPU's JMP 0100h). The
MCP tool `capture_waveform` does the same for any circuit.

## Intel 8080

`drl-parts::i8080` is an instruction-set simulator of the 8080 with the
real chip's flags and T-state counts. It passes Microcosm's CPUDIAG,
8080PRE, SuperSoft's CPUTEST and both instruction exercisers (8080EXER and
8080EXM: all 25 CRC groups), run under a minimal CP/M:

```bash
drl cpm media/cpu_tests/TST8080.COM
cargo test --release -p drl-machines --test cpu_tests -- --include-ignored
```

At pin level, `I8080`, `I8224` and `I8228` are parts that `.drl` files
place like any chip; [examples/drl/i8080_system.drl](examples/drl/i8080_system.drl)
is a complete 8080 system. The same test programs run on the pins, with
every instruction's bus cycles, T-states and registers compared with the
simulator, including with wait states.

A third view is the gate-level 8080: [third_party/vm80a](third_party/vm80a)
holds vm80a, a Verilog replica of the 8080 made from photographs of its
die (CC-BY 3.0), and its synthesis by Yosys into `.drl` (1 522 gates, 253
flip-flops). It runs CPUDIAG and 8080PRE with the same bus cycles, in the
same order, in the same T-states as the pin-level `I8080`, instruction for
instruction (`cargo test --release -p drl-machines --test gate8080`).

The test programs are not in the repository: put them in
`media/cpu_tests/` (ignored by git). The tests check each file's SHA-256
and skip files that are missing. They come from the `cpu_tests` folder of
[superzazu/8080](https://github.com/superzazu/8080).

## IMSAI 8080

![The IMSAI 8080 in DigitalRetroLogic, CP/M 2.2 booted from the FIF](docs/imsai.png)

**IMSAI 8080** on the main menu opens the Altair's rival: the same 8080
and S-100 bus, its own front panel (red and blue paddles in octal groups,
the programmed output lamps at `OUT 0FFh`, the high address paddles read
at `IN 0FFh`), a SIO-2 (8251) console at 02h/03h, the MPU-A's monitor and
boot ROM at D800h, and the FIF floppy interface: the program builds a disk
descriptor in memory and the FIF moves sectors by DMA (8" IBM 3740 disks,
77 × 26 × 128 bytes). The ROM boots IMSAI CP/M 1.31 and CP/M 2.2:

```bash
drl imsai media/imsai/mpu-a-rom.hex media/imsai/cpm22.dsk
```

## PDP-8/E and FOCAL

![The PDP-8/E in DigitalRetroLogic running FOCAL,1969](docs/pdp8.png)

**PDP-8/E** on the main menu opens DEC's twelve-bit minicomputer: its
front panel (address and data lamps with the register selector, the
switch register keys, ADDR LOAD, EXTD ADDR, CLEAR, CONT, EXAM, HALT, SING
STEP, DEP) and an ASR-33 teletype printing on paper. `drl-parts::pdp8`
simulates the CPU with the KM8-E memory extension (up to 32K), the
interrupt system and the KL8-E console; it passes DEC's MAINDEC-8E
instruction diagnostics (instructions 1 and 2, the adder, random AND,
TAD, ISZ and DCA), run as SIMH's validation script runs them. **Load
FOCAL,1969** reads DEC's BIN tape and starts it:

```bash
drl pdp8 media/pdp8/dec-08-ajae-pb
cargo test --release -p drl-machines --test pdp8_diags
```

## Apple I and the 6502 in transistors

![The Apple I in DigitalRetroLogic running Integer BASIC](docs/apple1.png)

**Apple I** on the main menu opens the 1976 machine: a 6502, the 6820 PIA
for keyboard and display, RAM, and the Woz Monitor. Type at its screen;
**Load Integer BASIC** puts BASIC at E000 and starts it. From the command
line:

```bash
drl apple1 media/apple1/wozmon.bin media/apple1/apple1basic.bin
```

The 6502 has two views. `drl-parts::mos6502` simulates its instructions
cycle by cycle, with every bus access the chip makes (its dummy reads
included); it passes Klaus Dormann's functional test (30.6 million
instructions, 96.2 million cycles, in a fifth of a second).
`drl-engine-switch` simulates transistors as switches, as the Visual 6502
project and perfect6502 do, and runs the 6502's netlist from Visual 6502
(3 510 transistors, 1 725 nodes) at about 5 000 cycles a second. The two
make the same reads and writes, at the same addresses and in the same
cycles, over the first 100 000 instructions of the functional test; the
Apple I shows the same screen with either (tick **6502 at transistor
level**, or `transistors=media/visual6502` on the command line).

```bash
cargo test --release -p drl-machines --test cpu6502
DRL_LOCKSTEP=100000 cargo test --release -p drl-engine-switch --test lockstep6502
```

## Importing Verilog and Logisim

Verilog comes in through [Yosys](https://yosyshq.net/yosys/) (`pip install
yowasp-yosys`): synthesise to simple cells, write JSON, import:

```bash
yowasp-yosys -s third_party/vm80a/synth.ys     # read_verilog, synth, abc, write_json
drl yosys vm80a_core.json vm80a_core VM80A_CORE > vm80a_core.drl
```

Logisim-evolution circuits (`.circ`) import with their subcircuits: gates
(any width, inputs, size, facing, negated inputs), buffers, controlled
buffers, pins, wires, splitters, tunnels, constants, power, ground, D
flip-flops. Every command also reads `.circ` files directly:

```bash
drl logisim examples/logisim/half_adder.circ          # the .drl text
drl table examples/logisim/half_adder.circ MAIN
```

## Building with real chips

`drl hw` turns a design into a board of real 74-series ICs. The 74LS chips
of `library/ttl74.drl` that a design places (`SN74LS161`, `SN74LS245`...)
stay whole; loose gates, flip-flops, multiplexers, latches and buffers are
packed into the packages of `library/ic74.txt` (57 parts: DIP pinouts
read from the TI data sheets, linked there; which gates share a clock or
select pin, which pins are tied; the families each is made in; the output
currents of bus drivers). Flip-flops on one
clock fill 74x273s, a remainder of one or two goes into 74x74s; unused
gate inputs are grounded. The board gets a 100 nF capacitor per IC, a
resistor per pull-up, an oscillator per clock and a header (J1) with the
design's pins, supply and ground.

```bash
drl hw examples/drl/basics.drl COUNTER8 family=HCT kicad=counter.net bom=counter.csv
drl hw my.drl CPU family=LS as=74xx245:HCT prices=library/prices.example.csv
```

It prints the bill of materials (priced from a CSV table you keep:
`part,supplier,unit_price_usd,url`; `library/prices.example.csv` lists
the catalog's parts with empty prices) and electrical checks per family
(74LS, 74HC, 74HCT at 5 V): undriven wires (a TTL input floats high, a
CMOS input must not float), totem-pole outputs on one wire, open
collectors without a pull-up, fan-out against output current, and levels
that do not meet (an LS output's 2.7 V high is not a 74HC input's
3.15 V). `kicad=` writes a KiCad netlist (File > Import > Netlist in the
PCB editor) with DIP footprints. RAMs and ROMs have no 74-series part and
are listed as not built.

## Speed

| Measure | Result |
| --- | --- |
| B8 ALU (`ALU8`), all 1 048 576 inputs against its rule | about 3 s (release), bit-parallel |
| 8080 simulator, 8080EXER (2.9 G instructions, 23.8 G T-states) | about 15 s: about 800 times a 2 MHz 8080 |
| B8 computer, all NAND gates (1 888 gates, 2 463 nets) | about 11 000 clock cycles/s (`cargo run --release -p drl-import --example b8_speed`) |
| Gate-level 8080 (vm80a), compiled engine | about 400 instructions/s |
| 6502 simulator, Dormann's functional test (96 M cycles) | about 0.2 s: about 400 times a 1 MHz 6502 |
| 6502 at transistor level (Visual 6502 netlist) | about 4 000–5 500 cycles/s |

(Development machine; numbers vary.)

## Crates

| Crate | Role |
| --- | --- |
| `drl-core` | Signal model, part interface and views, design hierarchy, netlist IR |
| `drl-engine-event` | Event-driven engine with inertial delays, setup/hold checks, conflicts |
| `drl-engine-compiled` | Edge-ordered zero-delay compiled netlist (DBL's engine, generalised) |
| `drl-engine-bitpar` | 64-vector bit-parallel engine for verification |
| `drl-engine-switch` | Switch-level (transistor) engine; the Visual 6502 netlist as a CPU |
| `drl-check` | Truth tables, rule verification, test cases |
| `drl-parts` | Primitives, 74xx TTL, 8080 family, 6502, PDP-8/E, memories, UARTs |
| `drl-machines` | S-100 bus, cards, Altair 8800 (88-DCDD floppy), IMSAI 8080 (FIF floppy), Apple I, PDP-8/E, transaction tier |
| `drl-format` | `.drl` text format, projects, HEX/binary/media loaders |
| `drl-import` | `.dbl`, Yosys JSON netlists, Logisim-evolution circuits |
| `drl-hw` | Hardware builder: 74LS/HC/HCT ICs, packing, BOM, KiCad netlist, electrical checks |
| `drl-cli` | `drl` command line |
| `drl-mcp` | MCP server for AI models |
| `drl-app` | egui app: the circuit editor; the Altair, IMSAI 8080, PDP-8/E and Apple I with their panels and terminals; the logic analyzer |

## Download

Ready-made builds of the app, `drl` and `drl-mcp` for Windows, Linux and
macOS are on the [releases page](https://github.com/charlesmmorais/DigitalRetroLogic/releases).
Each archive also has `library/` and `examples/`. The binaries are not
signed; the release notes say how to start them the first time.

## Build

```bash
cargo build --workspace
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

All crates are `#![forbid(unsafe_code)]`.

A release is made by pushing a tag with the workspace version
(`git tag v0.1.0 && git push origin v0.1.0`): the Release workflow tests
the workspace, builds the archives on each system and publishes them with
the notes of `docs/releases/<tag>.md`. Run it by hand from the Actions tab
to build the archives without publishing.

On Windows a running `.exe` cannot be overwritten: close it, or rename it
(for example to `drl-mcp.old-HHMMSS.exe`) before rebuilding.

## Software and ROMs

Altair BASIC, CP/M and most period ROMs are copyrighted and are not included.
Put your own images in a project's `media/` folder (ignored by git):

| Folder | Files | From |
| --- | --- | --- |
| `media/altair/` | `8K BASIC Ver 3-2.tap`, `LDR8K32.HEX`; `DBL.HEX` (the disk boot PROM), `cpm22b-cpm22b23-56k.dsk` (CP/M 2.2B, from `8_inch_floppy/CPM/CPM 2.2/CPM 2.2B`) | Mike Douglas's archive, [deramp.com](https://deramp.com/altair.html) |
| `media/cpu_tests/` | the 8080 test programs; `6502_functional_test.bin` | [superzazu/8080](https://github.com/superzazu/8080); [Klaus2m5/6502_65C02_functional_tests](https://github.com/Klaus2m5/6502_65C02_functional_tests) (GPL-3) |
| `media/imsai/` | `mpu-a-rom.hex`, `cpm22.dsk`, `imsai-cpm13.dsk` | [udo-munk/z80pack](https://github.com/udo-munk/z80pack) `imsaisim` (ROMs and disk library); CP/M © Digital Research, IMSAI CP/M © IMSAI |
| `media/pdp8/` | `dec-08-ajae-pb` (FOCAL,1969); `maindec-8e-d0ab-pb.bin` ... `d0gc` | [bitsavers.org](http://www.bitsavers.org/bits/DEC/pdp8/) (`From_Vince_Slyngstad/dec`); SIMH's `PDP8/tests/diags`; © DEC |
| `media/apple1/` | `wozmon.bin` (256 bytes, FF00), `apple1basic.bin` (4 KiB, E000) | the Woz Monitor (from `wozmon.mon` in [jefftranter/6502](https://github.com/jefftranter/6502)), Integer BASIC (from [mist64/perfect6502](https://github.com/mist64/perfect6502)); © Apple |
| `media/visual6502/` | `segdefs.js`, `transdefs.js`, `nodenames.js` | [trebonian/visual6502](https://github.com/trebonian/visual6502); © Greg James, Brian Silverman, Barry Silverman, CC BY-NC-SA 3.0 |

The tests check each file's SHA-256 and skip the files that are missing.
`third_party/vm80a` is the 1801BM1 project's vm80a core, under the Creative
Commons Attribution 3.0 license (see its README).

## License

MIT (see `LICENSE`). The editor (`crates/drl-app/src/edit`) is ported from
DigitalBinaryLogic, itself derived from Sebastian Lague's Digital Logic Sim;
that code also carries Sebastian Lague's MIT notice in `LICENSE-DLS`.
