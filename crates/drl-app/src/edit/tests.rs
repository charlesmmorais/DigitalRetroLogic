//! The editor's model: drawings to text and back, saving and simulating.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use std::path::PathBuf;

use drl_core::Logic;

use super::editor::new_chip;
use super::model::{PinAddress, Vec2};
use super::sim::Simulator;
use super::store::Project;
use super::text::to_drl;

fn temp_project(name: &str, sources: &[(&str, &str)]) -> (PathBuf, Project) {
    let base = std::env::temp_dir().join(format!("drl-edit-test-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&base).unwrap();
    let dir = drl_format::project::create(&base, name).unwrap();
    for (file, text) in sources {
        std::fs::write(dir.join("Circuits").join(file), text).unwrap();
    }
    let (p, problems) = Project::load(&dir).unwrap();
    assert!(problems.is_empty(), "{problems:?}");
    (base, p)
}

const DECODER: &str = "
chip DEC
  in  A, B, G
  out Y0, Y1, Y2, Y3
  delay rise 13ns fall 27ns
  en = AND(G, NOT(G)) with delay=0ns
  na = NOT(A)
  nb = NOT(B)
  Y0 = AND(G, nb, na)
  Y1 = AND(G, nb, A)
  Y2 = AND(G, B, na)
  Y3 = AND(G, B, A)
end
";

/// Values of the outputs of the drawn chip for inputs `vals` (by pin name).
fn run(p: &Project, chip: &super::model::ChipDescription, vals: &[(&str, u64)]) -> Vec<(String, Logic)> {
    let mut sim = Simulator::build(chip, &p.library, true);
    assert!(sim.error.is_none(), "{:?}\n{}", sim.error, sim.text);
    for (n, v) in vals {
        let pin = chip.input_pins.iter().find(|x| x.name == *n).expect("pin");
        sim.set_dev_input(pin.id, Logic::known(*v, pin.width));
    }
    chip.output_pins
        .iter()
        .map(|o| (o.name.clone(), sim.pin_state(PinAddress::dev_pin(o.id)).unwrap()))
        .collect()
}

#[test]
fn a_chip_from_text_simulates_like_the_text() {
    let (base, mut p) = temp_project("dec", &[("dec.drl", DECODER)]);
    let chip = p.open_chip("DEC").expect("open");
    assert_eq!(chip.input_pins.len(), 3);
    for a in 0..2 {
        for b in 0..2 {
            let out = run(&p, &chip, &[("A", a), ("B", b), ("G", 1)]);
            for (k, (name, v)) in out.iter().enumerate() {
                let want = u64::from(k as u64 == a + 2 * b);
                assert_eq!(
                    v.value(1),
                    Some(want),
                    "{name} for A={a} B={b}\n{}",
                    to_drl(&chip, &p.library, "DEC")
                );
            }
        }
    }
    let _ = std::fs::remove_dir_all(base);
}

#[test]
fn saving_writes_text_and_layout_and_reopens_the_same() {
    let (base, mut p) = temp_project("save", &[("dec.drl", DECODER)]);
    let mut chip = p.open_chip("DEC").expect("open");
    // Move a part: the saved layout keeps it.
    chip.sub_chips[0].position = Vec2::new(9.0, 9.0);
    let moved = chip.sub_chips[0].label.clone();
    p.save_chip(&chip).expect("save");
    let text = std::fs::read_to_string(p.dir().join("Circuits").join("dec.drl")).unwrap();
    assert!(text.contains("chip DEC"), "{text}");
    assert!(
        text.contains("delay rise 13ns fall 27ns"),
        "the chip's delay is kept:\n{text}"
    );
    let again = p.open_chip("DEC").expect("reopen");
    let s = again.sub_chips.iter().find(|s| s.label == moved).expect("part");
    assert_eq!(s.position, Vec2::new(9.0, 9.0));
    // The reopened chip still decodes.
    let out = run(&p, &again, &[("A", 1), ("B", 1), ("G", 1)]);
    assert_eq!(out[3].1.value(1), Some(1));
    // Changing the text by hand: the drawing is made again, positions kept by name.
    let edited = text.replace("Y3 = AND(G, B, A)", "Y3 = OR(G, B, A)");
    std::fs::write(p.dir().join("Circuits").join("dec.drl"), &edited).unwrap();
    p.reload().unwrap();
    let redrawn = p.open_chip("DEC").expect("redrawn");
    let s = redrawn.sub_chips.iter().find(|s| s.label == moved).expect("part");
    assert_eq!(s.position, Vec2::new(9.0, 9.0));
    let _ = std::fs::remove_dir_all(base);
}

#[test]
fn a_drawn_chip_saves_as_text_that_compiles() {
    let (base, mut p) = temp_project("drawn", &[]);
    let mut chip = new_chip();
    let mut ed = super::editor::Editor::new(chip.clone(), None);
    let a = ed.add_dev_pin(true, 8, egui::vec2(-3.0, 0.0));
    let y = ed.add_dev_pin(false, 4, egui::vec2(3.0, 0.0));
    let key = p.library.ensure("SPLIT:8/4,4").unwrap();
    let sp = ed.add_subchip(&key, egui::vec2(0.0, 0.0), String::new());
    let lib = p.library.clone();
    let pins = ed.pins(&lib);
    let src = pins
        .iter()
        .find(|g| g.address == PinAddress::dev_pin(a))
        .unwrap()
        .clone();
    let split_in = pins
        .iter()
        .find(|g| g.address.owner == sp && !g.is_source)
        .unwrap()
        .clone();
    let split_lo = pins
        .iter()
        .filter(|g| g.address.owner == sp && g.is_source)
        .nth(1)
        .unwrap()
        .clone();
    ed.add_wire(src.address, split_in.address, vec![], false);
    ed.add_wire(split_lo.address, PinAddress::dev_pin(y), vec![], false);
    if let Some(pn) = ed.chip.input_pins.first_mut() {
        pn.name = "X".into();
    }
    if let Some(pn) = ed.chip.output_pins.first_mut() {
        pn.name = "LOW".into();
    }
    chip = ed.finished_description("NIBBLE", super::model::Colour::rgb(0.3, 0.4, 0.5));
    let out = run(&p, &chip, &[("X", 0xA5)]);
    assert_eq!(out[0].1.value(4), Some(5), "{}", to_drl(&chip, &p.library, "NIBBLE"));
    p.save_chip(&chip).expect("save");
    assert!(p.library.is_custom("NIBBLE"));
    let _ = std::fs::remove_dir_all(base);
}

#[test]
fn the_74ls_chips_are_in_every_project() {
    let src = "
chip CNT
  in  CLK, CLR_N
  out Q:4
  c = SN74LS161(0, CLK, CLR_N, 1, 1, 1)
  Q = c.Q
end
";
    let (base, mut p) = temp_project("ttl", &[("cnt.drl", src)]);
    let lib = &p.library;
    assert!(lib.is_system("SN74LS00") && lib.is_system("sn74ls688"));
    assert!(!lib.is_system("CNT"));
    assert_eq!(lib.custom_names(), ["CNT"]);
    let ttl = lib.system_names();
    assert!(ttl.len() >= 57);
    assert_eq!(ttl.first().map(String::as_str), Some("SN74LS00"));
    let group = p
        .description
        .chip_collections
        .iter()
        .find(|c| c.name == super::boxes::TTL_GROUP)
        .expect("74LS group");
    assert_eq!(group.chips, ttl);
    assert!(lib.get("SN74LS161").is_some(), "the box is ready to place");
    // Its own chips are the project's; a 74LS cannot be deleted.
    assert!(p.drl.own_chips().all(|c| c.name == "CNT"));
    assert!(p.delete_chip("SN74LS00").is_err());
    // A drawing that places a 74LS saves and opens again.
    let chip = p.open_chip("CNT").expect("open");
    p.save_chip(&chip).expect("save");
    assert!(p.drl.errors().is_empty(), "{:?}", p.drl.errors());
    let _ = std::fs::remove_dir_all(base);
}
