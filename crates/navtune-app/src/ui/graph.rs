//! The live spectrum with the equalizer's curve on top, and the draggable points of the parametric equalizer.

use std::cell::RefCell;

use navtune_core::audio::{AudioProcessor, ResponseTable};
use navtune_core::model::EQMode;

use crate::format;
use crate::gfx::{FontSpec, TextAlign, VAlign};
use crate::state::{AppState, Range};
use crate::ui::theme::Color;
use crate::ui::widgets::{Id, Rect, Ui};

const MIN_FREQUENCY: f64 = 20.0;
const MAX_FREQUENCY: f64 = 20000.0;
const RANGE_DB: f64 = 15.0;
const CURVE_POINTS: usize = 160;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GraphKind {
    /// Just the picture.
    Small,
    /// With a grid and a readout under the pointer.
    Full,
    /// Also with the points of the parametric equalizer.
    Editor,
}

/// Where frequencies and levels are on the graph.
#[derive(Clone, Copy)]
struct Axes(Rect);

impl Axes {
    fn x(self, frequency: f64) -> f32 {
        self.0.x + self.0.w * ((frequency / MIN_FREQUENCY).log10() / 3.0) as f32
    }

    fn frequency(self, x: f32) -> f64 {
        let t = ((x - self.0.x) / self.0.w).clamp(0.0, 1.0) as f64;
        MIN_FREQUENCY * 10.0_f64.powf(t * 3.0)
    }

    fn y(self, decibels: f64) -> f32 {
        let decibels = decibels.clamp(-RANGE_DB, RANGE_DB);
        self.0.y + self.0.h * 0.5 - (decibels / RANGE_DB) as f32 * self.0.h * 0.44
    }

    fn decibels(self, y: f32) -> f64 {
        ((self.0.y + self.0.h * 0.5 - y) / (self.0.h * 0.44)) as f64 * RANGE_DB
    }
}

pub fn draw_frequency_graph(ui: &mut Ui, state: &mut AppState, r: Rect, kind: GraphKind, radius: f32) {
    let theme = ui.theme;
    let axes = Axes(r);
    let shadow = Color::rgba(0, 0, 0, if theme.dark { 64 } else { 28 });
    ui.fill_rrect(r.x, r.y + 3.0, r.w, r.h, radius, shadow);
    let stops = [(0.0, theme.graph_top), (1.0, theme.graph_bottom)];
    ui.fill_grad_rrect(r.x, r.y, r.w, r.h, radius, (r.x, r.y), (r.x, r.bottom()), &stops);

    ui.push_rounded_clip(r.x, r.y, r.w, r.h, radius);
    let palette = if state.config.dynamic_background {
        let glow = state.visuals.palette;
        let bass = state.visuals.bass * 0.08;
        for (color, x, y, width) in [(glow[0], 0.20, 0.18, 0.34), (glow[2], 0.82, 0.82, 0.36)] {
            ui.fill_radial_glow(
                r.x + r.w * x,
                r.y + r.h * y,
                r.w * (width + bass),
                r.h * 0.85,
                color.with_alpha(0.23 + bass),
                color.with_alpha(0.0),
            );
        }
        glow
    } else {
        [Color::BRAND_CYAN, Color::BRAND_INDIGO, Color::BRAND_PURPLE]
    };
    if kind != GraphKind::Small {
        draw_grid(ui, axes);
    }
    draw_spectrum(ui, state, r);

    let sample_rate = state.sample_rate();
    let filters = AudioProcessor::filters(&state.sound, sample_rate);
    let preamp = state.sound.preamp as f64;
    let curve = with_table(sample_rate, |table| {
        let levels = table.decibels(&filters, preamp);
        table.frequencies.iter().zip(levels).map(|(f, level)| (axes.x(*f), axes.y(level))).collect::<Vec<_>>()
    });
    let zero = axes.y(0.0);
    let area = [
        (0.0, Color::rgba(6, 182, 212, 68)),
        (0.5, Color::rgba(99, 102, 241, 46)),
        (1.0, Color::rgba(168, 85, 247, 68)),
    ];
    ui.fill_area_under_curve(&curve, zero, (r.x, r.y), (r.x, r.bottom()), &area);
    ui.draw_polyline(&curve, palette[1].with_alpha(0.20), 11.0);
    ui.draw_polyline(&curve, palette[0].with_alpha(0.36), 5.6);
    let bright = |i: usize, white: f32| palette[i].lerp(Color::WHITE, white);
    let line = [(0.0, bright(0, 0.35)), (0.5, bright(1, 0.42)), (1.0, bright(2, 0.38))];
    ui.draw_grad_polyline(&curve, (r.x, zero), (r.right(), zero), &line, 2.4);

    let is_editor = kind == GraphKind::Editor && state.sound.mode == EQMode::Parametric && state.is_on();
    let is_dragging = is_editor && draw_band_points(ui, state, axes);
    if kind != GraphKind::Small {
        if !is_dragging && ui.is_pointer_in(r) && ui.mem.drag.is_none() {
            let (x, frequency) = (ui.input.x, axes.frequency(ui.input.x));
            let level = filters.iter().map(|f| f.magnitude_db(frequency, sample_rate)).sum::<f64>() + preamp;
            let y = axes.y(level);
            ui.draw_line(x, r.y, x, r.bottom(), Color::rgba(255, 255, 255, 36), 1.0);
            ui.fill_circle(x, y, 4.0, Color::WHITE);
            ui.stroke_circle(x, y, 4.0, Color::BRAND_CYAN, 1.5);
            let text = format!("{} · {}", format::frequency(frequency), format::decibels(level as f32));
            draw_readout(ui, r, x, (y - 22.0).max(r.y + 18.0), &text);
        }
        draw_limiter(ui, state.gain_reduction_db(), r);
    }
    ui.pop_clip();
    ui.stroke_rrect(r.x, r.y, r.w, r.h, radius, Color::rgba(255, 255, 255, 24), 1.0);
}

