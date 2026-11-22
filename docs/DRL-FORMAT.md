# The `.drl` circuit format

`.drl` is a plain-text way to describe chips for **DigitalRetroLogic**,
written by people and by AI models. It extends DigitalBinaryLogic's `.dbl`:
a `.dbl` file is (almost) a valid `.drl` file, and `.dbl` files are still
read as such (see [DBL files](#10-dbl-files)).

If you are an AI model asked to build a circuit: read this page, write a
`.drl` source, then check and test it with the MCP tools `check_circuit`,
`truth_table` / `verify_circuit` / `test_circuit` (or the `drl` command
line), fix what they report, and save it with `save_circuit`.

## 1. Values

A wire carries **1 to 64 bits**, any number. Each bit is one of:

| Value | Meaning |
| --- | --- |
| `0`, `1` | low, high |
| `x` | unknown: never set, or two drivers disagree |
| `z` | not driven: a three-state output that is off, an unconnected input |

A gate that reads `z` sees `x`. `x` spreads only where it matters: `0` AND
`x` is `0`, `1` OR `x` is `1`.

**Power-up.** Wires, registers and memories start as `x` until something
sets them. A register that is never reset stays `x`: that is a bug the
simulator shows you. Give registers a reset, or load them before use.

In a multi-bit value bit 0 is the least significant. Values are unsigned;
two's complement is up to the logic (and `signed()` in rules).

Enable, write, reset, load and clock inputs act on `1`.

## 2. File structure

A file holds one or more chips. Chips may use each other in any order, and
any chip of the project.

```text
# comment (also: // comment)
chip NAME
  in  A, B, DATA:8      # inputs; ":n" sets the width (1..64, default 1)
  out SUM:8, CARRY      # outputs
  ...statements...
end
```

- Signal names are case-sensitive; chip names are not. Chip and pin names
  are stored in upper case.
- A name that is not a plain identifier must be quoted: `"OUT 2"`.
- Statements end at the end of a line. Inside `( )`, `[ ]` and `{ }` you may
  break lines freely.

## 3. Statements

| Statement | Meaning |
| --- | --- |
| `name = CHIP(args)` | place a chip and call it `name` |
| `name = signal` | another name for a signal (an alias) |
| `name = 0x3F` | a named constant (its width comes from each use) |
| `OUT = expr` | drive output `OUT` |
| `CHIP(args)` | place a chip whose outputs you do not need |
| `wire expr -> target` | one more driver of an output, or of `chip.INPUT` |

Options go after a call: `r = ROM(A) with width=16, data=[1, 2, 3]`.

**Order does not matter**: a name may be used before the line that defines
it. That is how feedback is written:

```text
q  = NAND(S_N, nq)     # q and nq feed each other: an SR latch
nq = NAND(R_N, q)
Q  = q
```

Outputs may be read inside the chip.

### Signals

| Form | Meaning |
| --- | --- |
| `A` | input or output `A`, an alias, or the only output of chip `A` |
| `h.S`, `h."OUT 2"`, `h.0` | output `S` of chip `h` (by name or position) |
| `A[7:4]` | bits 7 down to 4 of `A` (4 bits) |
| `A[0]` | bit 0 of `A` |
| `{HI, LO}` | a join: `HI` in the high bits, `LO` in the low bits |

A nested call (`AND(NOT(A), B)`) must have exactly one output. For chips
with several outputs, name the chip and pick the pin.

### Arguments

Positional, in the order of the chip's inputs (see `list_chips`), or named
with `PIN=signal`. `_` leaves an input unconnected (it floats: `z`); inputs
left out at the end are unconnected too.

### Constants

Numbers are decimal, hex (`0x3F`) or binary (`0b1010`); `_` may separate
digits. A constant takes its width from where it goes (an input, an
output, a `wire` target); elsewhere, such as inside `{...}`, write it:
`0x3F:8`, `5:4`.

### Widths

Widths must match exactly. Use slices and joins to change them:
`{0:8, A}` widens `A:8` to 16 bits; `A[7:0]` narrows.

Built-in gates, multiplexers, buffers, registers and memories take their
width from their arguments: `AND(A, B)` on 8-bit signals is an 8-bit AND.
When no argument gives a width (all constants, or a loop of gates), write
`with width=n`.

## 4. Built-in chips

`W` is the data width and `A` the address width, both taken from the
arguments. Other pins are 1 bit.

| Chip | Inputs | Outputs | Notes |
| --- | --- | --- | --- |
| `NOT`, `BUF` | `A:W` | `OUT:W` | inverter, buffer |
| `AND`, `OR`, `NAND`, `NOR`, `XOR`, `XNOR` | `A:W`, `B:W`, ... | `OUT:W` | 2 to 26 inputs, bit by bit |
| `MUX` | `SEL`, `A:W`, `B:W` | `OUT:W` | `B` when `SEL` is 1, else `A` |
| `TRISTATE` (`TRI`) | `IN:W`, `ENABLE` | `OUT:W` | `IN` when `ENABLE` is 1, else `z` |
| `OC` | `IN:W` | `OUT:W` | open collector: drives 0 where `IN` is 0, `z` where it is 1 |
| `PULLUP`, `PULLDOWN` | — | `OUT:W` | a weak 1 / 0 (`with width=n`) |
| `DFF` | `D:W`, `CLK` | `Q:W` | `Q` takes `D` when `CLK` rises |
| `DFFSR` | `D:W`, `CLK`, `PRE_N`, `CLR_N` | `Q:W`, `QN:W` | as `DFF`, with asynchronous preset and clear (active low; both low: `Q` and `QN` high) |
| `REG` | `D:W`, `LOAD`, `RESET`, `CLK` | `Q:W` | when `CLK` rises: 0 if `RESET`, else `D` if `LOAD` |
| `LATCH` | `D:W`, `EN` | `Q:W` | follows `D` while `EN` is 1 |
| `RAM` | `ADDRESS:A`, `DATA:W`, `WRITE`, `RESET`, `CLOCK` | `OUT:W` | `2^A` words (A up to 20); `OUT` shows the addressed word; when `CLOCK` rises: clears on `RESET`, else writes `DATA` on `WRITE` |
| `ROM` | `ADDRESS:A` | `OUT:W` | `with width=W, data=[...]` (W defaults to 8) |
| `CLOCK` | — | `CLK` | square wave, low then high: `with period=500ns` (or `2MHz`; default 1 µs) |
| `TERMINAL` (`TTY`) | `DATA:8`, `WRITE`, `READ`, `RESET`, `CLOCK` | `KEY:8`, `READY` | when `CLOCK` rises: prints `DATA` on `WRITE`, drops the oldest key on `READ`; `KEY`/`READY` show typed keys |

### Parts

Real chips, written in Rust (their pins are fixed):

| Part | Inputs | Outputs | What it is |
| --- | --- | --- | --- |
| `I8080` | `PHI1`, `PHI2`, `RESET`, `READY`, `HOLD`, `INT`, `DIN:8` | `A:16`, `DOUT:8`, `SYNC`, `DBIN`, `WAIT`, `WR_N`, `HLDA`, `INTE` | Intel 8080A CPU at pin level: T-states on φ1/φ2, status byte at `SYNC`, wait states while `READY` is low. The data bus is split: `DIN` in, `DOUT` out (`z` when not driving) |
| `I8224` | `SYNC`, `RESIN_N`, `RDYIN` | `PHI1`, `PHI2`, `STSTB_N`, `RESET`, `READY` | clock generator: 18 MHz crystal / 9, non-overlapping φ1/φ2 at 2 MHz; status strobe; `RESET` and `READY` synchronised to φ2 |
| `I8228` | `D:8`, `STSTB_N`, `DBIN`, `WR_N`, `HLDA`, `BUSEN_N`, `SYS_DIN:8` | `CPU_DIN:8`, `SYS_DOUT:8`, `MEMR_N`, `MEMW_N`, `IOR_N`, `IOW_N`, `INTA_N` | system controller: latches the status byte, decodes the control lines, buffers the data bus |

A complete system: [`examples/drl/i8080_system.drl`](../examples/drl/i8080_system.drl).
Run a `CLOCK` or an `I8224` with simulated time (the engines' `run_for`);
`test_circuit` does not advance time.

### Delays and timing

Parts can have propagation delays, used by the event-driven engine (the
compiled engine and the bit-parallel one ignore them):

```text
chip SN74LS00
  in  A1, B1
  out Y1
  delay rise 9ns fall 10ns        # every built-in placed here: tPLH, tPHL
  Y1 = NAND(A1, B1)
end

n = NOT(A) with delay=10ns        # one instance (also rise=, fall=)
q = DFF(D, CLK) with delay=13ns, setup=20ns, hold=5ns
```

Delays are *inertial*, as in real gates: a pulse shorter than the delay
does not get through. On a clocked part (`DFF`, `DFFSR`, `REG`, `RAM`,
`TERMINAL`) `delay` is clock-to-output, and `setup` / `hold` are checked:
the event engine reports every data input that changed less than `setup`
before a clock edge, or less than `hold` after it. A RAM's or ROM's
`delay` is its access time. Times are `ps`, `ns`, `us` or `ms` (a plain
number is nanoseconds). `with` options go at the end of a statement, not
inside an argument: name the part first (`n = NOT(A) with delay=10ns`).

[`library/ttl74.drl`](../library/ttl74.drl) has 74LS parts (gates, the
74, 175, 373, 374, 138, 157, 244, 367) with their data sheet delays.

### Several drivers on one wire

A wire may have several drivers (`wire` statements). They are combined bit
by bit: strong drivers (gates, `TRISTATE` when on, `OC` pulling low) beat
weak ones (`PULLUP`, `PULLDOWN`); drivers that are off (`z`) do not count.
If strong drivers disagree, the bit is `x` and the simulator reports a
**bus conflict**. This gives three-state buses, open-collector wired-AND
and pull-ups:

```text
chip WIRED_AND
  in  A:4, B:4
  out Y:4
  up = PULLUP() with width=4
  wire OC(A) -> Y
  wire OC(B) -> Y
  wire up -> Y
end
```

### Clocks and memories

Time moves from clock edge to clock edge. At an edge, **every** clocked
part (`DFF`, `REG`, `RAM`, `TERMINAL`) takes its inputs as they were just
before the edge, and they all change together. So registers and memories
on the same clock never race: a RAM written on the edge that also loads a
register needs no `NOT(CLK)` (which DBL needed).

To test a clocked chip, call `test_circuit` with `clock` set to its clock
input: each case is one full cycle (0, then 1, then 0), with the inputs
applied while the clock is 0.

## 5. Example

```text
chip FULL_ADD
  in  A, B, CIN
  out S, COUT
  x = XOR(A, B)
  S = XOR(x, CIN)
  COUT = OR(AND(A, B), AND(x, CIN))
end

chip ADD8
  in  X:8, Y:8, CIN
  out S:8, COUT
  a0 = FULL_ADD(X[0], Y[0], CIN)
  a1 = FULL_ADD(X[1], Y[1], a0.COUT)
  ...
  a7 = FULL_ADD(X[7], Y[7], a6.COUT)
  S = {a7.S, a6.S, a5.S, a4.S, a3.S, a2.S, a1.S, a0.S}
  COUT = a7.COUT
end
```

More in [`examples/drl/basics.drl`](../examples/drl/basics.drl).

## 6. Workflow

| Step | MCP tool | Command line |
| --- | --- | --- |
| What can I use? | `list_chips` | `drl chips -p MyProject` |
| Validate | `check_circuit` | `drl check adder.drl -p MyProject` |
| All input combinations | `truth_table` | `drl table adder.drl FULL_ADD` |
| A rule for every combination | `verify_circuit` | `drl verify adder.drl ADD8 "S + 256*COUT == X + Y + CIN"` |
| Chosen cases, sequential chips | `test_circuit` | — |
| Waveforms, timing checks | `capture_waveform` | `drl trace adder.drl CHIP probes=A,B time=10us` |
| Save into the project | `save_circuit` | `drl import adder.drl -p MyProject` |
| A project chip as text | `get_chip` | `drl export FULL_ADD -p MyProject` |
| Projects | `list_projects`, `create_project` | `drl projects`, `drl new MyProject` |

Errors look like `adder.drl:12: error: width mismatch: ...` and say how to
fix the problem.

## 7. Rules for `verify_circuit`

`verify_circuit` checks a combinational chip against a rule for **every**
input combination, up to 22 input bits (4 194 304 combinations), and
reports how many fail plus up to 20 examples spread over them. Gate-only
chips run 64 combinations at a time.

A rule compares two integer expressions over pin names with `==`, `!=`,
`<`, `<=`, `>` or `>=`. Separate several rules with `;`: all must hold.
Pin values are unsigned; an output with `x` or `z` bits fails the rule.

Operators, loosest first: `|`, `^`, `&`, `<<` `>>`, `+` `-`, `*` `/` `%`,
then unary `-`, `~` (bitwise not) and `!` (1 if zero, else 0). Inside
parentheses a comparison is a value, 1 or 0: `BORROW == (X < Y)`.

| Function | Value |
| --- | --- |
| `wrap(x, n)` | `x` modulo 2^n |
| `bit(x, i)` | bit `i` of `x` |
| `bits(x, lo, n)` | `n` bits of `x` from bit `lo` |
| `signed(x, n)` | `x` read as an `n`-bit two's-complement number |
| `ones(x)` | number of 1 bits |
| `select(c, a, b)` | `a` if `c` is not 0, else `b` |
| `min(...)`, `max(...)`, `abs(x)` | as usual |

| Chip | Rule |
| --- | --- |
| adder | `S + 256*COUT == X + Y + CIN` |
| incrementer | `Y == wrap(X + 1, 8)` |
| 2-way mux | `OUT == select(SEL, B, A)` |
| subtractor | `D == wrap(X - Y, 8); BORROW == (X < Y)` |
| zero and parity flags | `Z == (R == 0); P == 1 - ones(R) % 2` |

## 8. Grammar

```text
file      = { chip } ;
chip      = "chip" NAME NL { stmt NL } "end" NL ;
stmt      = ("in" | "out") port { "," port }
          | "colour" HEX6
          | "wire" expr "->" signal
          | NAME "=" expr [ options ]
          | call [ options ] ;
port      = NAME [ ":" INTEGER ] ;                    (* 1..64 *)
expr      = call | signal | constant | "{" expr { "," expr } "}" ;
call      = CHIPNAME "(" [ arg { "," arg } ] ")" ;
arg       = [ NAME "=" ] ( expr | "_" ) ;
signal    = NAME [ "." ( NAME | INDEX ) ] [ "[" INTEGER [ ":" INTEGER ] "]" ] ;
constant  = NUMBER [ ":" INTEGER ] ;
options   = "with" option { "," option } ;
option    = NAME "=" ( WORD | ["-"] INTEGER | "[" [ ["-"] INTEGER { "," ["-"] INTEGER } ] "]" ) ;
NAME      = identifier | '"' text '"' ;
CHIPNAME  = NAME | word with '-' such as RAM-64K, 8-16BIT ;
```

## 9. Imported circuits

`drl yosys` turns a Yosys JSON netlist into a chip: synthesise to simple
cells first (`synth -flatten`, `dfflegalize`, `abc -g
AND,NAND,OR,NOR,XOR,XNOR,MUX`; see
[third_party/vm80a/synth.ys](../third_party/vm80a/synth.ys)). Every Yosys
bit becomes a net `n<bit>`, every flip-flop with a reset a `DFFSR`.

`drl logisim` turns a Logisim-evolution circuit and its subcircuits into
chips, one per circuit; every command reads `.circ` files directly (their
main circuit). Pins become pins (by label; unlabelled ones are named after
their location), wires join where an end touches another wire's end or
side, a gate input with nothing connected is left out as Logisim does, and
other unconnected inputs read `0`. Supported: AND, OR, NAND, NOR, XOR,
XNOR (width, inputs, size, facing, negated inputs, `0Z` output), NOT,
Buffer, Controlled Buffer and Inverter, Pin, Splitter, Tunnel, Constant,
Power, Ground, D Flip-Flop, subcircuits (`logisim_evolution`, `classic` or
custom appearance, facing as drawn); probes and text are ignored.

## 10. DBL files

Files ending in `.dbl` are DigitalBinaryLogic circuits. They compile with
DBL's built-ins (`NAND`, `3-STATE-8`, splits and merges such as `8-4BIT`,
`RAM-64K`, `ROM-64K`, `TERMINAL`, `LED`, `7-SEGMENT`; `KEY` and `BUTTON`
give 0), and two DBL rules: an unconnected input reads `0`, and circuits
start at `0` instead of `x`. `PULSE` and the RGB display are not supported.
DBL's whole example library and its B8 computer run unchanged.
