//! What the editor draws: chips as boxes with pins, the chips placed inside
//! the chip being edited, and the wires between their pins.
//!
//! The shapes follow DigitalBinaryLogic (after Digital Logic Sim). The
//! logic is not kept here: a chip is saved as `.drl` text, and this
//! description (positions, colours, wire paths) is kept next to it as the
//! chip's layout.

use serde::{Deserialize, Serialize};

/// Grid step, in world units.
pub const GRID: f32 = 0.125;
/// Radius of a 1-bit pin.
pub const PIN_RADIUS: f32 = 0.185 / 2.0;

/// A 2D point or size in world units.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Vec2 {
    /// Horizontal coordinate (grows to the right).
    pub x: f32,
    /// Vertical coordinate (grows upwards).
    pub y: f32,
}

impl Vec2 {
    /// Shorthand constructor.
    pub const fn new(x: f32, y: f32) -> Vec2 {
        Vec2 { x, y }
    }
}

/// An RGBA colour with components in `0..=1`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Colour {
    /// Red.
    pub r: f32,
    /// Green.
    pub g: f32,
    /// Blue.
    pub b: f32,
    /// Alpha.
    pub a: f32,
}

impl Colour {
    /// Opaque colour.
    pub const fn rgb(r: f32, g: f32, b: f32) -> Colour {
        Colour { r, g, b, a: 1.0 }
    }
}

/// Colour theme of a pin and its wires: 1 shows bright, 0 dark.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PinColour {
    /// Red (default, as in Digital Logic Sim).
    #[default]
    Red,
    /// Orange.
    Orange,
    /// Yellow.
    Yellow,
    /// Green.
    Green,
    /// Blue.
    Blue,
    /// Violet.
    Violet,
    /// Pink.
    Pink,
    /// White.
    White,
}

impl PinColour {
    /// All colours in menu order.
    pub const ALL: [PinColour; 8] = [
        PinColour::Red,
        PinColour::Orange,
        PinColour::Yellow,
        PinColour::Green,
        PinColour::Blue,
        PinColour::Violet,
        PinColour::Pink,
        PinColour::White,
    ];
}

/// How a pin shows its value next to it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PinValueDisplayMode {
    /// Nothing shown.
    Off,
    /// Unsigned decimal.
    #[default]
    Unsigned,
    /// Two's-complement decimal.
    Signed,
    /// Hexadecimal.
    Hex,
    /// The bits themselves.
    Binary,
}

impl PinValueDisplayMode {
    /// All modes in menu order.
    pub const ALL: [PinValueDisplayMode; 5] = [
        PinValueDisplayMode::Off,
        PinValueDisplayMode::Unsigned,
        PinValueDisplayMode::Signed,
        PinValueDisplayMode::Hex,
        PinValueDisplayMode::Binary,
    ];
}

/// Where a chip's name is drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum NameDisplayLocation {
    /// In the middle of the body.
    #[default]
    Centre,
    /// Above the body.
    Top,
    /// Not drawn.
    Hidden,
}

/// What a box is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ChipType {
    /// A chip of the project.
    #[default]
    Custom,
    /// A DRL built-in or part (gates, flip-flops, memories, CPUs...).
    Builtin,
    /// An input pin of the chip being edited.
    In,
    /// An output pin of the chip being edited.
    Out,
    /// A constant.
    Const,
    /// Bits taken apart.
    Split,
    /// Bits put together.
    Join,
    /// A terminal (its screen is drawn on the box).
    Terminal,
}

impl ChipType {
    /// `(is_input, width)` for the pins of the edited chip.
    pub fn dev_pin(self, desc: &ChipDescription) -> Option<(bool, u32)> {
        match self {
            ChipType::In => desc.output_pins.first().map(|p| (true, p.width)),
            ChipType::Out => desc.input_pins.first().map(|p| (false, p.width)),
            _ => None,
        }
    }
}

/// A pin of a chip.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PinDescription {
    /// Label (the `.drl` pin name).
    pub name: String,
    /// Unique within the chip.
    pub id: i32,
    /// Position of the pin inside the edited chip (unused on boxes).
    #[serde(default)]
    pub position: Vec2,
    /// Width in bits (1 to 64).
    pub width: u32,
    /// Wire colour theme.
    #[serde(default)]
    pub colour: PinColour,
    /// Value label shown next to the pin.
    #[serde(default)]
    pub value_display_mode: PinValueDisplayMode,
}

/// Identifies a pin inside a chip: a pin of a placed chip
/// (`owner = subchip id`, `pin = pin id`) or one of the edited chip's own
/// pins (`owner = pin id`, `pin = 0`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PinAddress {
    /// Owner (subchip or pin) id.
    pub owner: i32,
    /// Pin id within the owner.
    pub pin: i32,
}

impl PinAddress {
    /// Address of a subchip pin.
    pub const fn new(owner: i32, pin: i32) -> PinAddress {
        PinAddress { owner, pin }
    }

