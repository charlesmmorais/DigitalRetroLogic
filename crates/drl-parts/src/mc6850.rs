//! Motorola 6850 ACIA (asynchronous serial interface), as on the MITS
//! 88-2SIO board.
//!
//! [`Acia6850`] is the chip's register behaviour, shared by the
//! transaction-level board (register reads and writes) and the pin-level
//! part (`MC6850` in `.drl`). The serial side is a queue of received bytes
//! (a keyboard or a paper-tape reader) and a buffer of transmitted ones (a
//! terminal or a punch).
//!
//! | RS | Read | Write |
//! | --- | --- | --- |
//! | 0 | status: bit 0 RDRF, 1 TDRE, 2 DCD, 3 CTS, 4 FE, 5 OVRN, 6 PE, 7 IRQ | control: bits 1-0 = 11 master reset; bit 7 receive interrupt enable |
//! | 1 | received data (clears RDRF) | data to transmit |
//!
//! Bytes are received and sent at once (no baud-rate timing yet): RDRF is
//! set while a byte is waiting, TDRE is always set.

use std::any::Any;
use std::collections::VecDeque;

use drl_core::builtins::Width;
use drl_core::{Logic, Model, ModelSpec};

/// Most received bytes queued (a whole paper tape fits).
pub const MAX_RX: usize = 1 << 20;
/// Most transmitted bytes kept until taken.
pub const MAX_TX: usize = 1 << 20;

/// The 6850's registers and serial queues.
#[derive(Clone, Debug, Default)]
pub struct Acia6850 {
    control: u8,
    rdr: u8,
    rdrf: bool,
    rx: VecDeque<u8>,
    tx: Vec<u8>,
}

impl Acia6850 {
    /// A 6850 after power-up.
    pub fn new() -> Acia6850 {
        Acia6850::default()
    }

    /// Queues bytes arriving on the serial input (false if the queue is full).
    pub fn receive(&mut self, bytes: &[u8]) -> bool {
        if self.rx.len() + bytes.len() > MAX_RX {
            return false;
        }
        self.rx.extend(bytes);
        true
    }

    /// Bytes waiting to be read by the CPU (including one in the data register).
    pub fn rx_pending(&self) -> usize {
        self.rx.len() + usize::from(self.rdrf)
    }

    /// Takes what the CPU transmitted since the last call.
    pub fn take_output(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.tx)
    }

    /// The control register written last.
    pub fn control(&self) -> u8 {
        self.control
    }

    /// The interrupt request line (receive interrupt enabled and a byte waiting).
    pub fn irq(&mut self) -> bool {
        self.fill();
        self.control & 0x80 != 0 && self.rdrf
    }

    fn fill(&mut self) {
        if !self.rdrf
            && let Some(b) = self.rx.pop_front()
        {
            self.rdr = b;
            self.rdrf = true;
        }
    }

    /// The status register.
    pub fn status(&mut self) -> u8 {
        self.fill();
        let irq = self.control & 0x80 != 0 && self.rdrf;
        u8::from(self.rdrf) | 0x02 | (u8::from(irq) << 7)
    }

    /// A CPU read: `rs` false reads status, true reads data.
    pub fn read(&mut self, rs: bool) -> u8 {
        if rs {
            self.fill();
            self.rdrf = false;
            self.rdr
        } else {
            self.status()
        }
    }

    /// What a read would return, without its side effect (for front-panel lamps).
    pub fn peek(&self, rs: bool) -> u8 {
        if rs {
            self.rdr
        } else {
            let rdrf = self.rdrf || !self.rx.is_empty();
            u8::from(rdrf) | 0x02
        }
    }

    /// A CPU write: `rs` false writes control, true writes data.
    pub fn write(&mut self, rs: bool, v: u8) {
        if rs {
            if self.tx.len() < MAX_TX {
                self.tx.push(v);
            }
        } else {
            self.control = v;
            if v & 0x03 == 0x03 {
                // Master reset: the receiver empties its data register.
                self.rdrf = false;
            }
        }
    }
}

/// The 6850 at pin level: registers selected by `CS` and `RS`, read while
/// `READ` is high (data on `DOUT`, taken from the register when `READ`
/// falls), written when `WRITE` falls (data taken from `DIN` just before).
#[derive(Clone, Debug, Default)]
pub struct Mc6850 {
    /// The registers and serial queues (load and read them through the engine).
    pub acia: Acia6850,
}

impl Model for Mc6850 {
    fn eval(&mut self, inputs: &[Logic], outputs: &mut [Logic]) {
        // Inputs: DIN, CS, RS, READ, WRITE.
        let high = |k: usize| inputs.get(k).is_some_and(|v| v.is_high());
        let (cs, rs, read) = (high(1), high(2), high(3));
        let dout = if cs && read {
            Logic::known(u64::from(self.acia.peek(rs)), 8)
        } else {
            Logic::z(8)
        };
        let irq_n = !(self.acia.control & 0x80 != 0 && (self.acia.rdrf || !self.acia.rx.is_empty()));
        if let Some(o) = outputs.first_mut() {
            *o = dout;
        }
        if let Some(o) = outputs.get_mut(1) {
            *o = Logic::bit(irq_n);
        }
    }

    fn clock(&mut self, clock: usize, rising: bool, inputs: &[Logic]) {
        let high = |k: usize| inputs.get(k).is_some_and(|v| v.is_high());
        if !high(1) || rising {
            return;
        }
        let rs = high(2);
        match clock {
            // READ fell: the read is over; a data read empties the register.
            0 => {
                let _ = self.acia.read(rs);
            }
            // WRITE fell: take the byte.
            _ => {
                let v = inputs.first().and_then(|d| d.value(8)).unwrap_or(0xFF) as u8;
                self.acia.write(rs, v);
            }
        }
    }

    fn clone_box(&self) -> Box<dyn Model> {
        Box::new(self.clone())
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

fn make() -> Box<dyn Model> {
    Box::new(Mc6850::default())
}

const ONE: Width = Width::One;

/// The part.
pub static SPEC: ModelSpec = ModelSpec {
    name: "MC6850",
    aliases: &["6850", "ACIA"],
    doc: "Motorola 6850 ACIA: status/control at RS=0, data at RS=1; reads while READ is high, writes when WRITE falls; serial queues reached through the engine",
    inputs: &[
        ("DIN", Width::Fixed(8)),
        ("CS", ONE),
        ("RS", ONE),
        ("READ", ONE),
        ("WRITE", ONE),
    ],
    outputs: &[("DOUT", Width::Fixed(8)), ("IRQ_N", ONE)],
    clocks: &[3, 4],
    combinational: true,
    make,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registers() {
        let mut a = Acia6850::new();
        a.write(false, 0x03);
        a.write(false, 0x15);
        assert_eq!(a.read(false) & 0x03, 0x02, "nothing received, ready to send");
        a.receive(b"AB");
        assert_eq!(a.read(false) & 0x01, 1);
        assert_eq!(a.read(true), b'A');
        assert_eq!(a.read(true), b'B');
        assert_eq!(a.read(false) & 0x01, 0);
        a.write(true, b'x');
        assert_eq!(a.take_output(), b"x");
        a.write(false, 0x95);
        a.receive(b"C");
        assert!(a.irq());
    }
}
