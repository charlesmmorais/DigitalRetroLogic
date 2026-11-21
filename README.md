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

**Status:** design and workspace skeleton. Read [docs/DESIGN.md](docs/DESIGN.md)
for the design, the decisions taken and the roadmap. The first milestone is
an Altair 8800 running Altair BASIC from its front panel and terminal.

## Crates

| Crate | Role |
| --- | --- |
| `drl-core` | Signal model, part interface and views, design hierarchy, netlist IR |
| `drl-engine-event` | Event-driven engine with delays and timing checks |
| `drl-engine-compiled` | Edge-ordered zero-delay compiled netlist (DBL's engine, generalised) |
| `drl-engine-bitpar` | 64-vector bit-parallel engine for verification |
| `drl-parts` | Primitives, 74xx TTL, 8080 family, memories, UARTs |
| `drl-machines` | S-100 bus, cards, Altair 8800, transaction tier |
| `drl-format` | `.drl` text format, projects, HEX/binary/media loaders |
| `drl-import` | `.dbl`, `.dtl`, Yosys JSON, Logisim importers |
| `drl-cli` | `drl` command line |
| `drl-mcp` | MCP server for AI models |
| `drl-app` | egui app: front panels, terminal, logic analyzer, editor |

## Build

```bash
cargo build --workspace
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

All crates are `#![forbid(unsafe_code)]`.

On Windows a running `.exe` cannot be overwritten: close it, or rename it
(for example to `drl-mcp.old-HHMMSS.exe`) before rebuilding.

## Software and ROMs

Altair BASIC, CP/M and most period ROMs are copyrighted and are not included.
Put your own images in a project's `media/` folder (ignored by git).

## License

MIT (see `LICENSE`). Code later ported from Digital Logic Sim-derived parts of
DBL/DTL (the editor) will carry Sebastian Lague's MIT notice in `LICENSE-DLS`.
