# MCP server

`drl-mcp` lets an AI model design circuits in the `.drl` format (or DBL's
`.dbl`), check them, simulate them and save them into a DigitalRetroLogic
project. It speaks MCP over stdio and is built with
[FlyMCPRust](https://crates.io/crates/flymcprust), like DBL's `dbl-mcp`.

## Build

```bash
cargo build --release -p drl-mcp
```

The binary is `target/release/drl-mcp` (`drl-mcp.exe` on Windows).

## Connect a client

Create a project first (or let the model call `create_project`):

```bash
cargo run --release -p drl-cli -- new "Retro Lab"
```

**Claude Code** (user scope):

```bash
claude mcp add -s user digital-retro-logic -- <repo>\target\release\drl-mcp.exe --project "Retro Lab"
```

**Claude Desktop** (`claude_desktop_config.json`):

```json
{
  "mcpServers": {
    "digital-retro-logic": {
      "command": "C:\path\to\DigitalRetroLogic\target\release\drl-mcp.exe",
      "args": ["--project", "Retro Lab"]
    }
  }
}
```

`--project` (or `DRL_PROJECT`) sets the project used when a call names
none. `--projects-dir` changes where projects are looked up (default:
`DRL_PROJECTS_DIR`, else `Documents\DigitalRetroLogic\Projects`).

## What the model gets

| Tool | Does |
| --- | --- |
| `list_chips` | Built-ins (with `:W`/`:A` widths that follow the arguments) and project chips, pins in argument order |
| `check_circuit` | Compiles a source without saving; every error with its line, or the pins of each chip |
| `truth_table` | Every input combination and the outputs (up to 9 input bits) |
| `verify_circuit` | A rule such as `S + 256*COUT == X + Y + CIN` for every input combination (up to 22 input bits; gate-only chips run 64 combinations per pass) |
| `test_circuit` | Input/expected-output cases in order on one simulation; with `clock`, each case is whole clock cycles (`repeat` for many). Reports bus conflicts |
| `capture_waveform` | Logic analyzer: runs a chip with its clocks for a while (event engine with delays, or compiled), records probes around a trigger, returns the changes, setup/hold violations and bus conflicts; can save a VCD into the project's `traces/` |
| `save_circuit` | Writes the source to `Circuits/<file>.drl` (or `.dbl`); its chips join the project |
| `get_chip` | A project chip's source, or a built-in's signature |
| `delete_chip` | Removes a chip from its file (refused while other chips use it) |
| `list_projects`, `create_project` | Projects |

Every circuit tool takes `dialect`: `drl` (default) or `dbl`.

| Resource | Content |
| --- | --- |
| `drl://docs/format` | The [format reference](DRL-FORMAT.md) |
| `drl://docs/design` | The [design document](DESIGN.md) |
| `drl://library/ttl74` | 74LS parts with data sheet delays |
| `drl://examples/basics` | `.drl` examples: adders, wired-AND, three-state bus, counter, RAM next to a register |
| `drl://examples/dbl/gates`, `drl://examples/dbl/b8` | DBL examples (`dialect: dbl`) |

The prompt `design_chip(goal)` walks the model through the workflow.

### Machines

An Altair 8800 session is operated as a person would: through its front
panel and its console. Tapes, loaders and programs come from the
project's `media/` folder, by file name (never a path).

| Tool | Does |
| --- | --- |
| `altair_start` | A new Altair (8080 at 2 MHz, 56 KiB RAM by default, 88-2SIO console at 10h/11h), stopped; returns its session id |
| `altair_key_in` | Keys bytes (or an Intel HEX loader from `media/`) in with EXAMINE / DEPOSIT / DEPOSIT NEXT |
| `altair_panel` | Sets the 16 address/data switches (A15-A8 are the sense switches) and operates STOP, RUN, SINGLE STEP, EXAMINE, EXAMINE NEXT, DEPOSIT, DEPOSIT NEXT, RESET |
| `altair_load_tape` | Puts a paper tape from `media/` in the console's reader |
| `altair_run` | Types at the console and runs (up to 120 s of 2 MHz time) until a text appears; returns what was printed |
| `machine_state` | Lamps, switches, registers, counters |
| `read_memory` | Hex dump (up to 4 KiB) |
| `disassemble` | 8080 code, Intel mnemonics |
| `machine_stop` | Closes a session (at most 4 open) |
| `compare_reference` | A CP/M `.COM` program from `media/` on the pin-level 8080 and the instruction-set simulator side by side; reports the first difference |

Booting 8K BASIC 3.2: `altair_start`, `altair_key_in` with `LDR8K32.HEX`,
`altair_panel` with switches `0C00` and RUN, `altair_load_tape` with
`8K BASIC Ver 3-2.tap`, then `altair_run` until `MEMORY SIZE?` and answer
its questions.

## Updating the server

A client keeps the server running. After rebuilding, restart the client.
On Windows a running `drl-mcp.exe` cannot be overwritten: rename it first
(for example to `drl-mcp.old-HHMMSS.exe`) or stop the client.

## Safety

- Projects are named, never given as paths; names with slashes, `..` or
  drive letters are refused.
- Sources are limited to 4 MiB, truth tables to 512 rows, rules to 22 input
  bits, tests to 2000 cases and 1 000 000 clock cycles.
- Errors returned to the model carry no file paths or system messages;
  details go to the server's log (stderr).
- Only `save_circuit`, `delete_chip` and `create_project` write files.
