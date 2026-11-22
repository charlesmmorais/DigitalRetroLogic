//! The CP/M test runner at pin level: the pin-level 8080 driven by an ideal
//! two-phase clock, with memory answering its bus cycles, checked
//! instruction by instruction against the instruction-set simulator.
//!
//! Every instruction the pins execute must make the same accesses (kind,
//! address, data, in order), take the same T-states and leave the same
//! registers as the simulator running the same program on its own memory.

use drl_core::{Logic, Model};
use drl_parts::i8080::{Bus, Cpu};
use drl_parts::i8080_pins::{Access, Executed, I8080, Recorder};

use crate::cpm::{BDOS_TOP, Ram, Run, Stop, TPA, bdos, memory_image};

/// Status bits latched at `SYNC`.
const MEMR: u8 = 0x80;
const OUT: u8 = 0x10;
const INTA: u8 = 0x01;

/// Options of a pin-level run.
#[derive(Clone, Copy, Debug, Default)]
pub struct PinOptions {
    /// Wait states inserted in every memory read (`READY` held low).
    pub wait_states: u8,
    /// Compare every instruction with the simulator.
    pub lockstep: bool,
}

/// A difference between the pins and the simulator.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Divergence {
    /// Instructions that matched before it.
    pub instruction: u64,
    /// What differed.
    pub message: String,
}

fn same_registers(a: &Cpu, b: &Cpu) -> bool {
    (a.a, a.b, a.c, a.d, a.e, a.h, a.l, a.sp, a.pc, a.f, a.inte, a.halted)
        == (b.a, b.b, b.c, b.d, b.e, b.h, b.l, b.sp, b.pc, b.f, b.inte, b.halted)
}

/// Runs a `.COM` program on the pin-level 8080 for at most
/// `max_instructions`. With `lockstep`, stops at the first divergence.
///
/// # Errors
/// A program that does not fit, or the first divergence (as text).
pub fn run_com_pins(program: &[u8], max_instructions: u64, opts: PinOptions) -> Result<Run, Divergence> {
    let fail = |instruction: u64, message: String| Divergence { instruction, message };
    let mut ram = memory_image(program).map_err(|e| fail(0, e))?;
    let mut reference = Ram(ram.0.clone());
    let mut ref_cpu = Cpu::new();
    ref_cpu.pc = TPA;
    ref_cpu.sp = BDOS_TOP;

    let mut cpu = I8080::new();
    cpu.record = true;
    cpu.cpu_mut().pc = TPA;
    cpu.cpu_mut().sp = BDOS_TOP;

    let mut ins = vec![Logic::bit(false); 7];
    // READY high, no RESET, HOLD or INT.
    ins[3] = Logic::bit(true);
    let mut outs = vec![Logic::z(1); 8];
    let mut status = 0u8;
    let mut waits_left = 0u8;
    let mut out_text: Vec<u8> = Vec::new();
    let (mut instructions, mut states) = (0u64, 0u64);
    let mut last_wr = true;

    let stop = 'run: loop {
        // φ1 rises.
        ins[0] = Logic::bit(true);
        cpu.clock(0, true, &ins);
        cpu.eval(&ins, &mut outs);
        let wr_n = outs[5].is_high();
        if last_wr && !wr_n {
            let addr = outs[0].value(16).unwrap_or(0) as u16;
            let data = outs[1].value(8).unwrap_or(0) as u8;
            if status & OUT != 0 {
                ram.output(addr as u8, data);
            } else {
                ram.write(addr, data);
            }
        }
        last_wr = wr_n;
        ins[0] = Logic::bit(false);
        cpu.clock(0, false, &ins);
        // φ2 rises.
        ins[1] = Logic::bit(true);
        cpu.clock(1, true, &ins);
        cpu.eval(&ins, &mut outs);
        if outs[2].is_high() {
            status = outs[1].value(8).unwrap_or(0) as u8;
            waits_left = if status & MEMR != 0 { opts.wait_states } else { 0 };
        }
        if outs[3].is_high() {
            let addr = outs[0].value(16).unwrap_or(0) as u16;
            let v = if status & INTA != 0 {
                0xFF
            } else if status & MEMR != 0 {
                ram.read(addr)
            } else {
                ram.input(addr as u8)
            };
            ins[6] = Logic::known(u64::from(v), 8);
        }
        // READY low for the wait states asked for, during T2/TW.
        ins[3] = Logic::bit(!(outs[3].is_high() && waits_left > 0));
        if outs[3].is_high() && waits_left > 0 {
            waits_left -= 1;
        }
        // φ2 falls.
        ins[1] = Logic::bit(false);
        cpu.clock(1, false, &ins);

        for e in cpu.take_executed() {
            instructions += 1;
            states += u64::from(e.states + e.waits);
            if opts.lockstep {
                check(&e, &mut ref_cpu, &mut reference, instructions).map_err(|m| fail(instructions - 1, m))?;
            }
            match e.cpu.pc {
                0x0000 => break 'run Stop::WarmBoot,
                0x0005 => bdos(&e.cpu, &mut ram, &mut out_text),
                _ => {}
            }
            if e.cpu.halted && !e.cpu.inte {
                break 'run Stop::Halted;
            }
            if instructions >= max_instructions {
                break 'run Stop::Budget;
            }
        }
    };
    Ok(Run {
        output: String::from_utf8_lossy(&out_text).into_owned(),
        stop,
        instructions,
        cycles: states,
    })
}

