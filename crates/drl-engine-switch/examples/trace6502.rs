//! Prints the first cycles of the transistor-level 6502 after reset
//! (development aid): `cargo run -p drl-engine-switch --example trace6502`.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::path::PathBuf;

use drl_engine_switch::visual6502::{Cpu6502, Memory};

struct Ram(Vec<u8>);

impl Memory for Ram {
    fn read(&mut self, a: u16) -> u8 {
        self.0[usize::from(a)]
    }
    fn write(&mut self, a: u16, v: u8) {
        self.0[usize::from(a)] = v;
    }
}

fn main() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../media/visual6502");
    let mut t = Cpu6502::load(&dir).expect("netlist");
    println!("{} nodes, {} transistors", t.sim().nodes(), t.sim().transistors());
    let mut m = Ram(vec![0xEA; 0x10000]);
    m.0[0xFFFC] = 0x00;
    m.0[0xFFFD] = 0x02;
    t.reset(&mut m);
    for _ in 0..30 {
        let a = t.cycle(&mut m).unwrap();
        let (ra, x, y, s, p, pc) = t.registers();
        println!(
            "{:3} {:04X} {} {:02X} {} | A={ra:02X} X={x:02X} Y={y:02X} S={s:02X} P={p:02X} PC={pc:04X}",
            t.cycles,
            a.addr,
            if a.read { "r" } else { "W" },
            a.data,
            if a.sync { "SYNC" } else { "" }
        );
    }
}
