# vm80a: a gate-level replica of the Intel 8080

`vm80a.v` is the vm80a core by the 1801BM1 project
(<https://github.com/1801BM1/vm80a>, file `rtl/vm80a.v`, commit
`323535a13340c0211dae44a4b81debec8e61ad05`): a Verilog model of the
KR580VM80A, the Soviet clone of the Intel 8080, reconstructed from
photographs of its die. It is licensed under the Creative Commons
Attribution 3.0 license ([LICENSE.md](LICENSE.md)); it is used here
unchanged.

`vm80a_core.drl` is derived from it: the module `vm80a_core` synthesised
by Yosys to single-bit gates and flip-flops, then imported into `.drl`.
To make it again (Yosys from `pip install yowasp-yosys`):

```bash
cd third_party/vm80a
yowasp-yosys -s synth.ys                 # writes vm80a_core.json
drl yosys vm80a_core.json vm80a_core VM80A_CORE > vm80a_core.drl
```

The chip has the core's ports: `PIN_CLK` (the core works on its rising
edges), `PIN_F1` / `PIN_F2` (the two clock phases, one `PIN_CLK` period
each), `PIN_RESET`, `PIN_READY`, `PIN_HOLD`, `PIN_INT`, `PIN_DIN:8` in;
`PIN_A:16`, `PIN_DOUT:8`, `PIN_AENA`, `PIN_DENA`, `PIN_DBIN`, `PIN_WR_N`,
`PIN_SYNC`, `PIN_INTE`, `PIN_HLDA`, `PIN_WAIT` out.

`crates/drl-machines/tests/gate8080.rs` runs it against DigitalRetroLogic's
pin-level 8080 instruction by instruction.
