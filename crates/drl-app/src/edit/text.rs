//! Between the editor's drawing and `.drl` text.
//!
//! [`to_drl`] writes the edited chip as `.drl`: every placed chip becomes a
//! named call (`u3 = AND(A, B) with width=8`), every wire an argument (or a
//! `wire ... ->` line when an input has several drivers), every splitter a
//! slice or a join. [`from_def`] goes the other way for a chip compiled
//! from text, placing its parts in columns from inputs to outputs; positions
//! saved earlier are kept for the parts whose names did not change.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;

use drl_core::builtins::{Delay, Options};
use drl_core::{ChipDef, ChipRef, Logic, Sig};

use super::boxes::{ChipLibrary, Key};
use super::model::{
    ChipDescription, ChipType, Colour, PinAddress, PinColour, PinDescription, PinValueDisplayMode, SubChipDescription,
    Vec2, WireConnectionType, WireDescription,
};

/// Most parts in a chip the editor opens (bigger ones are used as boxes).
pub const MAX_OPEN_PARTS: usize = 600;

/// A name usable in `.drl` text.
pub fn identifier(s: &str) -> String {
    let mut out: String = s
        .trim()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '_' { c } else { '_' })
        .collect();
    if out.is_empty() || out.starts_with(|c: char| c.is_ascii_digit()) || out == "_" {
        out.insert(0, 'P');
    }
    if ["chip", "in", "out", "end", "wire", "delay", "with", "colour", "color"]
        .iter()
        .any(|k| k.eq_ignore_ascii_case(&out))
    {
        out.push('_');
    }
    out
}

/// Names of the chip's pins and placed chips in the text, by id.
pub struct Names {
    /// Pin or subchip id to name.
    pub by_id: HashMap<i32, String>,
}

impl Names {
    /// Gives every pin and subchip a unique name (case-insensitive).
    pub fn of(chip: &ChipDescription) -> Names {
        let mut used: HashSet<String> = HashSet::new();
        let mut by_id = HashMap::new();
        let mut take = |base: String, id: i32| {
            let mut n = identifier(&base);
            let mut k = 2;
            while used.contains(&n.to_ascii_uppercase()) {
                n = format!("{}_{k}", identifier(&base));
                k += 1;
            }
            used.insert(n.to_ascii_uppercase());
            by_id.insert(id, n);
        };
        for p in chip.input_pins.iter().chain(&chip.output_pins) {
            take(p.name.clone(), p.id);
        }
        for s in &chip.sub_chips {
            let base = if s.label.trim().is_empty() {
                format!("u{}", s.id)
            } else {
                s.label.clone()
            };
            take(base, s.id);
        }
        Names { by_id }
    }

    fn get(&self, id: i32) -> String {
        self.by_id.get(&id).cloned().unwrap_or_else(|| format!("u{id}"))
    }
}

/// The `.drl` expression a wire source stands for.
fn source_expr(chip: &ChipDescription, lib: &ChipLibrary, names: &Names, a: PinAddress) -> Option<String> {
    if chip.input_pins.iter().any(|p| p.id == a.owner) {
        return Some(names.get(a.owner));
    }
    let s = chip.sub_chips.iter().find(|s| s.id == a.owner)?;
    let d = lib.get(&s.name)?;
    let k = lib.key(&s.name)?;
    let inst = names.get(s.id);
    let idx = d.output_pins.iter().position(|p| p.id == a.pin)?;
    let pin = &d.output_pins[idx];
    Some(match k {
        Key::Const(w) => const_text(&s.options, w),
        Key::Split(w, parts) => {
            let hi: u32 = parts[..idx].iter().sum();
            let top = w - hi - 1;
            let lo = top + 1 - parts[idx];
            slice(&inst, top, lo)
        }
        Key::Bits { lo, n, .. } => slice(&inst, lo + n - 1, lo),
        Key::Join(_) => inst,
        Key::Builtin { .. } if d.output_pins.len() == 1 => inst,
        _ => format!("{inst}.{}", pin.name),
    })
}

fn slice(net: &str, hi: u32, lo: u32) -> String {
    if hi == lo {
        format!("{net}[{hi}]")
    } else {
        format!("{net}[{hi}:{lo}]")
    }
}

/// A constant's text from its options (a number), at width `w`.
pub fn const_text(options: &str, w: u32) -> String {
    let v = parse_number(options).unwrap_or(0) & drl_core::mask(w);
    format!("{v:#X}:{w}").replace("0X", "0x")
}

