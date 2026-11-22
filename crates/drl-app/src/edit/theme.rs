//! Colours, taken from Digital Logic Sim's theme.

use drl_core::Logic;

use super::model::{Colour, PinColour};
use egui::Color32;

/// Canvas background.
pub const BACKGROUND: Color32 = Color32::from_rgb(66, 66, 69);
/// Grid lines.
pub const GRID: Color32 = Color32::from_rgb(49, 49, 51);
/// Bottom bar and menu panels.
pub const PANEL: Color32 = Color32::from_rgb(30, 30, 32);
/// Pin fill.
pub const PIN: Color32 = Color32::BLACK;
/// Highlighted pin.
pub const PIN_HIGHLIGHT: Color32 = Color32::WHITE;
/// Dev pin handle.
pub const HANDLE: Color32 = Color32::from_gray(79);
/// Highlighted dev pin handle.
pub const HANDLE_HIGHLIGHT: Color32 = Color32::from_gray(178);

fn rgb(r: f32, g: f32, b: f32) -> [f32; 3] {
    [r, g, b]
}

fn to_c32(c: [f32; 3]) -> Color32 {
    Color32::from_rgb((c[0] * 255.0) as u8, (c[1] * 255.0) as u8, (c[2] * 255.0) as u8)
}

fn low(c: PinColour) -> [f32; 3] {
    match c {
        PinColour::Red => rgb(0.2, 0.1, 0.1),
        PinColour::Orange => rgb(0.28, 0.15, 0.01),
        PinColour::Yellow => rgb(0.26, 0.2, 0.07),
        PinColour::Green => rgb(0.1, 0.2, 0.1),
        PinColour::Blue => rgb(0.1, 0.14, 0.35),
        PinColour::Violet => rgb(0.19, 0.12, 0.28),
        PinColour::Pink => rgb(0.25, 0.1, 0.25),
        PinColour::White => rgb(0.35, 0.35, 0.35),
    }
}

fn high(c: PinColour) -> [f32; 3] {
    match c {
        PinColour::Red => rgb(0.95, 0.3, 0.31),
        PinColour::Orange => rgb(0.92, 0.44, 0.12),
        PinColour::Yellow => rgb(0.98, 0.76, 0.26),
        PinColour::Green => rgb(0.25, 0.66, 0.31),
        PinColour::Blue => rgb(0.2, 0.5, 1.0),
        PinColour::Violet => rgb(0.6, 0.4, 0.98),
        PinColour::Pink => rgb(0.84, 0.33, 0.9),
        PinColour::White => rgb(0.9, 0.9, 0.9),
    }
}

fn lerp(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

/// Colour of one bit: 1 bright, 0 dark, disconnected black.
pub fn bit(colour: PinColour, b: Option<bool>) -> Color32 {
    match b {
        None => Color32::BLACK,
        Some(false) => to_c32(low(colour)),
        Some(true) => to_c32(high(colour)),
    }
}

/// Colour of a wire or pin: the state of its first bit.
/// Colour of an unknown (`x`) value: a conflict, or never set.
pub const UNKNOWN: Color32 = Color32::from_rgb(214, 70, 190);

/// Colour of a wire or pin: its lowest bit, black when nothing drives it,
/// magenta when unknown.
pub fn state(colour: PinColour, s: Logic) -> Color32 {
    if s.z_mask() & 1 == 1 {
        bit(colour, None)
    } else if s.unk() & 1 == 1 {
        UNKNOWN
    } else {
        bit(colour, Some(s.val() & 1 == 1))
    }
}

/// Colour shown when the player hovers a toggle.
pub fn hover(colour: PinColour) -> Color32 {
    to_c32(lerp(low(colour), [1.0, 1.0, 1.0], 0.08))
}

/// Description colour as an egui colour.
pub fn from_desc(c: Colour) -> Color32 {
    Color32::from_rgba_unmultiplied(
        (c.r.clamp(0.0, 1.0) * 255.0) as u8,
        (c.g.clamp(0.0, 1.0) * 255.0) as u8,
        (c.b.clamp(0.0, 1.0) * 255.0) as u8,
        (c.a.clamp(0.0, 1.0) * 255.0) as u8,
    )
}

/// Darker shade used for chip outlines.
pub fn darken(c: Color32, f: f32) -> Color32 {
    Color32::from_rgb(
        (c.r() as f32 * f) as u8,
        (c.g() as f32 * f) as u8,
        (c.b() as f32 * f) as u8,
    )
}

/// Text colour readable on `bg`.
pub fn text_on(bg: Color32) -> Color32 {
    let l = 0.299 * bg.r() as f32 + 0.587 * bg.g() as f32 + 0.114 * bg.b() as f32;
    if l > 150.0 { Color32::BLACK } else { Color32::WHITE }
}

/// A lit segment or LED.
pub const SEG_ON: Color32 = Color32::from_rgb(255, 64, 48);
