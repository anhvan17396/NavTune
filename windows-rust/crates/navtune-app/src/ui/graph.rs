use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use navtune_core::audio::{AudioProcessor, ResponseTable};
use navtune_core::model::EQMode;
use uuid::Uuid;

use crate::state::{format_db, format_freq_short, format_hertz, snap, AppState};
use crate::ui::d2d::{D2dCanvas, FontSpec, TextAlign, VAlign};
use crate::ui::theme::{Color, Theme};
use crate::ui::widgets::{InputState, Rect, UiMemory};

const MIN_FREQ: f64 = 20.0;
const MAX_FREQ: f64 = 20000.0;
const RANGE_DB: f64 = 15.0;
const CURVE_POINTS: usize = 160;
const NODE_DRAG_BASE: u64 = 900_000;

fn response_table(sample_rate: f64) -> Vec<f64> {
    // Evaluate directly or via cached ResponseTable
    let _ = sample_rate;
    Vec::new()
}

fn eval_curve(sample_rate: f64, filters: &[navtune_core::audio::Biquad], preamp: f64) -> (Vec<f64>, Vec<f64>) {
    static TABLES: OnceLock<Mutex<HashMap<u32, ResponseTable>>> = OnceLock::new();
    let map = TABLES.get_or_init(|| Mutex::new(HashMap::new()));
    let sr = if sample_rate > 1000.0 { sample_rate } else { 48000.0 };
    let key = sr.round() as u32;
    let mut guard = map.lock().unwrap();
    let table = guard
        .entry(key)
        .or_insert_with(|| ResponseTable::new(sr, CURVE_POINTS, MIN_FREQ, MAX_FREQ));
    let freqs = table.frequencies.clone();
    let dbs = table.decibels(filters, preamp);
    (freqs, dbs)
}

#[inline]
fn freq_to_x(rect: Rect, f: f64) -> f32 {
    let ratio = (f / MIN_FREQ).log10() / (MAX_FREQ / MIN_FREQ).log10();
    rect.x + rect.w * ratio as f32
}

#[inline]
fn x_to_freq(rect: Rect, x: f32) -> f64 {
    let t = ((x - rect.x) / rect.w.max(1.0)).clamp(0.0, 1.0) as f64;
    MIN_FREQ * 10.0_f64.powf(t * (MAX_FREQ / MIN_FREQ).log10())
}

#[inline]
fn db_to_y(rect: Rect, db: f64) -> f32 {
    let mid = rect.y + rect.h * 0.5;
    mid - (db / RANGE_DB) as f32 * (rect.h * 0.5) * 0.88
}

#[inline]
fn y_to_db(rect: Rect, y: f32) -> f64 {
    let mid = rect.y + rect.h * 0.5;
    ((mid - y) / ((rect.h * 0.5) * 0.88)) as f64 * RANGE_DB
}

