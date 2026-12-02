//! The IC catalog against the logic chips: every part's pins carry every
//! logic pin bit exactly once, plus its supply, and nothing else.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use std::collections::BTreeSet;

use drl_core::Library;
use drl_hw::{Catalog, with_ttl};

#[test]
fn every_part_matches_its_logic_chip() {
    let lib = with_ttl(&Library::new()).expect("ttl74");
    let catalog = Catalog::builtin().expect("catalog");
    assert!(catalog.parts.len() >= 57);
    for p in &catalog.parts {
        let def = lib
            .get(&p.logic)
            .unwrap_or_else(|| panic!("{}: no chip {}", p.number, p.logic));
        let mut want = BTreeSet::new();
        for pin in def.inputs.iter().chain(&def.outputs) {
            if pin.width == 1 {
                want.insert(pin.name.clone());
            } else {
                for i in 0..pin.width {
                    want.insert(format!("{}[{i}]", pin.name));
                }
            }
        }
        let mut got = BTreeSet::new();
        let (mut gnd, mut vcc) = (0, 0);
        let mut numbers = BTreeSet::new();
        for (n, names) in &p.pins {
            assert!(numbers.insert(*n), "{}: pin {n} twice", p.number);
            for name in names {
                match name.as_str() {
                    "GND" => gnd += 1,
                    "VCC" => vcc += 1,
                    "NC" => {}
                    _ => assert!(got.insert(name.clone()), "{}: {name} twice", p.number),
                }
            }
        }
        assert_eq!(got, want, "{}: logic pins", p.number);
        assert_eq!((gnd, vcc), (1, 1), "{}: supply", p.number);
        let count: u32 = p.package.trim_start_matches("DIP").parse().expect("DIP size");
        assert_eq!(numbers.len() as u32, count, "{}: pins 1..{count}", p.number);
        assert_eq!(p.pin_count(), count, "{}", p.number);
    }
}

#[test]
fn families_and_drive() {
    let catalog = Catalog::builtin().expect("catalog");
    let p = catalog.by_number("74LS90").expect("90");
    assert!(p.made_in("LS") && !p.made_in("HC"));
    let p = catalog.by_number("74HCT541").expect("541");
    assert_eq!(p.drive_in("LS"), Some((24.0, 15.0)));
    assert_eq!(p.drive_in("HC"), Some((6.0, 6.0)));
    assert!(
        p.datasheet
            .as_deref()
            .is_some_and(|u| u.starts_with("https://www.ti.com/"))
    );
}
