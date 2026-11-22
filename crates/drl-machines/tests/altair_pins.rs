//! The Altair 8800 at pin level (`examples/drl/altair.drl`: 8224 + 8080 +
//! 8212 on the CPU card, RAM card, 88-2SIO with two 6850s, S-100 bus) boots
//! 8K BASIC 3.2 from the same loader and tape, instruction by instruction
//! in step with the transaction-level Altair, then talks to BASIC.
//!
//! Needs the media of `altair_basic.rs` in `media/altair/`.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use std::path::PathBuf;
use std::time::Instant;

use drl_core::{Library, Logic, flatten};
use drl_engine_compiled::{Options, Sim};
use drl_format::{Dialect, compile};
use drl_machines::altair::{Altair, Switch, hex_image};
use drl_parts::i8080_pins::I8080;
use drl_parts::mc6850::Mc6850;

fn media(name: &str) -> Option<Vec<u8>> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../media/altair");
    std::fs::read(dir.join(name)).ok().or_else(|| {
        eprintln!("note: {name} not found; test skipped");
        None
    })
}

fn machine() -> Sim {
    let path = format!("{}/../../examples/drl/altair.drl", env!("CARGO_MANIFEST_DIR"));
    let src = std::fs::read_to_string(path).expect("example");
    let mut lib = Library::new();
    for c in compile(&src, &lib, Dialect::Drl).unwrap_or_else(|e| panic!("{e:?}")) {
        lib.insert(c);
    }
    let top = lib.get("ALTAIR_PINS").expect("ALTAIR_PINS").clone();
    let nl = flatten(&lib, &top).expect("flatten");
    let mut sim = Sim::new(nl, Options::default());
    let sense = sim.input_index("SENSE").expect("SENSE");
    sim.set_input(sense, Logic::known(0x0C, 8)); // A11, A10 up
    let resin = sim.input_index("RESIN_N").expect("RESIN_N");
    sim.set_input(resin, Logic::bit(true));
    sim
}

fn console(sim: &mut Sim) -> &mut Mc6850 {
    sim.model_mut::<Mc6850>("sio.a").expect("2SIO port A")
}

fn take_text(sim: &mut Sim) -> String {
    let bytes: Vec<u8> = console(sim).acia.take_output().into_iter().map(|b| b & 0x7F).collect();
    String::from_utf8_lossy(&bytes).into_owned()
}

#[test]
#[ignore = "long (about a minute in release): cargo test --release -p drl-machines --test altair_pins -- --include-ignored"]
fn basic_boots_on_the_pins_in_step_with_the_transaction_level_altair() {
    let (Some(tape), Some(hex)) = (media("8K BASIC Ver 3-2.tap"), media("LDR8K32.HEX")) else {
        return;
    };
    let (start, boot) = hex_image(std::str::from_utf8(&hex).expect("text")).expect("hex");

    // The pin-level machine: the loader in RAM (as DEPOSIT leaves it), the tape in the reader.
    let mut sim = machine();
    // RAM powers up unknown (x); clear it as the transaction-level machine's is.
    assert!(sim.load_memory("mem.m", 0, &vec![0; 65536]));
    let words: Vec<u64> = boot.iter().map(|&b| u64::from(b)).collect();
    assert!(sim.load_memory("mem.m", usize::from(start), &words));
    assert!(console(&mut sim).acia.receive(&tape));
    sim.model_mut::<I8080>("cpu.cpu").expect("cpu").record = true;

    // The transaction-level machine, keyed in from its panel.
    let mut txn = Altair::default();
    txn.key_in(start, &boot);
    txn.switches = 0x0C00;
    assert!(txn.type_bytes(&tape));

    let t0 = Instant::now();
    let mut screen = String::new();
    let mut txn_screen = String::new();
    let mut checked = 0u64;
    while !screen.contains("MEMORY SIZE?") {
        assert!(sim.run_for(1_000_000_000), "did not settle"); // 1 ms of 2 MHz time
        for e in sim.model_mut::<I8080>("cpu.cpu").expect("cpu").take_executed() {
            txn.press(Switch::SingleStep);
            let (p, t) = (&e.cpu, &txn.cpu);
            assert_eq!(
                (p.a, p.bc(), p.de(), p.hl(), p.sp, p.pc, p.f),
                (t.a, t.bc(), t.de(), t.hl(), t.sp, t.pc, t.f),
                "instruction {checked}"
            );
            checked += 1;
        }
        screen.push_str(&take_text(&mut sim));
        txn_screen.push_str(&String::from_utf8_lossy(&txn.take_output()));
        assert!(
            sim.time_ps() < 30_000_000_000_000,
            "no MEMORY SIZE? after 30 s:\n{screen}"
        );
    }
    let secs = sim.time_ps() as f64 / 1e12;
    println!(
        "pins: {checked} instructions in step, MEMORY SIZE? after {secs:.2} s of 2 MHz time, {:.1} s of wall time",
        t0.elapsed().as_secs_f64()
    );
    assert!(txn_screen.contains("MEMORY SIZE?"), "{txn_screen}");
    assert_eq!(sim.conflict_count(), 0, "bus conflicts");

    // Now talk to BASIC on the pins.
    for (input, want) in [("\r", "WIDTH?"), ("\r", "ATN?"), ("Y\r", "OK"), ("PRINT 12*12\r", "OK")] {
        screen.clear();
        console(&mut sim).acia.receive(input.as_bytes());
        let limit = sim.time_ps() + 20_000_000_000_000;
        while !screen.contains(want) {
            assert!(sim.run_for(1_000_000_000));
            sim.model_mut::<I8080>("cpu.cpu").expect("cpu").take_executed();
            screen.push_str(&take_text(&mut sim));
            assert!(sim.time_ps() < limit, "waited for {want:?}:\n{screen}");
        }
    }
    assert!(screen.contains(" 144 "), "{screen}");
}