/// A decimal, `0x` hex or `0b` binary number.
pub fn parse_number(s: &str) -> Option<u64> {
    let t = s.trim().replace('_', "");
    if let Some(h) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
        u64::from_str_radix(h, 16).ok()
    } else if let Some(b) = t.strip_prefix("0b").or_else(|| t.strip_prefix("0B")) {
        u64::from_str_radix(b, 2).ok()
    } else {
        t.parse().ok()
    }
}

/// Writes the edited chip as `.drl` text, named `name`.
pub fn to_drl(chip: &ChipDescription, lib: &ChipLibrary, name: &str) -> String {
    let names = Names::of(chip);
    let mut ins: Vec<&PinDescription> = chip.input_pins.iter().collect();
    let mut outs: Vec<&PinDescription> = chip.output_pins.iter().collect();
    ins.sort_by(|a, b| b.position.y.total_cmp(&a.position.y));
    outs.sort_by(|a, b| b.position.y.total_cmp(&a.position.y));
    let decl = |p: &PinDescription| {
        let n = names.get(p.id);
        if p.width == 1 { n } else { format!("{n}:{}", p.width) }
    };
    // Sources of each target pin, in wire order.
    let mut drivers: HashMap<PinAddress, Vec<String>> = HashMap::new();
    for w in &chip.wires {
        if let Some(e) = source_expr(chip, lib, &names, w.source_pin_address) {
            let list = drivers.entry(w.target_pin_address).or_default();
            if !list.contains(&e) {
                list.push(e);
            }
        }
    }
    let mut s = String::new();
    let _ = writeln!(s, "# Drawn in the DigitalRetroLogic editor.");
    let _ = writeln!(s, "chip {}", identifier(name).to_ascii_uppercase());
    if !ins.is_empty() {
        let _ = writeln!(
            s,
            "  in  {}",
            ins.iter().map(|p| decl(p)).collect::<Vec<_>>().join(", ")
        );
    }
    if !outs.is_empty() {
        let _ = writeln!(
            s,
            "  out {}",
            outs.iter().map(|p| decl(p)).collect::<Vec<_>>().join(", ")
        );
    }
    if !chip.delay.trim().is_empty() {
        let _ = writeln!(s, "  delay {}", chip.delay.trim());
    }
    let mut extra = String::new();
    for sub in &chip.sub_chips {
        let (Some(d), Some(k)) = (lib.get(&sub.name), lib.key(&sub.name)) else {
            continue;
        };
        let inst = names.get(sub.id);
        let arg = |p: &PinDescription, unconnected: &str| -> String {
            drivers
                .get(&PinAddress::new(sub.id, p.id))
                .and_then(|v| v.first().cloned())
                .unwrap_or_else(|| unconnected.to_string())
        };
        // Further drivers of an input: one `wire` line each.
        for p in &d.input_pins {
            if let Some(v) = drivers.get(&PinAddress::new(sub.id, p.id)) {
                for e in v.iter().skip(1) {
                    let _ = writeln!(extra, "  wire {e} -> {inst}.{}", p.name);
                }
            }
        }
        match &k {
            Key::Const(_) | Key::In(_) | Key::Out(_) => {}
            Key::Split(w, _) | Key::Bits { w, .. } => {
                let p = &d.input_pins[0];
                let _ = writeln!(s, "  {inst} = {}", arg(p, &format!("0:{w}")));
            }
            Key::Join(_) => {
                let parts: Vec<String> = d.input_pins.iter().map(|p| arg(p, &format!("0:{}", p.width))).collect();
                let _ = writeln!(s, "  {inst} = {{{}}}", parts.join(", "));
            }
            Key::Builtin { spec, width, addr, .. } => {
                let args: Vec<String> = d.input_pins.iter().map(|p| arg(p, "_")).collect();
                let mut opts = Vec::new();
                if !spec.fixed && spec.has_data_width() && *width != spec.default_width.max(1) {
                    opts.push(format!("width={width}"));
                }
                if !spec.fixed && spec.has_addr_width() && *addr != spec.default_addr {
                    opts.push(format!("addr={addr}"));
                }
                if !sub.options.trim().is_empty() {
                    opts.push(sub.options.trim().to_string());
                }
                let with = if opts.is_empty() {
                    String::new()
                } else {
                    format!(" with {}", opts.join(", "))
                };
                let call = format!("{}({}){with}", spec.name, args.join(", "));
                if d.output_pins.is_empty() {
                    let _ = writeln!(s, "  {call}");
                } else {
                    let _ = writeln!(s, "  {inst} = {call}");
                }
            }
            Key::Custom(n) => {
                let args: Vec<String> = d.input_pins.iter().map(|p| arg(p, "_")).collect();
                let call = format!("{n}({})", args.join(", "));
                if d.output_pins.is_empty() {
                    let _ = writeln!(s, "  {call}");
                } else {
                    let _ = writeln!(s, "  {inst} = {call}");
                }
            }
        }
    }
    s.push_str(&extra);
    for p in &outs {
        let n = names.get(p.id);
        match drivers.get(&PinAddress::dev_pin(p.id)).map(Vec::as_slice) {
            Some([one]) => {
                let _ = writeln!(s, "  {n} = {one}");
            }
            Some(many) => {
                for e in many {
                    let _ = writeln!(s, "  wire {e} -> {n}");
                }
            }
            None => {}
        }
    }
    s.push_str("end\n");
    s
}

