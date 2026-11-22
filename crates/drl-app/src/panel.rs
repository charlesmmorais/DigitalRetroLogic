//! The Altair 8800 front panel: lamps and switches, drawn and clickable.

use egui::{Align2, Color32, CornerRadius, FontId, Pos2, Rect, Sense, Stroke, Ui, pos2, vec2};

use drl_machines::altair::{Altair, Switch};

const BLUE: Color32 = Color32::from_rgb(28, 44, 92);
const STRIPE: Color32 = Color32::from_rgb(220, 222, 226);
const DARK: Color32 = Color32::from_rgb(18, 20, 26);
const LIT: Color32 = Color32::from_rgb(255, 50, 40);
const UNLIT: Color32 = Color32::from_rgb(70, 18, 16);
const LABEL: Color32 = Color32::from_rgb(230, 232, 240);
const LABEL_DARK: Color32 = Color32::from_rgb(30, 34, 50);

/// Height of the panel.
pub const HEIGHT: f32 = 300.0;

/// X of bit `i` (15..0) in a row of 16, grouped in octal as on the panel.
fn bit_x(left: f32, width: f32, bit: u32) -> f32 {
    // Octal groups from the right: 2-1-0 | 5-4-3 | 8-7-6 | 11-10-9 | 14-13-12 | 15.
    let slot = 15 - bit;
    let group = (bit / 3) as f32;
    let gaps = 5.0 - group;
    let step = width / 18.5;
    left + step * (slot as f32 + gaps * 0.5) + step * 0.5
}

fn lamp(p: &egui::Painter, c: Pos2, on: bool, label: &str, dark_label: bool) {
    p.circle_filled(c, 7.0, DARK);
    p.circle_filled(c, 5.5, if on { LIT } else { UNLIT });
    if on {
        p.circle_filled(c + vec2(-1.5, -1.5), 1.8, Color32::from_rgb(255, 190, 180));
    }
    p.text(
        c + vec2(0.0, 13.0),
        Align2::CENTER_TOP,
        label,
        FontId::proportional(10.0),
        if dark_label { LABEL_DARK } else { LABEL },
    );
}

/// A toggle switch: returns true if clicked.
fn toggle(ui: &mut Ui, p: &egui::Painter, c: Pos2, up: bool, id: &str) -> bool {
    let r = Rect::from_center_size(c, vec2(16.0, 34.0));
    let resp = ui.interact(r, ui.scope_id().with(id), Sense::click());
    p.rect_filled(r, CornerRadius::same(3), DARK);
    let lever = if up {
        Rect::from_min_size(r.min + vec2(4.0, 2.0), vec2(8.0, 16.0))
    } else {
        Rect::from_min_size(r.min + vec2(4.0, 16.0), vec2(8.0, 16.0))
    };
    let face = if resp.hovered() {
        Color32::from_gray(250)
    } else {
        Color32::from_gray(215)
    };
    p.rect_filled(lever, CornerRadius::same(2), face);
    resp.clicked()
}

/// A momentary rocker with an action up and an action down; returns what was pressed.
fn rocker(ui: &mut Ui, p: &egui::Painter, c: Pos2, up: (&str, Switch), down: Option<(&str, Switch)>) -> Option<Switch> {
    let r = Rect::from_center_size(c, vec2(22.0, 40.0));
    let top = Rect::from_min_max(r.min, pos2(r.max.x, r.center().y));
    let bottom = Rect::from_min_max(pos2(r.min.x, r.center().y), r.max);
    let rt = ui.interact(top, ui.scope_id().with(up.0), Sense::click());
    let rb = down.map(|d| ui.interact(bottom, ui.scope_id().with(d.0), Sense::click()));
    p.rect_filled(r, CornerRadius::same(3), DARK);
    let face = |hover: bool| {
        if hover {
            Color32::from_gray(255)
        } else {
            Color32::from_gray(205)
        }
    };
    p.rect_filled(top.shrink(3.0), CornerRadius::same(2), face(rt.hovered()));
    if let Some(rb) = &rb {
        p.rect_filled(bottom.shrink(3.0), CornerRadius::same(2), face(rb.hovered()));
    }
    let font = FontId::proportional(9.5);
    p.text(
        r.center_top() - vec2(0.0, 4.0),
        Align2::CENTER_BOTTOM,
        up.0,
        font.clone(),
        LABEL_DARK,
    );
    if let Some(d) = down {
        p.text(
            r.center_bottom() + vec2(0.0, 4.0),
            Align2::CENTER_TOP,
            d.0,
            font,
            LABEL_DARK,
        );
    }
    if rt.clicked() {
        return Some(up.1);
    }
    match (rb, down) {
        (Some(rb), Some(d)) if rb.clicked() => Some(d.1),
        _ => None,
    }
}

