//! Yosys JSON netlists into `.drl`.
//!
//! Synthesise a Verilog design to simple cells, then import the JSON:
//!
//! ```text
//! read_verilog design.v
//! synth -flatten -top TOP
//! dfflegalize -cell $_DFF_P_ 01 -cell $_DFF_PP0_ 01 -cell $_DFF_PP1_ 01
//! abc -g AND,NAND,OR,NOR,XOR,XNOR,MUX
//! opt_clean
//! write_json design.json
//! ```
//!
//! Every Yosys bit becomes a 1-bit net named `n<bit>`; multi-bit ports are
//! pins of their width. Supported cells: `$_BUF_`, `$_NOT_`, `$_AND_`,
//! `$_OR_`, `$_XOR_`, `$_NAND_`, `$_NOR_`, `$_XNOR_`, `$_ANDNOT_`,
//! `$_ORNOT_`, `$_MUX_`, `$_DFF_P_`, `$_DFF_N_`, `$_DFF_PP0_`, `$_DFF_PP1_`,
//! `$_DFF_PN0_`, `$_DFF_PN1_`, `$_DLATCH_P_`, `$_DLATCH_N_`. Constant `x`
//! bits become 0.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use serde_json::Value;

/// Largest JSON accepted, in bytes.
pub const MAX_JSON_BYTES: usize = 64 * 1024 * 1024;
/// Most cells imported.
pub const MAX_CELLS: usize = 1_000_000;

/// What an import gave.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Imported {
    /// The `.drl` text: one chip.
    pub drl: String,
    /// The chip's name.
    pub chip: String,
    /// Cells by Yosys type.
    pub cells: BTreeMap<String, usize>,
}

fn bit(v: &Value) -> Result<String, String> {
    match v {
        Value::Number(n) => n
            .as_u64()
            .map(|n| format!("n{n}"))
            .ok_or_else(|| format!("bad bit {n}")),
        Value::String(s) => Ok(match s.as_str() {
            "1" => "1:1".to_string(),
            // "0", "x" (don't care) and "z" (undriven) read as 0.
            _ => "0:1".to_string(),
        }),
        other => Err(format!("bad bit {other}")),
    }
}

fn name_ok(s: &str) -> bool {
    !s.is_empty()
        && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        && !s.starts_with(|c: char| c.is_ascii_digit())
}

