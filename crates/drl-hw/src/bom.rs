//! The bill of materials, priced from a table the user keeps.
//!
//! The price table is a CSV file with a header line and the columns
//! `part,supplier,unit_price_usd,url` (more columns are ignored); `part`
//! is the value on the board (`74LS00`, `100nF`, `4.7k`).

use std::collections::BTreeMap;
use std::fmt::Write as _;

use crate::pack::Board;

/// A price from the table.
#[derive(Clone, Debug, PartialEq)]
pub struct Price {
    /// Who sells it.
    pub supplier: String,
    /// US dollars each.
    pub unit: f64,
    /// Where.
    pub url: String,
}

/// One line of the bill of materials.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    /// Value (`74LS00`).
    pub value: String,
    /// What it is.
    pub description: String,
    /// Footprint.
    pub footprint: String,
    /// How many.
    pub quantity: usize,
    /// Reference designators.
    pub references: Vec<String>,
    /// Its price, if the table has one.
    pub price: Option<Price>,
}

/// Parses a price table. Lines that do not parse are skipped.
pub fn parse_prices(csv: &str) -> BTreeMap<String, Price> {
    let mut out = BTreeMap::new();
    for line in csv.lines().skip(1) {
        let f: Vec<&str> = line.split(',').map(str::trim).collect();
        if f.len() < 3 || f[0].is_empty() || f[0].starts_with('#') {
            continue;
        }
        let Ok(unit) = f[2].trim_start_matches('$').parse::<f64>() else {
            continue;
        };
        out.insert(
            f[0].to_ascii_uppercase(),
            Price {
                supplier: f[1].to_string(),
                unit,
                url: f.get(3).map_or_else(String::new, |s| (*s).to_string()),
            },
        );
    }
    out
}

/// The bill of materials of a board.
pub fn bom(board: &Board, prices: &BTreeMap<String, Price>) -> Vec<Line> {
    let mut lines: BTreeMap<(String, String), Line> = BTreeMap::new();
    for c in &board.comps {
        let l = lines
            .entry((c.value.clone(), c.footprint.clone()))
            .or_insert_with(|| Line {
                value: c.value.clone(),
                description: c.description.clone(),
                footprint: c.footprint.clone(),
                quantity: 0,
                references: Vec::new(),
                price: prices.get(&c.value.to_ascii_uppercase()).cloned(),
            });
        l.quantity += 1;
        l.references.push(c.reference.clone());
    }
    let mut v: Vec<Line> = lines.into_values().collect();
    // ICs first, then by value.
    v.sort_by_key(|l| {
        (
            !l.references[0].starts_with('U'),
            l.references[0].chars().next(),
            l.value.clone(),
        )
    });
    v
}

/// Total price of the lines that have one, and how many lines lack one.
pub fn total(lines: &[Line]) -> (f64, usize) {
    let mut sum = 0.0;
    let mut missing = 0;
    for l in lines {
        match &l.price {
            Some(p) => sum += p.unit * l.quantity as f64,
            None => missing += 1,
        }
    }
    (sum, missing)
}

/// The bill of materials as CSV.
pub fn to_csv(lines: &[Line]) -> String {
    let mut s = String::from("quantity,value,description,references,footprint,supplier,unit_price_usd,total_usd,url\n");
    for l in lines {
        let (sup, unit, tot, url) = match &l.price {
            Some(p) => (
                p.supplier.clone(),
                format!("{:.2}", p.unit),
                format!("{:.2}", p.unit * l.quantity as f64),
                p.url.clone(),
            ),
            None => Default::default(),
        };
        let _ = writeln!(
            s,
            "{},{},\"{}\",\"{}\",{},{},{},{},{}",
            l.quantity,
            l.value,
            l.description,
            l.references.join(" "),
            l.footprint,
            sup,
            unit,
            tot,
            url
        );
    }
    s
}