/// Trigonometry for the curve, prepared once per sample rate.
fn with_table<T>(sample_rate: f64, body: impl FnOnce(&ResponseTable) -> T) -> T {
    thread_local! {
        static TABLE: RefCell<Option<(f64, ResponseTable)>> = const { RefCell::new(None) };
    }
    TABLE.with_borrow_mut(|cached| {
        let (_, table) = match cached {
            Some(entry) if entry.0 == sample_rate => entry,
            _ => cached.insert((
                sample_rate,
                ResponseTable::new(sample_rate, CURVE_POINTS, MIN_FREQUENCY, MAX_FREQUENCY),
            )),
        };
        body(table)
    })
}

fn draw_grid(ui: &mut Ui, axes: Axes) {
    let r = axes.0;
    let (line, zero_line) = (Color::rgba(255, 255, 255, 16), Color::rgba(255, 255, 255, 42));
    let (spec, text) = (FontSpec::ui(9.5, 600), Color::rgba(255, 255, 255, 108));
    for frequency in [50.0, 100.0, 200.0, 500.0, 1000.0, 2000.0, 5000.0, 10000.0] {
        let x = axes.x(frequency).round() + 0.5;
        ui.draw_line(x, r.y, x, r.bottom(), line, 1.0);
        let label = Rect::new(x - 20.0, r.bottom() - 16.0, 40.0, 14.0);
        ui.text(&format::short_frequency(frequency), label, spec, text, TextAlign::Center);
    }
    for level in [-12, -6, 0, 6, 12] {
        let y = axes.y(level as f64).round() + 0.5;
        ui.draw_line(r.x, y, r.right(), y, if level == 0 { zero_line } else { line }, 1.0);
        let label = if level == 0 { "0".to_string() } else { format!("{level:+}") };
        ui.draw_text(&label, r.x + 6.0, y - 13.0, 28.0, 12.0, spec, text, TextAlign::Left, VAlign::Bottom);
    }
}

fn draw_spectrum(ui: &mut Ui, state: &mut AppState, r: Rect) {
    let Some((bands, peaks)) = state.spectrum_bands() else { return };
    let points = |levels: &[f32]| -> Vec<(f32, f32)> {
        let step = r.w / levels.len() as f32;
        let place = |(i, level): (usize, &f32)| (r.x + step * (i as f32 + 0.5), r.bottom() - r.h * level * 0.90);
        levels.iter().enumerate().map(place).collect()
    };
    ui.fill_smooth_spectrum(&points(bands), r.x, r.right(), r.bottom(), r.y);
    ui.draw_polyline(&points(peaks), Color::rgba(56, 224, 255, 90), 1.2);
}