/// Renders the live spectrum + glowing EQ response curve + interactive hover readout + draggable parametric nodes.
pub fn draw_frequency_graph(
    c: &mut D2dCanvas<'_>,
    theme: &Theme,
    state: &mut AppState,
    input: &InputState,
    mem: &mut UiMemory,
    rect: Rect,
    show_grid: bool,
    show_nodes: bool,
    radius: f32,
) {
    let _ = response_table;
    if rect.w < 4.0 || rect.h < 4.0 {
        return;
    }

    // Background deep obsidian glass gradient + album-adaptive ambient aurora
    c.fill_rrect(rect.x, rect.y + 3.0, rect.w, rect.h, radius, Color::rgba(0, 0, 0, if theme.dark { 64 } else { 28 }));
    c.fill_grad_rrect(
        rect.x,
        rect.y,
        rect.w,
        rect.h,
        radius,
        (rect.x, rect.y),
        (rect.x, rect.bottom()),
        &[(0.0, theme.graph_top), (1.0, theme.graph_bottom)],
    );

    c.push_clip(rect.x + 1.0, rect.y + 1.0, rect.w - 2.0, rect.h - 2.0);
    if state.config.dynamic_background {
        let pal = state.smooth_palette;
        let b = state.smooth_bass;
        c.fill_radial_glow(
            rect.x + rect.w * 0.20,
            rect.y + rect.h * 0.18,
            rect.w * (0.34 + b * 0.08),
            rect.h * 0.85,
            pal[0].with_alpha(0.22 + b * 0.08),
            pal[0].with_alpha(0.0),
        );
        c.fill_radial_glow(
            rect.x + rect.w * 0.82,
            rect.y + rect.h * 0.82,
            rect.w * (0.36 + b * 0.08),
            rect.h * 0.85,
            pal[2].with_alpha(0.24 + b * 0.08),
            pal[2].with_alpha(0.0),
        );
    }

    // Grid
    if show_grid {
        let grid_col = Color::rgba(255, 255, 255, 16);
        let zero_col = Color::rgba(255, 255, 255, 42);
        let lbl_col = Color::rgba(255, 255, 255, 108);
        let lbl_font = FontSpec::ui(9.5, 600);

        for f in [50.0, 100.0, 200.0, 500.0, 1000.0, 2000.0, 5000.0, 10000.0] {
            let x = freq_to_x(rect, f).round() + 0.5;
            c.draw_line(x, rect.y, x, rect.bottom(), grid_col, 1.0);
            let txt = format_freq_short(f);
            c.draw_text(
                &txt,
                x - 20.0,
                rect.bottom() - 16.0,
                40.0,
                14.0,
                lbl_font,
                lbl_col,
                TextAlign::Center,
                VAlign::Center,
            );
        }
        for db in [-12.0, -6.0, 0.0, 6.0, 12.0] {
            let y = db_to_y(rect, db).round() + 0.5;
            c.draw_line(
                rect.x,
                y,
                rect.right(),
                y,
                if db == 0.0 { zero_col } else { grid_col },
                1.0,
            );
            let txt = if db == 0.0 {
                "0".to_string()
            } else {
                format!("{:+.0}", db)
            };
            c.draw_text(
                &txt,
                rect.x + 6.0,
                y - 13.0,
                28.0,
                12.0,
                lbl_font,
                lbl_col,
                TextAlign::Left,
                VAlign::Bottom,
            );
        }
    }

    // Live spectrum + peak hold
    if state.is_processing() {
        let (bands, peaks) = state.spectrum_bands();
        let n = bands.len();
        if n >= 2 {
            let mut pts = Vec::with_capacity(n);
            let mut peak_pts = Vec::with_capacity(n);
            for i in 0..n {
                let x = rect.x + rect.w * (i as f32 + 0.5) / n as f32;
                let y = rect.bottom() - rect.h * bands[i] * 0.90;
                let py = rect.bottom() - rect.h * peaks[i] * 0.90;
                pts.push((x, y));
                peak_pts.push((x, py));
            }
            c.fill_smooth_spectrum(&pts, rect.x, rect.right(), rect.bottom(), rect.y);
            c.draw_polyline(&peak_pts, Color::rgba(56, 224, 255, 90), 1.2);
        }
    }

    // EQ response curve
    let sr = if state.sample_rate > 1000.0 { state.sample_rate } else { 48000.0 };
    let filters = AudioProcessor::filters(&state.sound, sr);
    let (freqs, dbs) = eval_curve(sr, &filters, state.sound.preamp as f64);
    let curve_pts: Vec<(f32, f32)> = freqs
        .iter()
        .zip(dbs.iter())
        .map(|(&f, &db)| (freq_to_x(rect, f), db_to_y(rect, db.clamp(-RANGE_DB, RANGE_DB))))
        .collect();

    let zero_y = db_to_y(rect, 0.0);
    c.fill_area_under_curve(
        &curve_pts,
        zero_y,
        (rect.x, rect.y),
        (rect.x, rect.bottom()),
        &[
            (0.0, Color::rgba(6, 182, 212, 68)),
            (0.5, Color::rgba(99, 102, 241, 46)),
            (1.0, Color::rgba(168, 85, 247, 68)),
        ],
    );
    // Multi-layer silk neon bloom + vibrant gradient stroke
    let pal = state.smooth_palette;
    let c0 = if state.config.dynamic_background { pal[0].lerp(Color::WHITE, 0.35) } else { Color::rgb(56, 224, 255) };
    let c1 = if state.config.dynamic_background { pal[1].lerp(Color::WHITE, 0.42) } else { Color::rgb(174, 178, 255) };
    let c2 = if state.config.dynamic_background { pal[2].lerp(Color::WHITE, 0.38) } else { Color::rgb(216, 148, 255) };

    c.draw_polyline(&curve_pts, pal[1].with_alpha(0.20), 11.0);
    c.draw_polyline(&curve_pts, pal[0].with_alpha(0.36), 5.6);
    c.draw_grad_polyline(
        &curve_pts,
        (rect.x, zero_y),
        (rect.right(), zero_y),
        &[(0.0, c0), (0.5, c1), (1.0, c2)],
        2.4,
    );

    // Interactive parametric band dragging & rendering
    let mut dragged_band_info: Option<(f32, f32, String)> = None;
    if show_nodes && state.sound.mode == EQMode::Parametric && state.is_on() {
        let bands = state.sound.bands.clone();
        // Check active drag first
        let mut active_band_idx: Option<usize> = None;
        if let Some(drag_id) = mem.active_drag {
            if drag_id >= NODE_DRAG_BASE && drag_id < NODE_DRAG_BASE + 32 {
                let idx = (drag_id - NODE_DRAG_BASE) as usize;
                if idx < bands.len() {
                    active_band_idx = Some(idx);
                }
            }
        }

        // Hit-test nodes
        let mut hovered_idx: Option<usize> = None;
        if active_band_idx.is_none() && mem.active_drag.is_none() && rect.contains(input.mx, input.my) {
            let mut best_dist = 17.0f32;
            for (i, b) in bands.iter().enumerate() {
                let nx = freq_to_x(rect, b.frequency);
                let ny = db_to_y(rect, if b.kind.has_gain() { b.gain as f64 } else { 0.0 });
                let d = (input.mx - nx).hypot(input.my - ny);
                if d < best_dist {
                    best_dist = d;
                    hovered_idx = Some(i);
                }
            }
        }

        if let Some(i) = hovered_idx {
            mem.cursor_hand = true;
            let bid = bands[i].id;
            if input.double_clicked {
                state.selected_band_id = Some(bid);
                state.update_band(bid, |b| {
                    if b.kind.has_gain() {
                        b.gain = 0.0;
                    }
                });
                mem.active_drag = None;
            } else if input.left_pressed {
                state.selected_band_id = Some(bid);
                mem.active_drag = Some(NODE_DRAG_BASE + i as u64);
                active_band_idx = Some(i);
                state.dirty_ui = true;
            }
        }

        if let Some(idx) = active_band_idx {
            if input.left_down {
                mem.cursor_hand = true;
                let bid = bands[idx].id;
                let new_freq = x_to_freq(rect, input.mx).clamp(MIN_FREQ, MAX_FREQ).round();
                let new_gain = snap(y_to_db(rect, input.my) as f32, 0.5, -12.0, 12.0);
                state.update_band(bid, |b| {
                    b.frequency = new_freq;
                    if b.kind.has_gain() {
                        b.gain = new_gain;
                    }
                });
                let nx = freq_to_x(rect, new_freq);
                let ny = db_to_y(rect, if bands[idx].kind.has_gain() { new_gain as f64 } else { 0.0 });
                let readout = if bands[idx].kind.has_gain() {
                    format!("{} · {}", format_hertz(new_freq), format_db(new_gain))
                } else {
                    format_hertz(new_freq)
                };
                dragged_band_info = Some((nx, ny, readout));
            }
        }

        // Draw nodes (with updated positions)
        let selected_id: Option<Uuid> = state.selected_band_id.or_else(|| state.sound.bands.first().map(|b| b.id));
        for (i, b) in state.sound.bands.iter().enumerate() {
            let nx = freq_to_x(rect, b.frequency);
            let ny = db_to_y(rect, if b.kind.has_gain() { b.gain as f64 } else { 0.0 });
            let is_sel = Some(b.id) == selected_id;
            let is_hov = hovered_idx == Some(i) || active_band_idx == Some(i);
            let op = if b.enabled { 1.0 } else { 0.42 };

            c.fill_circle(
                nx,
                ny,
                if is_sel || is_hov { 18.0 } else { 15.0 },
                Color::BRAND_ACCENT.with_alpha((if is_sel { 0.45 } else { 0.22 }) * op),
            );
            if is_sel {
                c.fill_brand_circle(nx, ny, 12.0);
                c.stroke_circle(nx, ny, 12.0, Color::WHITE.with_alpha(0.95 * op), 1.8);
            } else {
                c.fill_circle(nx, ny, 11.0, Color::WHITE.with_alpha(0.95 * op));
                c.stroke_circle(nx, ny, 11.0, Color::BRAND_ACCENT.with_alpha(0.6 * op), 1.2);
            }
            let num = (i + 1).to_string();
            c.draw_text(
                &num,
                nx - 12.0,
                ny - 12.0,
                24.0,
                24.0,
                FontSpec::ui(11.0, 700),
                if is_sel {
                    Color::WHITE.with_alpha(op)
                } else {
                    Color::BRAND_INDIGO.with_alpha(op)
                },
                TextAlign::Center,
                VAlign::Center,
            );
        }
    }

    // Hover crosshair & live frequency / dB readout pill (when hovering graph with grid!)
    if show_grid && rect.contains(input.mx, input.my) && mem.open_dropdown.is_none() {
        if let Some((nx, ny, label)) = dragged_band_info {
            draw_graph_badge(c, rect, nx, ny - 26.0, &label);
        } else if mem.active_drag.is_none() {
            let hx = input.mx;
            let hf = x_to_freq(rect, hx);
            let hdb: f64 = filters.iter().map(|f| f.magnitude_db(hf, sr)).sum::<f64>() + state.sound.preamp as f64;
            let hy = db_to_y(rect, hdb.clamp(-RANGE_DB, RANGE_DB));
            c.draw_line(hx, rect.y, hx, rect.bottom(), Color::rgba(255, 255, 255, 36), 1.0);
            c.fill_circle(hx, hy, 4.0, Color::WHITE);
            c.stroke_circle(hx, hy, 4.0, Color::BRAND_CYAN, 1.5);
            let label = format!("{} · {}", format_hertz(hf), format_db(hdb as f32));
            draw_graph_badge(c, rect, hx, (hy - 22.0).max(rect.y + 18.0), &label);
        }
    }

    // Subtle real-time Soft-Knee Mastering Limiter indicator when protecting loud peaks
    let gr = state.gain_reduction_db();
    if show_grid && gr > 0.3 {
        let txt = format!("Limiter -{:.1} dB", gr);
        let (tw, _) = c.measure_text(&txt, FontSpec::ui(10.0, 600), 140.0);
        let bw = tw + 20.0;
        let bx = rect.right() - bw - 8.0;
        let by = rect.y + 8.0;
        c.fill_rrect(bx, by, bw, 19.0, 9.5, Color::rgba(14, 16, 28, 200));
        c.stroke_rrect(bx, by, bw, 19.0, 9.5, Color::BRAND_AMBER.with_alpha(0.55), 1.0);
        c.fill_circle(bx + 8.0, by + 9.5, 2.8, Color::BRAND_AMBER);
        c.draw_text(
            &txt,
            bx + 14.0,
            by,
            tw + 4.0,
            19.0,
            FontSpec::ui(10.0, 600),
            Color::rgb(253, 211, 120),
            TextAlign::Left,
            VAlign::Center,
        );
    }

    c.pop_clip();
    c.stroke_rrect(rect.x, rect.y, rect.w, rect.h, radius, Color::rgba(255, 255, 255, 24), 1.0);
}

fn draw_graph_badge(c: &mut D2dCanvas<'_>, bounds: Rect, cx: f32, cy: f32, text: &str) {
    let spec = FontSpec::ui(10.5, 600);
    let (tw, _) = c.measure_text(text, spec, 160.0);
    let bw = tw + 14.0;
    let bh = 20.0;
    let bx = (cx - bw * 0.5).clamp(bounds.x + 6.0, bounds.right() - bw - 6.0);
    let by = (cy - bh * 0.5).clamp(bounds.y + 6.0, bounds.bottom() - bh - 6.0);
    c.fill_rrect(bx, by, bw, bh, 6.0, Color::rgba(14, 18, 36, 224));
    c.stroke_rrect(bx, by, bw, bh, 6.0, Color::BRAND_ACCENT.with_alpha(0.65), 1.0);
    c.draw_text(
        text,
        bx,
        by,
        bw,
        bh,
        spec,
        Color::rgb(235, 240, 255),
        TextAlign::Center,
        VAlign::Center,
    );
}