/// Converts module `top` (or the only/first top module) of a Yosys JSON
/// netlist into a `.drl` chip named `chip` (default: the module name in
/// upper case).
///
/// # Errors
/// Malformed JSON, an unknown module or cell type, or limits exceeded.
pub fn to_drl(json: &str, top: Option<&str>, chip: Option<&str>) -> Result<Imported, String> {
    if json.len() > MAX_JSON_BYTES {
        return Err(format!("the netlist is larger than {MAX_JSON_BYTES} bytes"));
    }
    let doc: Value = serde_json::from_str(json).map_err(|e| format!("not a Yosys JSON netlist: {e}"))?;
    let modules = doc
        .get("modules")
        .and_then(Value::as_object)
        .ok_or("no \"modules\" in the netlist")?;
    let (mname, m) = match top {
        Some(t) => modules.iter().find(|(k, _)| k.as_str() == t).ok_or_else(|| {
            format!(
                "no module named {t}; the netlist has {}",
                modules.keys().cloned().collect::<Vec<_>>().join(", ")
            )
        })?,
        None => modules
            .iter()
            .find(|(_, v)| v.pointer("/attributes/top").is_some())
            .or_else(|| modules.iter().next())
            .ok_or("the netlist has no modules")?,
    };
    let chip_name = chip.map_or_else(|| mname.to_ascii_uppercase(), str::to_string);
    if !name_ok(&chip_name) {
        return Err(format!("{chip_name} is not a usable chip name"));
    }
    let ports = m
        .get("ports")
        .and_then(Value::as_object)
        .ok_or("module without ports")?;
    let mut ins = Vec::new();
    let mut outs = Vec::new();
    // Input bits are read from the pins: bit id -> expression.
    let mut input_bit: BTreeMap<u64, String> = BTreeMap::new();
    let mut out_ports: Vec<(String, Vec<Value>)> = Vec::new();
    for (pname, p) in ports {
        if !name_ok(pname) {
            return Err(format!("port {pname} is not a plain name"));
        }
        let dir = p.get("direction").and_then(Value::as_str).unwrap_or("");
        let bits = p.get("bits").and_then(Value::as_array).ok_or("port without bits")?;
        let w = bits.len();
        let decl = if w == 1 { pname.clone() } else { format!("{pname}:{w}") };
        match dir {
            "input" => {
                ins.push(decl);
                for (i, b) in bits.iter().enumerate() {
                    if let Some(id) = b.as_u64() {
                        input_bit.insert(id, if w == 1 { pname.clone() } else { format!("{pname}[{i}]") });
                    }
                }
            }
            "output" => {
                outs.push(decl);
                out_ports.push((pname.clone(), bits.clone()));
            }
            other => {
                return Err(format!(
                    "port {pname}: direction {other} is not supported (split inouts into in and out)"
                ));
            }
        }
    }
    let read = |v: &Value| -> Result<String, String> {
        let s = bit(v)?;
        // An input port bit is read from the pin.
        Ok(match v.as_u64().and_then(|id| input_bit.get(&id)) {
            Some(e) => e.clone(),
            None => s,
        })
    };
    let mut out_assign = Vec::new();
    for (pname, bits) in &out_ports {
        // Most significant bit first.
        let parts: Vec<String> = bits.iter().rev().map(&read).collect::<Result<_, _>>()?;
        out_assign.push(if bits.len() == 1 {
            format!("  {pname} = {}", parts.join(""))
        } else {
            format!("  {pname} = {{{}}}", parts.join(", "))
        });
    }
    let cells = m
        .get("cells")
        .and_then(Value::as_object)
        .ok_or("module without cells")?;
    if cells.len() > MAX_CELLS {
        return Err(format!("more than {MAX_CELLS} cells"));
    }
    let mut body = String::new();
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    let get = |c: &Value, pin: &str| -> Result<String, String> {
        let v = c
            .pointer(&format!("/connections/{pin}/0"))
            .ok_or_else(|| format!("cell without pin {pin}"))?;
        read(v)
    };
    for (cname, c) in cells {
        let ty = c.get("type").and_then(Value::as_str).unwrap_or("");
        *counts.entry(ty.to_string()).or_default() += 1;
        let out_pin = match ty {
            "$_DFF_P_" | "$_DFF_N_" | "$_DFF_PP0_" | "$_DFF_PP1_" | "$_DFF_PN0_" | "$_DFF_PN1_" | "$_DLATCH_P_"
            | "$_DLATCH_N_" => "Q",
            _ => "Y",
        };
        let out = c
            .pointer(&format!("/connections/{out_pin}/0"))
            .and_then(Value::as_u64)
            .ok_or_else(|| format!("cell {cname} ({ty}) drives no net"))?;
        let y = format!("n{out}");
        let line = match ty {
            "$_BUF_" => format!("{y} = BUF({})", get(c, "A")?),
            "$_NOT_" => format!("{y} = NOT({})", get(c, "A")?),
            "$_AND_" | "$_OR_" | "$_XOR_" | "$_NAND_" | "$_NOR_" | "$_XNOR_" => {
                let g = ty.trim_start_matches("$_").trim_end_matches('_');
                format!("{y} = {g}({}, {})", get(c, "A")?, get(c, "B")?)
            }
            "$_ANDNOT_" => format!("{y} = AND({}, NOT({}))", get(c, "A")?, get(c, "B")?),
            "$_ORNOT_" => format!("{y} = OR({}, NOT({}))", get(c, "A")?, get(c, "B")?),
            "$_MUX_" => format!("{y} = MUX({}, {}, {})", get(c, "S")?, get(c, "A")?, get(c, "B")?),
            "$_DFF_P_" => format!("{y} = DFF({}, {})", get(c, "D")?, get(c, "C")?),
            "$_DFF_N_" => format!("{y} = DFF({}, NOT({}))", get(c, "D")?, get(c, "C")?),
            "$_DFF_PP0_" | "$_DFF_PP1_" | "$_DFF_PN0_" | "$_DFF_PN1_" => {
                let (d, clk, r) = (get(c, "D")?, get(c, "C")?, get(c, "R")?);
                // Active-low version of the reset, for DFFSR.
                let r_n = if ty.starts_with("$_DFF_PN") {
                    r
                } else {
                    format!("NOT({r})")
                };
                let (pre, clr) = if ty.ends_with("1_") {
                    (r_n, "1".to_string())
                } else {
                    ("1".to_string(), r_n)
                };
                let inst = format!("f{out}");
                body.push_str(&format!("  {inst} = DFFSR({d}, {clk}, {pre}, {clr})\n"));
                format!("{y} = {inst}.Q")
            }
            "$_DLATCH_P_" => format!("{y} = LATCH({}, {})", get(c, "D")?, get(c, "E")?),
            "$_DLATCH_N_" => format!("{y} = LATCH({}, NOT({}))", get(c, "D")?, get(c, "E")?),
            other => {
                return Err(format!(
                    "cell {cname}: type {other} is not supported; synthesise with 'abc -g AND,NAND,OR,NOR,XOR,XNOR,MUX' and 'dfflegalize' (see the drl-import docs)"
                ));
            }
        };
        body.push_str("  ");
        body.push_str(&line);
        body.push('\n');
    }
    let mut drl = String::new();
    let _ = writeln!(drl, "# {chip_name}: imported from the Yosys netlist of module {mname}.");
    let total: usize = counts.values().sum();
    let _ = writeln!(
        drl,
        "# {total} cells: {}",
        counts
            .iter()
            .map(|(k, v)| format!("{v} {k}"))
            .collect::<Vec<_>>()
            .join(", ")
    );
    let _ = writeln!(drl, "chip {chip_name}");
    if !ins.is_empty() {
        let _ = writeln!(drl, "  in  {}", ins.join(", "));
    }
    if !outs.is_empty() {
        let _ = writeln!(drl, "  out {}", outs.join(", "));
    }
    drl.push_str(&body);
    for a in &out_assign {
        drl.push_str(a);
        drl.push('\n');
    }
    drl.push_str("end\n");
    Ok(Imported {
        drl,
        chip: chip_name,
        cells: counts,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const HALF_ADDER: &str = r#"{
      "modules": {
        "half": {
          "attributes": { "top": "00000000000000000000000000000001" },
          "ports": {
            "a": { "direction": "input", "bits": [ 2 ] },
            "b": { "direction": "input", "bits": [ 3 ] },
            "s": { "direction": "output", "bits": [ 4 ] },
            "c": { "direction": "output", "bits": [ 5 ] },
            "q": { "direction": "output", "bits": [ 6, "0" ] }
          },
          "cells": {
            "$x": { "type": "$_XOR_", "connections": { "A": [ 2 ], "B": [ 3 ], "Y": [ 4 ] } },
            "$a": { "type": "$_AND_", "connections": { "A": [ 2 ], "B": [ 3 ], "Y": [ 5 ] } },
            "$f": { "type": "$_DFF_PP0_", "connections": { "C": [ 2 ], "D": [ 4 ], "R": [ 3 ], "Q": [ 6 ] } }
          }
        }
      }
    }"#;

    #[test]
    fn converts_cells_and_ports() {
        let r = to_drl(HALF_ADDER, None, None).expect("import");
        assert_eq!(r.chip, "HALF");
        assert!(r.drl.contains("n4 = XOR(a, b)"), "{}", r.drl);
        assert!(r.drl.contains("f6 = DFFSR(n4, a, 1, NOT(b))"), "{}", r.drl);
        assert!(r.drl.contains("q = {0:1, n6}"), "{}", r.drl);
        assert_eq!(r.cells.values().sum::<usize>(), 3);
    }

    #[test]
    fn unsupported_cells_are_explained() {
        let j = HALF_ADDER.replace("$_XOR_", "$_AOI3_");
        let e = to_drl(&j, None, None).expect_err("unsupported");
        assert!(e.contains("$_AOI3_"), "{e}");
    }
}