/// A time in the shortest exact unit: `13ns`, `9500ps`.
pub fn time_text(ps: u32) -> String {
    if ps != 0 && ps.is_multiple_of(1_000_000) {
        format!("{}us", ps / 1_000_000)
    } else if ps.is_multiple_of(1000) {
        format!("{}ns", ps / 1000)
    } else {
        format!("{ps}ps")
    }
}

/// `with` options of a built-in, as text.
pub fn options_text(o: &Options) -> String {
    let mut v = Vec::new();
    if let Some(p) = o.period_ps {
        v.push(match u32::try_from(p) {
            Ok(p) => format!("period={}", time_text(p)),
            Err(_) => format!("period={p}ps"),
        });
    }
    if !o.data.is_empty() {
        let items: Vec<String> = o.data.iter().map(|d| format!("{d:#x}")).collect();
        v.push(format!("data=[{}]", items.join(", ")));
    }
    if let Some(Delay { rise_ps, fall_ps }) = o.delay {
        if rise_ps == fall_ps {
            v.push(format!("delay={}", time_text(rise_ps)));
        } else {
            v.push(format!("rise={}, fall={}", time_text(rise_ps), time_text(fall_ps)));
        }
    }
    if let Some(t) = o.setup_ps {
        v.push(format!("setup={}", time_text(t)));
    }
    if let Some(t) = o.hold_ps {
        v.push(format!("hold={}", time_text(t)));
    }
    v.join(", ")
}

fn pin(name: &str, id: i32, width: u32, pos: Vec2) -> PinDescription {
    PinDescription {
        name: name.to_string(),
        id,
        position: pos,
        width,
        colour: PinColour::Red,
        value_display_mode: PinValueDisplayMode::Unsigned,
    }
}

