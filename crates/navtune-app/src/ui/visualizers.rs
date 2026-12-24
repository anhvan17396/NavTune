//! Eight ways to watch the music in the mini player.

use std::f32::consts::{FRAC_PI_2, PI, TAU};

use crate::gfx::{FontSpec, TextAlign, VAlign};
use crate::state::{AppState, Needle};
use crate::ui::mini_player::VISUALIZERS;
use crate::ui::theme::Color;
use crate::ui::widgets::{Rect, Ui};

const BARS: usize = 36;

struct Bars {
    levels: [f32; BARS],
    peaks: [f32; BARS],
}

impl Bars {
    fn of(state: &mut AppState) -> Self {
        let (phase, is_playing) = (state.visuals.phase, state.has_playing_media());
        let mut bars = Self { levels: [0.0; BARS], peaks: [0.0; BARS] };
        if let Some((bands, peaks)) = state.spectrum_bands() {
            for i in 0..BARS {
                let group = i * bands.len() / BARS..(i + 1) * bands.len() / BARS;
                bars.levels[i] = bands[group.clone()].iter().sum::<f32>() / group.len() as f32;
                bars.peaks[i] = peaks[group].iter().copied().fold(0.0, f32::max);
            }
        } else if is_playing {
            // NavTune hears nothing while it is off, so this only looks alive.
            for i in 0..BARS {
                let t = i as f32 / (BARS - 1) as f32;
                let envelope = (1.0 - (t - 0.38).abs() * 1.32).clamp(0.15, 1.0);
                let a = (phase * 2.0 + i as f32 * 0.38).sin() * 0.5 + 0.5;
                let b = (phase * 3.0 - i as f32 * 0.26).cos() * 0.5 + 0.5;
                bars.levels[i] = (envelope * (0.20 + 0.56 * a * b)).clamp(0.08, 0.80);
                bars.peaks[i] = bars.levels[i] + 0.07;
            }
        }
        bars
    }

    fn is_active(&self) -> bool {
        self.levels.iter().any(|level| *level > 0.01)
    }

    fn average(&self, range: std::ops::Range<usize>) -> f32 {
        let count = range.len() as f32;
        self.levels[range].iter().sum::<f32>() / count
    }
}

/// The three colors from left to right.
fn blend(palette: [Color; 3], t: f32) -> Color {
    if t < 0.5 {
        palette[0].lerp(palette[1], t * 2.0)
    } else {
        palette[1].lerp(palette[2], t * 2.0 - 1.0)
    }
}

/// Where bars go: evenly spread, standing on the bottom.
#[derive(Clone, Copy)]
struct Slots {
    left: f32,
    top: f32,
    bottom: f32,
    pitch: f32,
    width: f32,
}

impl Slots {
    fn new(r: Rect) -> Self {
        let margin = if r.h < 28.0 { 4.0 } else { 6.0 };
        let pitch = (r.w - 18.0) / BARS as f32;
        let width = (pitch * 0.60).clamp(3.0, 6.5);
        Self { left: r.x + 9.0 + (pitch - width) * 0.5, top: r.y + margin, bottom: r.bottom() - margin, pitch, width }
    }

    fn x(self, i: usize) -> f32 {
        self.left + i as f32 * self.pitch
    }

    fn height(self) -> f32 {
        self.bottom - self.top
    }
}

