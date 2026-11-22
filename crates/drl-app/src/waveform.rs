//! Logic analyzer window: waveforms of a recording, with zoom, pan and a
//! time cursor.

use egui::{Align2, Color32, CornerRadius, FontId, Pos2, Rect, Sense, Stroke, Ui, pos2, vec2};

use drl_core::Logic;
use drl_core::trace::Recorder;

const NAME_W: f32 = 150.0;
const ROW_H: f32 = 26.0;
const HIGH: Color32 = Color32::from_rgb(90, 255, 120);
const BUS: Color32 = Color32::from_rgb(120, 200, 255);
const XCOL: Color32 = Color32::from_rgb(255, 80, 70);
const ZCOL: Color32 = Color32::from_rgb(240, 200, 60);

/// A recording on screen.
pub struct WaveView {
    rec: Recorder,
    /// Visible window, picoseconds.
    t0: f64,
    t1: f64,
    cursor: Option<f64>,
    end: f64,
}

impl WaveView {
    /// Shows `rec`, zoomed to all of it.
    pub fn new(rec: Recorder, end_ps: u64) -> WaveView {
        let start = rec.start_time() as f64;
        let end = (end_ps as f64).max(start + 1.0);
        WaveView {
            rec,
            t0: start,
            t1: end,
            cursor: None,
            end,
        }
    }

    /// The recording.
    pub fn recorder(&self) -> &Recorder {
        &self.rec
    }

    /// Segments of probe `i`: (start, end, value).
    fn segments(&self, i: usize) -> Vec<(f64, f64, Logic)> {
        let mut v = self.rec.initial().get(i).copied().unwrap_or_default();
        let mut t = self.rec.start_time() as f64;
        let mut out = Vec::new();
        for c in self.rec.changes().filter(|c| c.probe == i) {
            out.push((t, c.time_ps as f64, v));
            t = c.time_ps as f64;
            v = c.value;
        }
        out.push((t, self.end, v));
        out
    }

    fn value_at(&self, i: usize, t: f64) -> Logic {
        self.segments(i)
            .into_iter()
            .find(|&(a, b, _)| t >= a && t < b)
            .map_or_else(|| Logic::x(1), |(_, _, v)| v)
    }

    /// Draws the view and handles zoom (wheel), pan (drag) and the cursor (hover).
    pub fn show(&mut self, ui: &mut Ui) {
        let probes = self.rec.probes().to_vec();
        let h = ROW_H * probes.len() as f32 + 30.0;
        let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::click_and_drag());
        let p = ui.painter_at(rect);
        p.rect_filled(rect, CornerRadius::same(4), Color32::from_rgb(10, 12, 16));
        let plot = Rect::from_min_max(pos2(rect.min.x + NAME_W, rect.min.y + 22.0), rect.max - vec2(8.0, 6.0));
        // Zoom with the wheel around the pointer; pan by dragging.
        {
            let (t0, span) = (self.t0, (self.t1 - self.t0).max(1.0));
            let to_t = move |x: f32| t0 + f64::from((x - plot.min.x) / plot.width()) * span;
            if let Some(pos) = resp.hover_pos() {
                let scroll = ui.input(|i| i.smooth_scroll_delta.y);
                if scroll != 0.0 && plot.contains(pos) {
                    let at = to_t(pos.x);
                    let k = (-f64::from(scroll) / 200.0).exp();
                    self.t0 = at - (at - self.t0) * k;
                    self.t1 = at + (self.t1 - at) * k;
                }
            }
            if resp.dragged() {
                let dt = -f64::from(resp.drag_delta().x / plot.width()) * span;
                self.t0 += dt;
                self.t1 += dt;
            }
            if resp.double_clicked() {
                self.t0 = self.rec.start_time() as f64;
                self.t1 = self.end;
            }
        }
        let (t0, t1) = (self.t0, self.t1);
        let span = (t1 - t0).max(1.0);
        let to_x = move |t: f64| plot.min.x + ((t - t0) / span) as f32 * plot.width();
        let to_t = move |x: f32| t0 + f64::from((x - plot.min.x) / plot.width()) * span;
        self.cursor = resp.hover_pos().filter(|p| plot.contains(*p)).map(|p| to_t(p.x));

        // Time axis.
        let font = FontId::monospace(11.0);
        let step = nice_step(span / 8.0);
        let mut t = (t0 / step).ceil() * step;
        while t < t1 {
            let x = to_x(t);
            p.line_segment(
                [pos2(x, plot.min.y), pos2(x, plot.max.y)],
                Stroke::new(1.0, Color32::from_gray(35)),
            );
            p.text(
                pos2(x, rect.min.y + 4.0),
                Align2::CENTER_TOP,
                fmt_time(t),
                font.clone(),
                Color32::from_gray(150),
            );
            t += step;
        }