    /// Address of one of the edited chip's own pins.
    pub const fn dev_pin(id: i32) -> PinAddress {
        PinAddress { owner: id, pin: 0 }
    }
}

/// Colour override for one output pin of a subchip.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct OutputPinColourInfo {
    /// Chosen colour.
    pub pin_colour: PinColour,
    /// The pin.
    pub pin_id: i32,
}

/// A chip placed inside another chip.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SubChipDescription {
    /// The box's key in the library (`AND:8x3`, `RAM:8@16`, `HALF`...).
    pub name: String,
    /// Unique within the parent chip, always > 0.
    pub id: i32,
    /// Its name in the `.drl` text (`u1`, `alu`...).
    #[serde(default)]
    pub label: String,
    /// Centre of the chip.
    pub position: Vec2,
    /// Quarter turns clockwise, 0 to 3. Only changes how the chip is drawn.
    #[serde(default)]
    pub rotation: u8,
    /// Per-pin colour overrides.
    #[serde(default)]
    pub output_pin_colour_info: Vec<OutputPinColourInfo>,
    /// `with` options of the call, as written (`period=500ns`), and for a
    /// constant its value.
    #[serde(default)]
    pub options: String,
}

/// How the ends of a wire attach.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[allow(clippy::enum_variant_names)]
pub enum WireConnectionType {
    /// Pin to pin.
    #[default]
    ToPins,
    /// The source end joins another wire.
    ToWireSource,
    /// The target end joins another wire.
    ToWireTarget,
}

/// A wire from an output (or input pin) to an input (or output pin).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WireDescription {
    /// Driving pin.
    pub source_pin_address: PinAddress,
    /// Driven pin.
    pub target_pin_address: PinAddress,
    /// How the ends attach.
    #[serde(default)]
    pub connection_type: WireConnectionType,
    /// Path, from source to target.
    #[serde(default)]
    pub points: Vec<Vec2>,
}

/// A chip: its pins, the chips inside it and the wires between them.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ChipDescription {
    /// Name (the `.drl` chip name, or a box's label).
    pub name: String,
    /// Where the name is drawn.
    #[serde(default)]
    pub name_location: NameDisplayLocation,
    /// What it is.
    #[serde(default)]
    pub chip_type: ChipType,
    /// Body size.
    pub size: Vec2,
    /// Body colour.
    pub colour: Colour,
    /// Input pins (the edited chip's own pins while it is edited).
    #[serde(default)]
    pub input_pins: Vec<PinDescription>,
    /// Output pins.
    #[serde(default)]
    pub output_pins: Vec<PinDescription>,
    /// Chips inside.
    #[serde(default)]
    pub sub_chips: Vec<SubChipDescription>,
    /// Wires inside.
    #[serde(default)]
    pub wires: Vec<WireDescription>,
    /// The `.drl` chip delay, as written after `delay` (`rise 9ns fall 10ns`).
    #[serde(default)]
    pub delay: String,
}

/// A named group of chips in the library and bottom bar.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ChipCollection {
    /// Group name.
    pub name: String,
    /// Chip keys, in display order.
    pub chips: Vec<String>,
    /// Expanded in the bottom bar.
    #[serde(default)]
    pub is_toggled_open: bool,
}

/// An entry of the bottom bar: a chip or a whole collection.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StarredItem {
    /// Chip key or collection name.
    pub name: String,
    /// True for a collection.
    pub is_collection: bool,
}

/// Editor settings and the bottom bar of a project.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProjectDescription {
    /// Main pin label mode: 0 always, 1 on hover, 2 never.
    #[serde(default)]
    pub prefs_main_pin_names_display_mode: u8,
    /// Subchip pin label mode: 0 always, 1 on hover, 2 never.
    #[serde(default = "one")]
    pub prefs_chip_pin_names_display_mode: u8,
    /// Grid: 0 off, 1 on.
    #[serde(default)]
    pub prefs_grid_display_mode: u8,
    /// Snap to grid: 0 only while holding Ctrl, 1 always.
    #[serde(default)]
    pub prefs_snapping: u8,
    /// Straight wires: 0 only while holding Shift, 1 always.
    #[serde(default)]
    pub prefs_straight_wires: u8,
    /// Simulation paused.
    #[serde(default)]
    pub prefs_sim_paused: bool,
    /// Simulated time per real second, in picoseconds.
    #[serde(default = "default_speed")]
    pub prefs_sim_ps_per_second: u64,
    /// Power-up value of flip-flops, memories and undriven nets: 0 (as in
    /// DigitalBinaryLogic) or `x` (unknown, as on real chips).
    #[serde(default)]
    pub prefs_power_up_unknown: bool,
    /// Bottom bar entries.
    #[serde(default)]
    pub starred_list: Vec<StarredItem>,
    /// Library groups.
    #[serde(default)]
    pub chip_collections: Vec<ChipCollection>,
}

