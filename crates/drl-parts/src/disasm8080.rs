//! 8080 disassembler (Intel mnemonics).

const REG: [&str; 8] = ["B", "C", "D", "E", "H", "L", "M", "A"];
const PAIR: [&str; 4] = ["B", "D", "H", "SP"];
const PAIR_PSW: [&str; 4] = ["B", "D", "H", "PSW"];
const ALU: [&str; 8] = ["ADD", "ADC", "SUB", "SBB", "ANA", "XRA", "ORA", "CMP"];
const ALU_IMM: [&str; 8] = ["ADI", "ACI", "SUI", "SBI", "ANI", "XRI", "ORI", "CPI"];
const COND: [&str; 8] = ["NZ", "Z", "NC", "C", "PO", "PE", "P", "M"];

fn at<T: Copy>(t: &[T], i: u8) -> T {
    t[usize::from(i) % t.len()]
}

/// The instruction at the start of `bytes`: its text and its length (1..3).
/// Bytes missing at the end read as 0.
pub fn disassemble(bytes: &[u8]) -> (String, u8) {
    let b = |i: usize| bytes.get(i).copied().unwrap_or(0);
    let op = b(0);
    let d8 = format!("{:02X}h", b(1));
    let d16 = format!("{:04X}h", u16::from_le_bytes([b(1), b(2)]));
    let (r, p, a, c) = ((op >> 3) & 7, (op >> 4) & 3, (op >> 3) & 7, (op >> 3) & 7);
    let s = |x: &str| (x.to_string(), 1u8);
    match op {
        0x00 | 0x08 | 0x10 | 0x18 | 0x20 | 0x28 | 0x30 | 0x38 => s("NOP"),
        0x01 | 0x11 | 0x21 | 0x31 => (format!("LXI {},{d16}", at(&PAIR, p)), 3),
        0x02 | 0x12 => (format!("STAX {}", at(&PAIR, p)), 1),
        0x0A | 0x1A => (format!("LDAX {}", at(&PAIR, p)), 1),
        0x22 => (format!("SHLD {d16}"), 3),
        0x2A => (format!("LHLD {d16}"), 3),
        0x32 => (format!("STA {d16}"), 3),
        0x3A => (format!("LDA {d16}"), 3),
        0x03 | 0x13 | 0x23 | 0x33 => (format!("INX {}", at(&PAIR, p)), 1),
        0x0B | 0x1B | 0x2B | 0x3B => (format!("DCX {}", at(&PAIR, p)), 1),
        0x09 | 0x19 | 0x29 | 0x39 => (format!("DAD {}", at(&PAIR, p)), 1),
        _ if op & 0xC7 == 0x04 && op < 0x40 => (format!("INR {}", at(&REG, r)), 1),
        _ if op & 0xC7 == 0x05 && op < 0x40 => (format!("DCR {}", at(&REG, r)), 1),
        _ if op & 0xC7 == 0x06 && op < 0x40 => (format!("MVI {},{d8}", at(&REG, r)), 2),
        0x07 => s("RLC"),
        0x0F => s("RRC"),
        0x17 => s("RAL"),
        0x1F => s("RAR"),
        0x27 => s("DAA"),
        0x2F => s("CMA"),
        0x37 => s("STC"),
        0x3F => s("CMC"),
        0x76 => s("HLT"),
        0x40..=0x7F => (format!("MOV {},{}", at(&REG, r), at(&REG, op & 7)), 1),
        0x80..=0xBF => (format!("{} {}", at(&ALU, a), at(&REG, op & 7)), 1),
        _ if op & 0xC7 == 0xC6 => (format!("{} {d8}", at(&ALU_IMM, a)), 2),
        _ if op & 0xC7 == 0xC0 => (format!("R{}", at(&COND, c)), 1),
        _ if op & 0xC7 == 0xC2 => (format!("J{} {d16}", at(&COND, c)), 3),
        _ if op & 0xC7 == 0xC4 => (format!("C{} {d16}", at(&COND, c)), 3),
        _ if op & 0xC7 == 0xC7 => (format!("RST {}", (op >> 3) & 7), 1),
        0xC1 | 0xD1 | 0xE1 | 0xF1 => (format!("POP {}", at(&PAIR_PSW, p)), 1),
        0xC5 | 0xD5 | 0xE5 | 0xF5 => (format!("PUSH {}", at(&PAIR_PSW, p)), 1),
        0xC3 | 0xCB => (format!("JMP {d16}"), 3),
        0xCD | 0xDD | 0xED | 0xFD => (format!("CALL {d16}"), 3),
        0xC9 | 0xD9 => s("RET"),
        0xD3 => (format!("OUT {d8}"), 2),
        0xDB => (format!("IN {d8}"), 2),
        0xE3 => s("XTHL"),
        0xE9 => s("PCHL"),
        0xEB => s("XCHG"),
        0xF3 => s("DI"),
        0xF9 => s("SPHL"),
        0xFB => s("EI"),
        _ => (format!("DB {:02X}h", op), 1),
    }
}

/// Disassembles `count` instructions from `addr` in `mem` (64 KiB, wrapping),
/// one line each: address, bytes, instruction.
pub fn listing(mem: &[u8], addr: u16, count: usize) -> String {
    let mut out = String::new();
    let mut a = addr;
    for _ in 0..count {
        let bytes: Vec<u8> = (0..3)
            .map(|k| mem.get(usize::from(a.wrapping_add(k))).copied().unwrap_or(0))
            .collect();
        let (text, len) = disassemble(&bytes);
        let hex: Vec<String> = bytes
            .iter()
            .take(usize::from(len))
            .map(|b| format!("{b:02X}"))
            .collect();
        out.push_str(&format!("{a:04X}  {:<9} {text}\n", hex.join(" ")));
        a = a.wrapping_add(u16::from(len));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mnemonics() {
        assert_eq!(disassemble(&[0x3E, 0x03]), ("MVI A,03h".into(), 2));
        assert_eq!(disassemble(&[0xD3, 0x10]), ("OUT 10h".into(), 2));
        assert_eq!(disassemble(&[0x21, 0xAE, 0x1F]), ("LXI H,1FAEh".into(), 3));
        assert_eq!(disassemble(&[0xBD]), ("CMP L".into(), 1));
        assert_eq!(disassemble(&[0xC8]), ("RZ".into(), 1));
        assert_eq!(disassemble(&[0x77]), ("MOV M,A".into(), 1));
        assert_eq!(disassemble(&[0xE9]), ("PCHL".into(), 1));
        assert_eq!(disassemble(&[0xF5]), ("PUSH PSW".into(), 1));
        assert_eq!(disassemble(&[0xFF]), ("RST 7".into(), 1));
        assert_eq!(disassemble(&[0xDA, 0x34, 0x12]), ("JC 1234h".into(), 3));
        // Every opcode has a length of 1 to 3.
        for op in 0..=255u8 {
            let (_, len) = disassemble(&[op, 0, 0]);
            assert!((1..=3).contains(&len));
        }
    }
}