/// Clicking switches to the next style.
pub fn draw_visualizer(ui: &mut Ui, state: &mut AppState, r: Rect) {
    let dark = ui.theme.dark;
    let palette = state.visuals.palette;
    let style = VISUALIZERS.iter().position(|(id, ..)| *id == state.config.mini_visualizer_style).unwrap_or(0);
    let name = VISUALIZERS[style].0;
    let frame = if name == "vu_meter" { meter_places(r).0 } else { r };
    let hovered = ui.hover(frame, true);
    if hovered && ui.input.pressed {
        state.set_mini_visualizer(VISUALIZERS[(style + 1) % VISUALIZERS.len()].0);
    }
    let shade = |on_dark: Color, on_light: Color| if dark { on_dark } else { on_light };
    let ink = |alpha: u8| Color::rgba(15, 23, 42, alpha);
    let (fill, border) = match name {
        "wmp_green" => (Color::rgba(5, 13, 7, 218), Color::rgba(52, 232, 84, 52)),
        "oscilloscope" => (Color::rgba(4, 14, 10, 224), Color::rgba(64, 255, 148, 52)),
        "vu_meter" => (
            shade(Color::rgba(16, 13, 10, 215), Color::rgba(232, 222, 202, 225)),
            Color::rgba(245, 179, 86, if dark { 58 } else { 95 }),
        ),
        _ => (shade(Color::rgba(7, 9, 17, 135), ink(16)), shade(Color::rgba(255, 255, 255, 22), ink(18))),
    };
    let border = if hovered { shade(Color::rgba(255, 255, 255, 58), ink(46)) } else { border };
    ui.panel(frame, 9.0, fill, border);

    ui.push_rounded_clip(frame.x + 1.0, frame.y + 1.0, frame.w - 2.0, frame.h - 2.0, 8.0);
    match name {
        "vu_meter" => {
            let (_, left, right) = meter_places(r);
            let [left_needle, right_needle] = state.visuals.needles;
            draw_meter(ui, left, "L", left_needle);
            draw_meter(ui, right, "R", right_needle);
        }
        "oscilloscope" => draw_oscilloscope(ui, state, r),
        "wmp_green" => draw_leds(ui, r, &Bars::of(state)),
        "mirror" => draw_mirror(ui, r, palette, &Bars::of(state)),
        "radial" => draw_ring(ui, r, palette, state.visuals.bass, &Bars::of(state)),
        "ribbons" => draw_ribbons(ui, r, palette, state.visuals.phase, &Bars::of(state)),
        "soundcloud" => draw_soundcloud(ui, r, palette, &Bars::of(state)),
        _ => draw_bars(ui, r, palette, &Bars::of(state)),
    }
    ui.pop_clip();
}

fn draw_bars(ui: &mut Ui, r: Rect, palette: [Color; 3], bars: &Bars) {
    let (dark, slots) = (ui.theme.dark, Slots::new(r));
    let (height, radius) = (slots.height(), slots.width * 0.5);
    if dark && bars.is_active() {
        for (color, x) in [(palette[0], 0.35), (palette[2], 0.70)] {
            let (cx, cy) = (r.x + r.w * x, slots.bottom - height * 0.35);
            ui.fill_radial_glow(cx, cy, r.w * 0.34, height * 0.9, color.with_alpha(0.14), color.with_alpha(0.0));
        }
    }
    for i in 0..BARS {
        let (level, peak) = (bars.levels[i], bars.peaks[i]);
        let color = blend(palette, i as f32 / (BARS - 1) as f32);
        let bright = |white: f32| if dark { color.lerp(Color::WHITE, white) } else { color };
        let (x, h) = (slots.x(i), (level * height).max(2.6));
        let y = slots.bottom - h;
        if level > 0.06 {
            let stops = [(0.0, bright(0.25)), (1.0, color.with_alpha(0.70))];
            ui.fill_grad_rrect(x, y, slots.width, h, radius, (x, y), (x, slots.bottom), &stops);
        } else {
            ui.fill_rrect(x, y, slots.width, h, radius, color.with_alpha(0.24));
        }
        if peak > level + 0.035 && peak > 0.14 {
            let y = (slots.bottom - peak * height).max(slots.top);
            ui.fill_rrect(x, y, slots.width, 2.0, 1.0, bright(0.68).with_alpha(0.92));
        }
    }
}

/// Green segments with falling caps, like Windows Media Player's.
fn draw_leds(ui: &mut Ui, r: Rect, bars: &Bars) {
    let slots = Slots::new(r);
    let height = slots.height();
    let green = Color::rgb(28, 212, 62);
    let (x, y) = (r.center().0, slots.bottom - height * 0.35);
    ui.fill_radial_glow(x, y, r.w * 0.45, height * 0.95, green.with_alpha(0.11), green.with_alpha(0.0));
    let segment = if height < 20.0 { 2.0 } else { 2.4 };
    let pitch = segment + 1.4;
    let count = ((height + 1.4) / pitch).floor().max(3.0) as usize;
    for i in 0..BARS {
        let (x, peak) = (slots.x(i), bars.peaks[i]);
        let lit = (bars.levels[i] * count as f32).round() as usize;
        for s in 0..lit.max(1) {
            let color = match (s as f32 + 0.5) / count as f32 {
                t if t > 0.88 => Color::rgb(255, 78, 56),
                t if t > 0.72 => Color::rgb(235, 224, 52),
                t if t > 0.42 => Color::rgb(102, 252, 62),
                _ => green,
            };
            let opacity = if s < lit { 1.0 } else { 0.2 };
            let y = slots.bottom - (s as f32 + 1.0) * pitch + 1.4;
            ui.fill_rrect(x, y, slots.width, segment, 0.8, color.with_alpha(opacity));
        }
        if peak > 0.08 {
            let color = if peak > 0.88 { Color::rgb(255, 195, 180) } else { Color::rgb(215, 255, 215) };
            let y = (slots.bottom - peak * height).clamp(slots.top, slots.bottom - 2.4);
            ui.fill_rrect(x, y, slots.width, 2.0, 0.8, color.with_alpha(0.95));
        }
    }
}