fn check(e: &Executed, ref_cpu: &mut Cpu, mem: &mut Ram, n: u64) -> Result<(), String> {
    let pc = ref_cpu.pc;
    let mut rec = Recorder {
        bus: mem,
        log: Vec::new(),
    };
    let want_states = ref_cpu.step(&mut rec);
    let want: Vec<Access> = rec.log;
    if e.accesses != want {
        return Err(format!(
            "instruction {n} at {pc:04X}: pins made {:?}, the simulator {:?}",
            e.accesses, want
        ));
    }
    if e.states != want_states {
        return Err(format!(
            "instruction {n} at {pc:04X}: {} T-states on the pins, {want_states} in the simulator",
            e.states
        ));
    }
    if !same_registers(&e.cpu, ref_cpu) {
        return Err(format!(
            "instruction {n} at {pc:04X}: registers differ: pins {:?}, simulator {:?}",
            e.cpu, ref_cpu
        ));
    }
    Ok(())
}

#[cfg(test)]
#[allow(clippy::panic)]
mod tests {
    use super::*;

    /// A small program touching every kind of cycle: memory, stack, I/O, calls.
    fn sample() -> Vec<u8> {
        // LXI H,0200h; MVI M,41h; INR M; MOV A,M; PUSH PSW; POP B; OUT 10h; IN 10h;
        // CALL 0118h (prints B via BDOS 2 after MOV E,B); XTHL; DAD H; JMP 0000h
        let mut p = vec![
            0x21, 0x00, 0x02, 0x36, 0x41, 0x34, 0x7E, 0xF5, 0xC1, 0xD3, 0x10, 0xDB, 0x10, 0xCD, 0x18, 0x01, 0xE3, 0x29,
            0xC3, 0x00, 0x00,
        ];
        p.resize(0x18, 0);
        // 0118h: MOV E,B; MVI C,2; CALL 5; RET
        p.extend([0x58, 0x0E, 0x02, 0xCD, 0x05, 0x00, 0xC9]);
        p
    }

    #[test]
    fn pins_match_the_simulator() {
        let opts = PinOptions {
            wait_states: 0,
            lockstep: true,
        };
        let r = run_com_pins(&sample(), 1000, opts).unwrap_or_else(|d| panic!("{d:?}"));
        assert_eq!((r.output.as_str(), r.stop), ("B", Stop::WarmBoot));
        let iss = crate::cpm::run_com(&sample(), 1000).expect("run");
        assert_eq!(r.cycles, iss.cycles, "the same T-states in total");
    }

    #[test]
    fn wait_states_lengthen_reads_only() {
        let opts = PinOptions {
            wait_states: 2,
            lockstep: true,
        };
        let r = run_com_pins(&sample(), 1000, opts).unwrap_or_else(|d| panic!("{d:?}"));
        let iss = crate::cpm::run_com(&sample(), 1000).expect("run");
        assert_eq!(r.output, "B");
        assert!(
            r.cycles > iss.cycles,
            "waits add T-states: {} vs {}",
            r.cycles,
            iss.cycles
        );
    }
}