/// Builds the drawing of a compiled chip. Parts named as in `old` keep
/// their positions there. Errors if the chip is too big to draw.
#[allow(clippy::too_many_lines)]
pub fn from_def(
    def: &ChipDef,
    lib: &mut ChipLibrary,
    old: Option<&ChipDescription>,
) -> Result<ChipDescription, String> {
    if def.instances.len() > MAX_OPEN_PARTS {
        return Err(format!(
            "{} has {} parts, too many to draw; place it in other chips as a box",
            def.name,
            def.instances.len()
        ));
    }
    let mut chip = super::editor::new_chip();
    chip.name = def.name.clone();
    if let Some(Delay { rise_ps, fall_ps }) = def.delay {
        chip.delay = if rise_ps == fall_ps {
            time_text(rise_ps)
        } else {
            format!("rise {} fall {}", time_text(rise_ps), time_text(fall_ps))
        };
    }
    let mut next_id = 1;
    let mut id = || {
        let i = next_id;
        next_id += 1;
        i
    };
    // Net -> what drives it.
    let ni = def.inputs.len();
    let no = def.outputs.len();
    let mut dev_ids = Vec::new();
    for (k, p) in def.inputs.iter().enumerate() {
        let i = id();
        dev_ids.push(i);
        chip.input_pins
            .push(pin(&p.name, i, p.width, Vec2::new(-4.0, -(k as f32) * 0.6)));
    }
    for (k, p) in def.outputs.iter().enumerate() {
        let i = id();
        dev_ids.push(i);
        chip.output_pins
            .push(pin(&p.name, i, p.width, Vec2::new(4.0, -(k as f32) * 0.6)));
    }
    // Placed chips.
    let mut inst_ids = Vec::new();
    for inst in &def.instances {
        let key = match &inst.chip {
            ChipRef::Builtin(b) => Key::Builtin {
                spec: b.spec,
                width: b.width,
                addr: b.addr,
                inputs: b.n_inputs,
            }
            .text(),
            ChipRef::Custom(n) => n.clone(),
        };
        let key = lib
            .ensure(&key)
            .ok_or_else(|| format!("{}: cannot draw {key}", def.name))?;
        let options = match &inst.chip {
            ChipRef::Builtin(b) => options_text(&b.options),
            ChipRef::Custom(_) => String::new(),
        };
        let label = if inst.name.starts_with('_') {
            String::new()
        } else {
            inst.name.clone()
        };
        let i = id();
        inst_ids.push(i);
        chip.sub_chips.push(SubChipDescription {
            name: key,
            id: i,
            label,
            position: Vec2::default(),
            rotation: 0,
            output_pin_colour_info: Vec::new(),
            options,
        });
    }
    // Drivers of each net: (subchip or pin id, pin id).
    let mut net_src: HashMap<u32, PinAddress> = HashMap::new();
    for (k, &i) in dev_ids.iter().take(ni).enumerate() {
        net_src.insert(def.input_net(k), PinAddress::dev_pin(i));
    }
    for (inst, &i) in def.instances.iter().zip(&inst_ids) {
        let Some(d) = chip.sub_chips.iter().find(|s| s.id == i).and_then(|s| lib.get(&s.name)) else {
            continue;
        };
        for (k, &n) in inst.outputs.iter().enumerate() {
            if let Some(p) = d.output_pins.get(k) {
                net_src.insert(n, PinAddress::new(i, p.id));
            }
        }
    }
    let mut aliases: HashMap<u32, Vec<&Sig>> = HashMap::new();
    for (n, s) in &def.connections {
        aliases.entry(*n).or_default().push(s);
    }
    let mut wires: Vec<(PinAddress, PinAddress)> = Vec::new();
    let mut extra: Vec<SubChipDescription> = Vec::new();
    // Resolves a signal into the pins that drive it, making boxes for
    // constants, slices and joins.
    struct Ctx<'a> {
        net_src: &'a HashMap<u32, PinAddress>,
        aliases: &'a HashMap<u32, Vec<&'a Sig>>,
        wires: &'a mut Vec<(PinAddress, PinAddress)>,
        extra: &'a mut Vec<SubChipDescription>,
        next: i32,
        def: &'a ChipDef,
    }
    fn add_box(ctx: &mut Ctx<'_>, lib: &mut ChipLibrary, key: &str, options: String) -> Option<(i32, ChipDescription)> {
        let key = lib.ensure(key)?;
        let d = lib.get(&key)?.clone();
        let i = ctx.next;
        ctx.next += 1;
        ctx.extra.push(SubChipDescription {
            name: key,
            id: i,
            label: String::new(),
            position: Vec2::default(),
            rotation: 0,
            output_pin_colour_info: Vec::new(),
            options,
        });
        Some((i, d))
    }
    fn resolve(ctx: &mut Ctx<'_>, lib: &mut ChipLibrary, s: &Sig, depth: usize) -> Vec<PinAddress> {
        if depth > 64 {
            return Vec::new();
        }
        match s {
            Sig::Net(n) => net_sources(ctx, lib, *n, depth),
            Sig::Const(v, w) => {
                if v.z_mask() & drl_core::mask(*w) == drl_core::mask(*w) {
                    return Vec::new();
                }
                let value = v.value(*w).unwrap_or(0);
                match add_box(ctx, lib, &format!("CONST:{w}"), format!("{value:#x}")) {
                    Some((i, d)) => d
                        .output_pins
                        .first()
                        .map(|p| vec![PinAddress::new(i, p.id)])
                        .unwrap_or_default(),
                    None => Vec::new(),
                }
            }
            Sig::Slice { net, lo, width } => {
                let w = ctx.def.nets.get(*net as usize).map_or(0, |n| n.width);
                let src = net_sources(ctx, lib, *net, depth + 1);
                let Some((i, d)) = add_box(ctx, lib, &format!("BITS:{w}/{lo}+{width}"), String::new()) else {
                    return Vec::new();
                };
                if let Some(p) = d.input_pins.first() {
                    for a in src {
                        ctx.wires.push((a, PinAddress::new(i, p.id)));
                    }
                }
                d.output_pins
                    .first()
                    .map(|p| vec![PinAddress::new(i, p.id)])
                    .unwrap_or_default()
            }
            Sig::Concat(parts) => {
                let widths: Vec<String> = parts.iter().map(|p| p.width(ctx.def).to_string()).collect();
                let Some((i, d)) = add_box(ctx, lib, &format!("JOIN:{}", widths.join(",")), String::new()) else {
                    return Vec::new();
                };
                for (p, pd) in parts.iter().zip(d.input_pins.clone()) {
                    for a in resolve(ctx, lib, p, depth + 1) {
                        ctx.wires.push((a, PinAddress::new(i, pd.id)));
                    }
                }
                d.output_pins
                    .first()
                    .map(|p| vec![PinAddress::new(i, p.id)])
                    .unwrap_or_default()
            }
        }
    }
    fn net_sources(ctx: &mut Ctx<'_>, lib: &mut ChipLibrary, n: u32, depth: usize) -> Vec<PinAddress> {
        if let Some(a) = ctx.net_src.get(&n) {
            return vec![*a];
        }
        let sigs: Vec<Sig> = ctx
            .aliases
            .get(&n)
            .map(|v| v.iter().map(|s| (*s).clone()).collect())
            .unwrap_or_default();
        sigs.iter().flat_map(|s| resolve(ctx, lib, s, depth + 1)).collect()
    }
    let mut ctx = Ctx {
        net_src: &net_src,
        aliases: &aliases,
        wires: &mut wires,
        extra: &mut extra,
        next: next_id,
        def,
    };
    for (inst, &i) in def.instances.iter().zip(&inst_ids) {
        let Some(d) = chip
            .sub_chips
            .iter()
            .find(|s| s.id == i)
            .and_then(|s| lib.get(&s.name))
            .cloned()
        else {
            continue;
        };
        for (k, sig) in inst.inputs.iter().enumerate() {
            let Some(p) = d.input_pins.get(k) else { continue };
            for a in resolve(&mut ctx, lib, sig, 0) {
                ctx.wires.push((a, PinAddress::new(i, p.id)));
            }
        }
    }
    for k in 0..no {
        let target = PinAddress::dev_pin(dev_ids[ni + k]);
        let net = def.output_net(k);
        let sigs: Vec<Sig> = aliases
            .get(&net)
            .map(|v| v.iter().map(|s| (*s).clone()).collect())
            .unwrap_or_default();
        for s in &sigs {
            for a in resolve(&mut ctx, lib, s, 0) {
                ctx.wires.push((a, target));
            }
        }
    }
    chip.sub_chips.extend(extra);
    // Columns: a part's column is one more than its deepest source.
    let mut col: HashMap<i32, usize> = HashMap::new();
    for _ in 0..chip.sub_chips.len().min(64) + 1 {
        let mut changed = false;
        for (a, b) in &wires {
            let ca = col.get(&a.owner).copied().unwrap_or(0);
            if chip.sub_chips.iter().any(|s| s.id == b.owner) {
                let want = if chip.input_pins.iter().any(|p| p.id == a.owner) {
                    1
                } else {
                    ca + 1
                };
                let cb = col.entry(b.owner).or_insert(1);
                if *cb < want && want < 64 {
                    *cb = want;
                    changed = true;
                }
            }
        }
        if !changed {
            break;
        }
    }
    let mut rows: HashMap<usize, f32> = HashMap::new();
    let spacing = 2.6;
    let mut max_col = 1;
    for s in &mut chip.sub_chips {
        let c = col.get(&s.id).copied().unwrap_or(1);
        max_col = max_col.max(c);
        let h = lib.get(&s.name).map_or(1.0, |d| d.size.y);
        let y = rows.entry(c).or_insert(0.0);
        s.position = Vec2::new(c as f32 * spacing, *y - h / 2.0);
        *y -= h + 0.5;
    }
    for p in &mut chip.output_pins {
        p.position.x = (max_col + 1) as f32 * spacing;
    }
    for p in &mut chip.input_pins {
        p.position.x = -0.5;
    }
    // Earlier positions win.
    if let Some(old) = old {
        for s in &mut chip.sub_chips {
            if !s.label.is_empty()
                && let Some(o) = old.sub_chips.iter().find(|o| o.label.eq_ignore_ascii_case(&s.label))
            {
                s.position = o.position;
                s.rotation = o.rotation;
            }
        }
        for p in chip.input_pins.iter_mut().chain(chip.output_pins.iter_mut()) {
            if let Some(o) = old
                .input_pins
                .iter()
                .chain(&old.output_pins)
                .find(|o| o.name.eq_ignore_ascii_case(&p.name))
            {
                p.position = o.position;
                p.colour = o.colour;
                p.value_display_mode = o.value_display_mode;
            }
        }
    }
    chip.wires = wires
        .into_iter()
        .map(|(a, b)| WireDescription {
            source_pin_address: a,
            target_pin_address: b,
            connection_type: WireConnectionType::ToPins,
            points: Vec::new(),
        })
        .collect();
    chip.colour = Colour::rgb(0.5, 0.5, 0.5);
    chip.chip_type = ChipType::Custom;
    let _ = Logic::ZERO;
    Ok(chip)
}