/// Draws the panel and handles clicks on it.
pub fn show(ui: &mut Ui, m: &mut Altair) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), HEIGHT), Sense::hover());
    let p = ui.painter_at(rect);
    p.rect_filled(rect, CornerRadius::same(6), STRIPE);
    let blue = Rect::from_min_max(rect.min, pos2(rect.max.x, rect.min.y + 150.0));
    p.rect_filled(blue, CornerRadius::same(6), BLUE);
    p.text(
        rect.min + vec2(18.0, 12.0),
        Align2::LEFT_TOP,
        "ALTAIR 8800",
        FontId::proportional(22.0),
        LABEL,
    );
    p.text(
        rect.min + vec2(170.0, 20.0),
        Align2::LEFT_TOP,
        "COMPUTER · DigitalRetroLogic",
        FontId::proportional(11.0),
        LABEL,
    );

    let l = m.lamps();
    let left = rect.min.x + 30.0;
    // The 16-bit rows start right of the WAIT/HLDA lamps.
    let bits_left = left + 110.0;
    let width = rect.max.x - 30.0 - bits_left;

    // Status lamps (top left) and data lamps D7-D0 (top right).
    let status = [
        ("INTE", l.inte),
        ("PROT", false),
        ("MEMR", l.status & 0x80 != 0),
        ("INP", l.status & 0x40 != 0),
        ("M1", l.status & 0x20 != 0),
        ("OUT", l.status & 0x10 != 0),
        ("HLTA", l.status & 0x08 != 0),
        ("STACK", l.status & 0x04 != 0),
        ("WO", l.status & 0x02 == 0),
        ("INT", l.status & 0x01 != 0),
    ];
    let y1 = rect.min.y + 58.0;
    for (i, (name, on)) in status.iter().enumerate() {
        lamp(&p, pos2(left + 10.0 + i as f32 * 34.0, y1), *on, name, false);
    }
    for bit in 0..8u32 {
        let x = bit_x(bits_left, width, bit);
        lamp(&p, pos2(x, y1), l.data >> bit & 1 == 1, &format!("D{bit}"), false);
    }

    // WAIT, HLDA and the address lamps A15-A0.
    let y2 = rect.min.y + 112.0;
    lamp(&p, pos2(left + 10.0, y2), l.wait, "WAIT", false);
    lamp(&p, pos2(left + 44.0, y2), false, "HLDA", false);
    for bit in 0..16u32 {
        let x = bit_x(bits_left, width, bit);
        lamp(&p, pos2(x, y2), l.address >> bit & 1 == 1, &format!("A{bit}"), false);
    }

    // Address/data switches.
    let y3 = rect.min.y + 182.0;
    let small = FontId::proportional(10.0);
    let mid = |a: u32, b: u32| (bit_x(bits_left, width, a) + bit_x(bits_left, width, b)) / 2.0;
    p.text(
        pos2(mid(15, 8), y3 - 24.0),
        Align2::CENTER_CENTER,
        "SENSE SWITCHES  A15-A8",
        small.clone(),
        LABEL_DARK,
    );
    p.text(
        pos2(mid(7, 0), y3 - 24.0),
        Align2::CENTER_CENTER,
        "DATA  A7-A0",
        small.clone(),
        LABEL_DARK,
    );
    p.text(pos2(left, y3), Align2::LEFT_CENTER, "ADDRESS", small, LABEL_DARK);
    for bit in 0..16u32 {
        let x = bit_x(bits_left, width, bit);
        let up = m.switches >> bit & 1 == 1;
        if toggle(ui, &p, pos2(x, y3), up, &format!("sw{bit}")) {
            m.switches ^= 1 << bit;
        }
        p.text(
            pos2(x, y3 + 21.0),
            Align2::CENTER_TOP,
            format!("{bit}"),
            FontId::proportional(9.0),
            LABEL_DARK,
        );
    }

    // Control switches.
    let y4 = rect.min.y + 258.0;
    type Rocker<'a> = ((&'a str, Switch), Option<(&'a str, Switch)>);
    let controls: [Rocker<'_>; 5] = [
        (("STOP", Switch::Stop), Some(("RUN", Switch::Run))),
        (("SINGLE STEP", Switch::SingleStep), None),
        (
            ("EXAMINE", Switch::Examine),
            Some(("EXAMINE NEXT", Switch::ExamineNext)),
        ),
        (
            ("DEPOSIT", Switch::Deposit),
            Some(("DEPOSIT NEXT", Switch::DepositNext)),
        ),
        (("RESET", Switch::Reset), None),
    ];
    for (i, (up, down)) in controls.into_iter().enumerate() {
        let x = left + 70.0 + i as f32 * (width - 140.0) / 4.0;
        if let Some(s) = rocker(ui, &p, pos2(x, y4), up, down) {
            m.press(s);
        }
    }
    p.rect_stroke(
        rect,
        CornerRadius::same(6),
        Stroke::new(1.0, Color32::from_gray(90)),
        egui::StrokeKind::Inside,
    );
}