impl Default for ProjectDescription {
    fn default() -> Self {
        ProjectDescription {
            prefs_main_pin_names_display_mode: 0,
            prefs_chip_pin_names_display_mode: 1,
            prefs_grid_display_mode: 0,
            prefs_snapping: 0,
            prefs_straight_wires: 0,
            prefs_sim_paused: false,
            prefs_sim_ps_per_second: default_speed(),
            prefs_power_up_unknown: false,
            starred_list: Vec::new(),
            chip_collections: Vec::new(),
        }
    }
}

fn one() -> u8 {
    1
}

fn default_speed() -> u64 {
    // 10 µs of circuit time per second: a 1 kHz clock blinks along.
    10_000_000
}

// ------------------------------------------------------------------------
// Geometry of boxes
// ------------------------------------------------------------------------

/// Grid cells a pin of `width` bits takes on a chip edge.
pub fn pin_grid_height(width: u32) -> u32 {
    match width {
        0 | 1 => 2,
        2..=4 => 3,
        5..=8 => 4,
        9..=12 => 5,
        13..=16 => 6,
        17..=32 => 7,
        _ => 8,
    }
}

/// Height of a pin drawn on a chip edge.
pub fn pin_height(width: u32) -> f32 {
    match width {
        0 | 1 => PIN_RADIUS * 2.0,
        2..=4 => 0.3,
        5..=8 => 0.43,
        9..=12 => 0.52,
        13..=16 => 0.6,
        17..=32 => 0.7,
        _ => 0.8,
    }
}

/// Smallest chip height that fits `pins` on one edge.
pub fn min_height_for_pins(pins: &[PinDescription]) -> f32 {
    pins.iter().map(|p| pin_grid_height(p.width)).sum::<u32>() as f32 * GRID
}

/// Vertical offsets (from the chip centre) of `pins` on an edge of a chip
/// of `height`: stacked from the top, spread evenly on a taller chip.
pub fn pin_offsets(pins: &[PinDescription], height: f32) -> Vec<f32> {
    let needed = min_height_for_pins(pins);
    if pins.is_empty() || needed <= 0.0 {
        return Vec::new();
    }
    let scale = (height / needed).max(1.0);
    let mut y = needed * scale / 2.0;
    pins.iter()
        .map(|p| {
            let h = pin_grid_height(p.width) as f32 * GRID * scale;
            let centre = y - h / 2.0;
            y -= h;
            centre
        })
        .collect()
}

/// A box for chip `name` with these pins, sized to fit them and its name.
pub fn boxed(
    name: &str,
    label: &str,
    chip_type: ChipType,
    colour: Colour,
    inputs: &[(String, u32)],
    outputs: &[(String, u32)],
) -> ChipDescription {
    let pin = |(i, (n, w)): (usize, &(String, u32)), base: i32| PinDescription {
        name: n.clone(),
        id: base + i as i32,
        position: Vec2::default(),
        width: *w,
        colour: PinColour::Red,
        value_display_mode: PinValueDisplayMode::Unsigned,
    };
    let input_pins: Vec<_> = inputs.iter().enumerate().map(|p| pin(p, 0)).collect();
    let output_pins: Vec<_> = outputs.iter().enumerate().map(|p| pin(p, 1000)).collect();
    let pins_h = min_height_for_pins(&input_pins).max(min_height_for_pins(&output_pins));
    let name_w = label.chars().count() as f32 * 0.16 + 0.4;
    let width = name_w.max(GRID * 6.0);
    let height = pins_h.max(GRID * 4.0);
    ChipDescription {
        name: name.to_string(),
        name_location: NameDisplayLocation::Centre,
        chip_type,
        size: Vec2::new((width / GRID).ceil() * GRID, (height / GRID).ceil() * GRID),
        colour,
        input_pins,
        output_pins,
        sub_chips: Vec::new(),
        wires: Vec::new(),
        delay: String::new(),
    }
}

/// Orders the edited chip's pins top to bottom (as its box shows them) and
/// sizes its box.
pub fn finish_custom_chip(c: &mut ChipDescription) {
    c.chip_type = ChipType::Custom;
    c.input_pins.sort_by(|a, b| b.position.y.total_cmp(&a.position.y));
    c.output_pins.sort_by(|a, b| b.position.y.total_cmp(&a.position.y));
    let pins_h = min_height_for_pins(&c.input_pins).max(min_height_for_pins(&c.output_pins));
    let name_w = c.name.chars().count() as f32 * 0.16 + 0.4;
    let width = name_w.max(GRID * 6.0);
    let height = pins_h.max(GRID * 4.0);
    c.size = Vec2::new((width / GRID).ceil() * GRID, (height / GRID).ceil() * GRID);
    c.name_location = NameDisplayLocation::Centre;
}