/// Bars growing up and down from the middle.
fn draw_mirror(ui: &mut Ui, r: Rect, palette: [Color; 3], bars: &Bars) {
    let (dark, slots) = (ui.theme.dark, Slots::new(r));
    let (middle, half) = (r.center().1, slots.height() * 0.48);
    let stops = [
        (0.0, palette[0].with_alpha(0.35)),
        (0.5, palette[1].with_alpha(0.55)),
        (1.0, palette[2].with_alpha(0.35)),
    ];
    ui.draw_grad_line(r.x + 9.0, middle, r.right() - 9.0, middle, &stops, 1.0);
    for i in 0..BARS {
        let (level, peak) = (bars.levels[i], bars.peaks[i]);
        let color = blend(palette, i as f32 / (BARS - 1) as f32);
        let bright = |white: f32| if dark { color.lerp(Color::WHITE, white) } else { color };
        let (x, h) = (slots.x(i), (level * half).max(1.5));
        let stops = [(0.0, bright(0.25)), (0.5, color.with_alpha(0.80)), (1.0, color.with_alpha(0.58))];
        let (top, bottom) = (middle - h, middle + h);
        ui.fill_grad_rrect(x, top, slots.width, h * 2.0, slots.width * 0.45, (x, top), (x, bottom), &stops);
        if peak > level + 0.04 && peak > 0.14 {
            for y in [middle - peak * half, middle + peak * half - 1.8] {
                ui.fill_rrect(x, y, slots.width, 1.8, 0.9, bright(0.65).with_alpha(0.88));
            }
        }
    }
}

/// Rays around a ring that swells with the bass.
fn draw_ring(ui: &mut Ui, r: Rect, palette: [Color; 3], bass: f32, bars: &Bars) {
    let dark = ui.theme.dark;
    let ((x, y), side) = (r.center(), r.w.min(r.h));
    let radius = side * (0.24 + bass * 0.05);
    let room = side * 0.46 - radius;
    let glow = palette[1].with_alpha(if dark { 0.26 + bass * 0.22 } else { 0.16 + bass * 0.14 });
    ui.fill_radial_glow(x, y, radius * 1.9, radius * 1.9, glow, palette[1].with_alpha(0.0));
    let bright = |color: Color, white: f32| if dark { color.lerp(Color::WHITE, white) } else { color };
    let width = if side >= 70.0 { 1.8 } else { 1.2 };
    ui.stroke_circle(x, y, radius, bright(palette[0], 0.35).with_alpha(0.87), width);
    let width = if side >= 90.0 { 2.6 } else { 1.6 };
    for (i, level) in bars.levels.iter().enumerate() {
        let t = i as f32 / BARS as f32;
        let (sin, cos) = (t * TAU - FRAC_PI_2).sin_cos();
        let color = palette[(t * 3.0) as usize].lerp(palette[((t * 3.0) as usize + 1) % 3], (t * 3.0).fract());
        let (from, to) = (radius + 1.5, radius + 1.5 + (level * room).max(2.0));
        ui.draw_line(x + cos * from, y + sin * from, x + cos * to, y + sin * to, bright(color, 0.22), width);
    }
}