/// Returns true while a point is being dragged.
fn draw_band_points(ui: &mut Ui, state: &mut AppState, axes: Axes) -> bool {
    let r = axes.0;
    let place = |band: &navtune_core::model::EQBand| {
        (axes.x(band.frequency), axes.y(if band.kind.has_gain() { band.gain as f64 } else { 0.0 }))
    };
    let distance = |band: &navtune_core::model::EQBand| {
        let (x, y) = place(band);
        (ui.input.x - x).hypot(ui.input.y - y)
    };
    let nearest = state.sound.bands.iter().min_by(|a, b| distance(a).total_cmp(&distance(b)));
    let hovered = nearest
        .filter(|band| distance(band) < 17.0 && ui.mem.drag.is_none() && ui.is_pointer_in(r))
        .map(|band| band.id);
    if let Some(id) = hovered {
        ui.mem.is_over_control = true;
        if ui.input.pressed {
            state.selected_band_id = Some(id);
            if ui.input.double_clicked {
                state.update_band(id, |band| band.gain = 0.0);
            } else {
                ui.mem.drag = Some(Id::Band(id));
            }
        }
    }
    let dragged = state.sound.bands.iter().map(|b| b.id).find(|id| ui.mem.drag == Some(Id::Band(*id)));
    if let Some(id) = dragged {
        let frequency = axes.frequency(ui.input.x).round();
        let range = Range::GAIN;
        let gain = format::snap(axes.decibels(ui.input.y) as f32, range.step, range.min, range.max);
        state.update_band(id, |band| {
            band.frequency = frequency;
            if band.kind.has_gain() {
                band.gain = gain;
            }
        });
    }

    let selected = state.selected_band().map(|b| b.id);
    let mut readout = None;
    for (i, band) in state.sound.bands.iter().enumerate() {
        let (x, y) = place(band);
        let opacity = if band.enabled { 1.0 } else { 0.42 };
        let (is_selected, is_held) = (selected == Some(band.id), dragged == Some(band.id));
        let is_big = is_selected || is_held || hovered == Some(band.id);
        let halo = Color::BRAND_ACCENT.with_alpha(if is_selected { 0.45 } else { 0.22 } * opacity);
        ui.fill_circle(x, y, if is_big { 18.0 } else { 15.0 }, halo);
        let number = if is_selected {
            ui.fill_brand_circle(x, y, 12.0);
            ui.stroke_circle(x, y, 12.0, Color::WHITE.with_alpha(0.95 * opacity), 1.8);
            Color::WHITE
        } else {
            ui.fill_circle(x, y, 11.0, Color::WHITE.with_alpha(0.95 * opacity));
            ui.stroke_circle(x, y, 11.0, Color::BRAND_ACCENT.with_alpha(0.6 * opacity), 1.2);
            Color::BRAND_INDIGO
        };
        let label = Rect::new(x - 12.0, y - 12.0, 24.0, 24.0);
        let spec = FontSpec::ui(11.0, 700);
        ui.text(&(i + 1).to_string(), label, spec, number.with_alpha(opacity), TextAlign::Center);
        if is_held {
            let mut text = format::frequency(band.frequency);
            if band.kind.has_gain() {
                text += &format!(" · {}", format::decibels(band.gain));
            }
            readout = Some((x, y, text));
        }
    }
    if let Some((x, y, text)) = &readout {
        draw_readout(ui, r, *x, y - 28.0, text);
    }
    readout.is_some()
}

fn draw_readout(ui: &mut Ui, bounds: Rect, x: f32, y: f32, text: &str) {
    let spec = FontSpec::ui(10.5, 600);
    let width = ui.measure_text(text, spec, 160.0).0 + 14.0;
    let badge = Rect::new(
        (x - width * 0.5).clamp(bounds.x + 6.0, bounds.right() - width - 6.0),
        (y - 10.0).clamp(bounds.y + 6.0, bounds.bottom() - 26.0),
        width,
        20.0,
    );
    ui.panel(badge, 6.0, Color::rgba(14, 18, 36, 224), Color::BRAND_ACCENT.with_alpha(0.65));
    ui.text(text, badge, spec, Color::rgb(235, 240, 255), TextAlign::Center);
}

/// Shows that loud peaks are being held back.
fn draw_limiter(ui: &mut Ui, reduction: f32, bounds: Rect) {
    if reduction <= 0.3 {
        return;
    }
    let text = format!("Limiter -{reduction:.1} dB");
    let width = ui.text_width(&text, 10.0, 600, 140.0) + 20.0;
    let badge = Rect::new(bounds.right() - width - 8.0, bounds.y + 8.0, width, 19.0);
    ui.panel(badge, 9.5, Color::rgba(14, 16, 28, 200), Color::BRAND_AMBER.with_alpha(0.55));
    ui.fill_circle(badge.x + 8.0, badge.y + 9.5, 2.8, Color::BRAND_AMBER);
    let label = Rect::new(badge.x + 14.0, badge.y, width, 19.0);
    ui.label(&text, label, 10.0, 600, Color::rgb(253, 211, 120));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn axes_convert_both_ways() {
        let axes = Axes(Rect::new(20.0, 100.0, 600.0, 200.0));
        assert!((axes.x(20.0) - 20.0).abs() < 0.01 && (axes.x(20000.0) - 620.0).abs() < 0.01);
        for frequency in [31.0, 440.0, 9000.0] {
            assert!((axes.frequency(axes.x(frequency)) / frequency - 1.0).abs() < 1e-3);
        }
        for level in [-11.5, 0.0, 6.0] {
            assert!((axes.decibels(axes.y(level)) - level).abs() < 1e-3);
        }
    }
}