        for (i, probe) in probes.iter().enumerate() {
            let y0 = plot.min.y + i as f32 * ROW_H;
            let (top, bot) = (y0 + 4.0, y0 + ROW_H - 4.0);
            p.text(
                pos2(rect.min.x + 6.0, (top + bot) / 2.0),
                Align2::LEFT_CENTER,
                &probe.name,
                FontId::proportional(12.0),
                Color32::from_gray(210),
            );
            for (a, b, v) in self.segments(i) {
                if b < t0 || a > t1 {
                    continue;
                }
                let (xa, xb) = (to_x(a).max(plot.min.x), to_x(b).min(plot.max.x));
                draw_segment(&p, probe.width, v, xa, xb, top, bot, &font);
            }
        }

        // Cursor and its values.
        if let Some(t) = self.cursor {
            let x = to_x(t);
            p.line_segment(
                [pos2(x, plot.min.y), pos2(x, plot.max.y)],
                Stroke::new(1.0, Color32::from_rgb(255, 255, 255)),
            );
            let mut lines = vec![fmt_time(t)];
            for (i, probe) in probes.iter().enumerate() {
                lines.push(format!(
                    "{} = {}",
                    probe.name,
                    show_value(self.value_at(i, t), probe.width)
                ));
            }
            let text = lines.join("\n");
            let tip = Pos2::new((x + 10.0).min(rect.max.x - 170.0), plot.min.y + 4.0);
            let galley = ui
                .painter()
                .layout_no_wrap(text, FontId::monospace(11.0), Color32::WHITE);
            let bg = Rect::from_min_size(tip, galley.size() + vec2(8.0, 6.0));
            p.rect_filled(bg, CornerRadius::same(3), Color32::from_black_alpha(210));
            p.galley(tip + vec2(4.0, 3.0), galley, Color32::WHITE);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_segment(p: &egui::Painter, width: u32, v: Logic, xa: f32, xb: f32, top: f32, bot: f32, font: &FontId) {
    let mid = (top + bot) / 2.0;
    if width == 1 {
        let (y, c) = match (v.value(1), v.z_mask() & 1 == 1) {
            (Some(1), _) => (top, HIGH),
            (Some(_), _) => (bot, HIGH),
            (None, true) => (mid, ZCOL),
            (None, false) => (mid, XCOL),
        };
        p.line_segment([pos2(xa, y), pos2(xb, y)], Stroke::new(1.5, c));
        p.line_segment([pos2(xa, top), pos2(xa, bot)], Stroke::new(1.0, Color32::from_gray(70)));
        return;
    }
    let c = if v.is_known(width) {
        BUS
    } else if v.z_mask() != 0 {
        ZCOL
    } else {
        XCOL
    };
    let k = 3.0_f32.min((xb - xa) / 2.0);
    let pts = vec![
        pos2(xa, mid),
        pos2(xa + k, top),
        pos2(xb - k, top),
        pos2(xb, mid),
        pos2(xb - k, bot),
        pos2(xa + k, bot),
        pos2(xa, mid),
    ];
    p.add(egui::Shape::line(pts, Stroke::new(1.2, c)));
    let label = show_value(v, width);
    if xb - xa > 8.0 * label.len() as f32 + 6.0 {
        p.text(
            pos2((xa + xb) / 2.0, mid),
            Align2::CENTER_CENTER,
            label,
            font.clone(),
            c,
        );
    }
}

fn show_value(v: Logic, w: u32) -> String {
    match v.value(w) {
        Some(n) if w == 1 => n.to_string(),
        Some(n) => format!("{n:0d$X}", d = w.div_ceil(4) as usize),
        None if v.z_mask() & drl_core::mask(w) == drl_core::mask(w) => "z".into(),
        None => "x".into(),
    }
}

fn nice_step(raw: f64) -> f64 {
    let p = 10f64.powf(raw.max(1.0).log10().floor());
    for m in [1.0, 2.0, 5.0, 10.0] {
        if p * m >= raw {
            return p * m;
        }
    }
    p * 10.0
}

fn fmt_time(ps: f64) -> String {
    if ps >= 1e9 {
        format!("{:.3} ms", ps / 1e9)
    } else if ps >= 1e6 {
        format!("{:.3} us", ps / 1e6)
    } else if ps >= 1e3 {
        format!("{:.1} ns", ps / 1e3)
    } else {
        format!("{ps:.0} ps")
    }
}