/// Three translucent waves driven by the lows, mids and highs.
fn draw_ribbons(ui: &mut Ui, r: Rect, palette: [Color; 3], phase: f32, bars: &Bars) {
    let margin = if r.h < 28.0 { 3.0 } else { 5.0 };
    let (top, bottom) = (r.y + margin, r.bottom() - margin);
    let (height, middle) = (bottom - top, r.y + r.h * 0.52);
    for (color, energy, frequency, offset, speed) in [
        (palette[0], bars.average(0..10), 1.8, 0.0, 1.0),
        (palette[1], bars.average(10..24), 2.6, 1.9, 1.0),
        (palette[2], bars.average(24..BARS), 3.4, 3.7, 2.0),
    ] {
        let reach = if bars.is_active() { (energy * height * 0.44).max(height * 0.08) } else { height * 0.04 };
        let points: Vec<(f32, f32)> = (0..64)
            .map(|i| {
                let t = i as f32 / 63.0;
                let wave = (t * TAU * frequency + phase * speed + offset).sin() * 0.65
                    + (t * TAU * frequency * 1.7 - phase * speed + offset).cos() * 0.35;
                let y = middle - wave * reach * (t * PI).sin().max(0.0).powf(0.7);
                (r.x + 4.0 + t * (r.w - 8.0), y.clamp(top, bottom - 1.0))
            })
            .collect();
        let stops = [(0.0, color.with_alpha(0.28)), (1.0, color.with_alpha(0.02))];
        ui.fill_area_under_curve(&points, bottom, (r.x, top), (r.x, bottom), &stops);
        ui.draw_polyline(&points, color.lerp(Color::WHITE, 0.25).with_alpha(0.88), 1.8);
    }
}

/// Thin bars above a fainter reflection.
fn draw_soundcloud(ui: &mut Ui, r: Rect, palette: [Color; 3], bars: &Bars) {
    const COUNT: usize = 52;
    let (dark, slots) = (ui.theme.dark, Slots::new(r));
    let height = slots.height();
    let pitch = (r.w - 18.0) / COUNT as f32;
    let width = (pitch * 0.62).clamp(1.8, 3.8);
    let split = slots.top + height * 0.64;
    for i in 0..COUNT {
        let t = i as f32 / (COUNT - 1) as f32;
        let place = t * (BARS - 1) as f32;
        let (a, b) = (place as usize, (place as usize + 1).min(BARS - 1));
        let level = bars.levels[a] + (bars.levels[b] - bars.levels[a]) * place.fract();
        let color = blend(palette, t);
        let color = if dark { color.lerp(Color::WHITE, 0.18) } else { color };
        let x = r.x + 9.0 + i as f32 * pitch + (pitch - width) * 0.5;
        let (up, down) = ((level * height * 0.62).max(2.0), (level * height * 0.33).max(1.2));
        ui.fill_rrect(x, split - up, width, up, width * 0.5, color);
        ui.fill_rrect(x, split + 1.5, width, down, width * 0.5, color.with_alpha(0.38));
    }
}

fn draw_oscilloscope(ui: &mut Ui, state: &AppState, r: Rect) {
    let margin = if r.h < 28.0 { 3.0 } else { 5.0 };
    let (left, width, middle) = (r.x + 8.0, r.w - 16.0, r.center().1);
    let grid = Color::rgba(48, 220, 128, 24);
    ui.draw_line(left, middle, left + width, middle, grid, 1.0);
    if r.h >= 46.0 {
        for quarter in 1..4 {
            let x = left + width * quarter as f32 / 4.0;
            ui.draw_line(x, r.y + margin, x, r.bottom() - margin, grid, 1.0);
        }
    }
    let mut samples = [0.0f32; 240];
    if state.recent_waveform(&mut samples) {
        // Quiet music still draws a clear line.
        let peak = samples.iter().fold(0.0f32, |peak, s| peak.max(s.abs()));
        let scale = if peak > 0.02 { (0.88 / peak).min(3.5) } else { 1.0 };
        samples = samples.map(|s| (s * scale).clamp(-1.0, 1.0));
    } else if state.has_playing_media() {
        let phase = state.visuals.phase;
        samples = std::array::from_fn(|i| {
            let t = i as f32 / 239.0;
            (t * 16.0 + phase * 3.0).sin() * 0.45 + (t * 37.0 - phase * 4.0).cos() * 0.22
        });
    }
    let reach = (r.h - margin * 2.0) * 0.44;
    let place = |(i, s): (usize, &f32)| (left + width * i as f32 / 239.0, middle - s * reach);
    let points: Vec<_> = samples.iter().enumerate().map(place).collect();
    ui.draw_polyline(&points, Color::rgba(52, 255, 148, 65), 3.6);
    ui.draw_polyline(&points, Color::rgb(96, 255, 168), 1.5);
}

/// The housing and the two dials in it.
fn meter_places(r: Rect) -> (Rect, Rect, Rect) {
    let margin = if r.h >= 80.0 { 6.0 } else { 3.0 };
    let width = (r.w - 18.0) * 0.5;
    let room = r.h - margin * 2.0;
    let height = if r.h >= 96.0 { (width * 0.92).max(48.0).min(room) } else { room };
    let y = r.y + (r.h - height) * 0.5;
    let left = Rect::new(r.x + 6.0, y, width, height);
    let housing = Rect::new(r.x, y - margin, r.w, height + margin * 2.0);
    (housing, left, Rect { x: left.right() + 6.0, ..left })
}

/// A backlit analog VU meter.
fn draw_meter(ui: &mut Ui, r: Rect, channel: &str, needle: Needle) {
    ui.panel(r, 6.0, Color::rgb(26, 26, 30), Color::rgba(255, 255, 255, 36));
    let is_tall = r.h >= 59.0;
    let face = r.inset(if is_tall { 3.5 } else { 2.0 });
    ui.panel(face, 4.0, Color::rgb(236, 211, 158), Color::rgba(74, 52, 24, 140));
    ui.push_clip(face.x + 1.0, face.y + 1.0, face.w - 2.0, face.h - 2.0);
    let (x, lamp) = (face.center().0, Color::rgb(255, 238, 192));
    let lamp_y = face.y + face.h * 0.58;
    ui.fill_radial_glow(x, lamp_y, face.w * 0.46, face.h * 0.62, lamp.with_alpha(0.65), lamp.with_alpha(0.0));

    // Low meters show only the top of a wide arc.
    let (pivot, radius) = if is_tall {
        let pivot = face.bottom() - 5.0;
        (pivot, (pivot - face.y - 16.0).min((face.w - 22.0) * 0.78))
    } else {
        (face.bottom() + face.h * 0.74, (face.h * 1.44).min(face.w * 0.62))
    };
    let place = |position: f32, distance: f32| {
        let (sin, cos) = (-FRAC_PI_2 + 1.32 * (position.clamp(0.0, 1.0) - 0.5)).sin_cos();
        (x + cos * distance, pivot + sin * distance)
    };
    let (ink, red, zero) = (Color::rgb(44, 32, 18), Color::rgb(208, 36, 30), 2.0 / 3.0);
    for (from, to, color, width) in [(0.0, zero, ink, 1.3), (zero, 1.0, red, 2.2)] {
        let arc: Vec<_> = (0..=12).map(|i| place(from + (to - from) * i as f32 / 12.0, radius)).collect();
        ui.draw_polyline(&arc, color, width);
    }
    for (i, position) in [0.0, 0.14, 0.28, 0.41, 0.54, zero, 0.78, 0.89, 1.0].into_iter().enumerate() {
        let is_major = !matches!(i, 1 | 3 | 6);
        let (from, to) = (place(position, radius - if is_major { 4.8 } else { 3.0 }), place(position, radius + 0.8));
        let color = if position >= zero { red } else { ink };
        ui.draw_line(from.0, from.1, to.0, to.1, color, if is_major { 1.4 } else { 0.9 });
    }

    let print = Color::rgb(52, 38, 22);
    let label = FontSpec::ui(9.5, 700);
    ui.draw_text(channel, face.x + 5.0, face.y + 2.5, 14.0, 12.0, label, print, TextAlign::Left, VAlign::Top);
    if is_tall {
        let badge = Rect::new(x - 14.0, pivot - radius * 0.56, 28.0, 14.0);
        ui.text("VU", badge, FontSpec::ui(10.5, 700), print.with_alpha(0.73), TextAlign::Center);
    }
    let (led_x, led_y) = (face.right() - 7.5, face.y + 7.0);
    let is_hot = needle.peak >= 0.85;
    if is_hot {
        ui.fill_radial_glow(led_x, led_y, 6.5, 6.5, Color::rgba(255, 48, 36, 175), Color::rgba(255, 48, 36, 0));
    }
    let led = if is_hot { Color::rgb(245, 42, 32) } else { Color::rgba(115, 42, 36, 115) };
    ui.fill_circle(led_x, led_y, 2.3, led);

    let from = place(needle.level, if is_tall { 2.0 } else { pivot - face.bottom() });
    let to = place(needle.level, radius + 2.5);
    ui.draw_line(from.0 + 1.0, from.1 + 1.0, to.0 + 1.0, to.1 + 1.0, Color::rgba(40, 26, 12, 70), 1.8);
    ui.draw_line(from.0, from.1, to.0, to.1, Color::rgb(26, 20, 14), 1.4);
    let (cap_y, cap) = if is_tall { (pivot, 6.0) } else { (face.bottom() + 1.0, 4.5) };
    ui.fill_circle(x, cap_y, cap, Color::rgb(30, 28, 28));
    ui.stroke_circle(x, cap_y, cap, Color::rgba(255, 255, 255, 45), 0.8);
    ui.pop_clip();
}
