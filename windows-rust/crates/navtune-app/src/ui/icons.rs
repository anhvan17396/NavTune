use std::f32::consts::PI;

use windows::core::Interface;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_CLOSED,
    D2D1_FIGURE_END_OPEN,
};
use windows::Win32::Graphics::Direct2D::ID2D1Brush;
use windows_numerics::Vector2;

use crate::ui::d2d::D2dCanvas;
use crate::ui::theme::{Color, Glyphs};

#[inline]
fn v2(x: f32, y: f32) -> Vector2 {
    Vector2 { X: x, Y: y }
}

struct Pen<'a, 'b> {
    c: &'a D2dCanvas<'b>,
    ox: f32,
    oy: f32,
    s: f32,
    sw: f32,
    col: Color,
}

impl<'a, 'b> Pen<'a, 'b> {
    fn new(c: &'a D2dCanvas<'b>, x: f32, y: f32, w: f32, h: f32, size: f32, col: Color) -> Self {
        let icon_px = size.max(8.0);
        let ox = x + (w - icon_px) * 0.5;
        let oy = y + (h - icon_px) * 0.5;
        let s = icon_px / 24.0;
        let sw = (icon_px * 0.088).clamp(1.25, 2.25);
        Self { c, ox, oy, s, sw, col }
    }

    #[inline]
    fn p(&self, vx: f32, vy: f32) -> (f32, f32) {
        (self.ox + vx * self.s, self.oy + vy * self.s)
    }

    fn line(&self, x0: f32, y0: f32, x1: f32, y1: f32) {
        let a = self.p(x0, y0);
        let b = self.p(x1, y1);
        self.c.draw_line(a.0, a.1, b.0, b.1, self.col, self.sw);
    }

    fn line_w(&self, x0: f32, y0: f32, x1: f32, y1: f32, mul: f32) {
        let a = self.p(x0, y0);
        let b = self.p(x1, y1);
        self.c.draw_line(a.0, a.1, b.0, b.1, self.col, self.sw * mul);
    }

    fn circle(&self, cx: f32, cy: f32, r: f32) {
        let (px, py) = self.p(cx, cy);
        self.c.fill_circle(px, py, r * self.s, self.col);
    }

    fn stroke_circle(&self, cx: f32, cy: f32, r: f32) {
        let (px, py) = self.p(cx, cy);
        self.c.stroke_circle(px, py, r * self.s, self.col, self.sw);
    }

    fn rrect(&self, x: f32, y: f32, w: f32, h: f32, r: f32) {
        let (px, py) = self.p(x, y);
        self.c.fill_rrect(px, py, w * self.s, h * self.s, r * self.s, self.col);
    }

    fn stroke_rrect(&self, x: f32, y: f32, w: f32, h: f32, r: f32) {
        let (px, py) = self.p(x, y);
        self.c
            .stroke_rrect(px, py, w * self.s, h * self.s, r * self.s, self.col, self.sw);
    }

    fn polyline(&self, pts: &[(f32, f32)], closed: bool) {
        if pts.len() < 2 {
            return;
        }
        let Ok(geo) = (unsafe { self.c.shared.d2d.CreatePathGeometry() }) else {
            return;
        };
        let Ok(sink) = (unsafe { geo.Open() }) else { return };
        let Ok(solid) = (unsafe { self.c.rt.CreateSolidColorBrush(&self.col.to_d2d(), None) }) else {
            return;
        };
        let brush: ID2D1Brush = solid.cast().unwrap();
        let p0 = self.p(pts[0].0, pts[0].1);
        unsafe {
            sink.BeginFigure(v2(p0.0, p0.1), D2D1_FIGURE_BEGIN_HOLLOW);
            for &(vx, vy) in &pts[1..] {
                let q = self.p(vx, vy);
                sink.AddLine(v2(q.0, q.1));
            }
            sink.EndFigure(if closed {
                D2D1_FIGURE_END_CLOSED
            } else {
                D2D1_FIGURE_END_OPEN
            });
            let _ = sink.Close();
            self.c
                .rt
                .DrawGeometry(&geo, &brush, self.sw, Some(&self.c.shared.round_stroke));
        }
    }

    fn fill_poly(&self, pts: &[(f32, f32)]) {
        if pts.len() < 3 {
            return;
        }
        let Ok(geo) = (unsafe { self.c.shared.d2d.CreatePathGeometry() }) else {
            return;
        };
        let Ok(sink) = (unsafe { geo.Open() }) else { return };
        let Ok(solid) = (unsafe { self.c.rt.CreateSolidColorBrush(&self.col.to_d2d(), None) }) else {
            return;
        };
        let brush: ID2D1Brush = solid.cast().unwrap();
        let p0 = self.p(pts[0].0, pts[0].1);
        unsafe {
            sink.BeginFigure(v2(p0.0, p0.1), D2D1_FIGURE_BEGIN_FILLED);
            for &(vx, vy) in &pts[1..] {
                let q = self.p(vx, vy);
                sink.AddLine(v2(q.0, q.1));
            }
            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
            let _ = sink.Close();
            self.c.rt.FillGeometry(&geo, &brush, None);
        }
    }

    fn fill_and_stroke_poly(&self, pts: &[(f32, f32)], stroke_mul: f32) {
        if pts.len() < 3 {
            return;
        }
        let Ok(geo) = (unsafe { self.c.shared.d2d.CreatePathGeometry() }) else {
            return;
        };
        let Ok(sink) = (unsafe { geo.Open() }) else { return };
        let Ok(solid) = (unsafe { self.c.rt.CreateSolidColorBrush(&self.col.to_d2d(), None) }) else {
            return;
        };
        let brush: ID2D1Brush = solid.cast().unwrap();
        let p0 = self.p(pts[0].0, pts[0].1);
        unsafe {
            sink.BeginFigure(v2(p0.0, p0.1), D2D1_FIGURE_BEGIN_FILLED);
            for &(vx, vy) in &pts[1..] {
                let q = self.p(vx, vy);
                sink.AddLine(v2(q.0, q.1));
            }
            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
            let _ = sink.Close();
            self.c.rt.FillGeometry(&geo, &brush, None);
            if stroke_mul > 0.0 {
                self.c.rt.DrawGeometry(
                    &geo,
                    &brush,
                    self.sw * stroke_mul,
                    Some(&self.c.shared.round_stroke),
                );
            }
        }
    }

    fn arc(&self, cx: f32, cy: f32, rx: f32, ry: f32, deg_start: f32, deg_end: f32, steps: usize) {
        let mut pts = Vec::with_capacity(steps + 1);
        for i in 0..=steps {
            let t = i as f32 / steps as f32;
            let a = (deg_start + (deg_end - deg_start) * t) * PI / 180.0;
            pts.push((cx + rx * a.cos(), cy + ry * a.sin()));
        }
        self.polyline(&pts, false);
    }

    fn fill_sparkle(&self, cx: f32, cy: f32, r_outer: f32, r_inner: f32) {
        // Smooth 4-point star approximated with 16 points for silky curves
        let mut pts = Vec::with_capacity(16);
        for i in 0..16 {
            let a = (i as f32 / 16.0) * 2.0 * PI;
            let k = (a * 2.0).cos().abs();
            let rad = r_inner + (r_outer - r_inner) * k.powf(3.2);
            pts.push((cx + rad * a.cos(), cy + rad * a.sin()));
        }
        self.fill_poly(&pts);
    }
}

/// Renders a bespoke Lucide / SF-Symbols-grade pure-vector Direct2D icon.
/// Returns `true` if handled as vector art, `false` to fall back to font glyph rendering.
pub fn draw_vector_icon(
    c: &D2dCanvas<'_>,
    glyph: &str,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    size: f32,
    color: Color,
) -> bool {
    if color.a <= 0.002 {
        return true;
    }
    // Scale up icons subtly (~1.16x) because vector 24px bounds feel slightly tighter than font em-squares
    let p = Pen::new(c, x, y, w, h, size * 1.18, color);

    match glyph {
        // --- MEDIA TRANSPORT (Plump solid Apple-style filled icons!) ---
        Glyphs::PLAY => {
            // Optically centered solid play triangle with softly rounded corners
            p.fill_and_stroke_poly(&[(7.6, 5.2), (19.2, 12.0), (7.6, 18.8)], 0.9);
        }
        Glyphs::PAUSE => {
            p.rrect(5.8, 4.6, 4.6, 14.8, 2.0);
            p.rrect(13.6, 4.6, 4.6, 14.8, 2.0);
        }
        Glyphs::PREV => {
            p.rrect(5.0, 5.6, 2.6, 12.8, 1.3);
            p.fill_and_stroke_poly(&[(18.6, 6.0), (9.4, 12.0), (18.6, 18.0)], 0.75);
        }
        Glyphs::NEXT => {
            p.fill_and_stroke_poly(&[(5.4, 6.0), (14.6, 12.0), (5.4, 18.0)], 0.75);
            p.rrect(16.4, 5.6, 2.6, 12.8, 1.3);
        }

        // --- WINDOW / MINI-PLAYER CONTROLS ---
        Glyphs::CLOSE => {
            p.line_w(6.2, 6.2, 17.8, 17.8, 1.05);
            p.line_w(17.8, 6.2, 6.2, 17.8, 1.05);
        }
        Glyphs::EXPAND => {
            // Top-right arrow
            p.polyline(&[(13.5, 5.2), (18.8, 5.2), (18.8, 10.5)], false);
            p.line(18.5, 5.5, 13.4, 10.6);
            // Bottom-left arrow
            p.polyline(&[(10.5, 18.8), (5.2, 18.8), (5.2, 13.5)], false);
            p.line(5.5, 18.5, 10.6, 13.4);
        }
        Glyphs::MINI_PLAYER => {
            // Sleek Picture-in-Picture: rounded frame + glowing filled floating card in corner!
            p.stroke_rrect(2.8, 4.2, 18.4, 15.6, 3.2);
            p.rrect(10.8, 11.2, 8.0, 6.0, 1.8);
        }
        Glyphs::VIDEO => {
            // Crisp live video camera icon
            p.stroke_rrect(2.6, 6.0, 13.0, 12.0, 3.0);
            p.fill_and_stroke_poly(&[(16.2, 10.2), (21.2, 7.2), (21.2, 16.8), (16.2, 13.8)], 0.5);
        }
        Glyphs::VINYL => {
            // Crisp vinyl record disc with inner groove & center spindle
            p.stroke_circle(12.0, 12.0, 8.8);
            p.arc(12.0, 12.0, 5.6, 5.6, -55.0, 35.0, 8);
            p.arc(12.0, 12.0, 5.6, 5.6, 125.0, 215.0, 8);
            p.circle(12.0, 12.0, 2.3);
        }
        Glyphs::WARMTH => {
            // Analog tube / warm radiant sun waves
            p.circle(12.0, 12.6, 3.4);
            p.arc(12.0, 12.6, 7.2, 7.2, 200.0, 340.0, 14);
            p.line(12.0, 3.2, 12.0, 5.4);
            p.line(5.4, 6.0, 7.0, 7.6);
            p.line(18.6, 6.0, 17.0, 7.6);
            p.line(4.5, 18.6, 19.5, 18.6);
        }
        Glyphs::CROP => {
            // Clean crop/zoom frame corners
            p.polyline(&[(4.2, 9.2), (4.2, 4.2), (9.2, 4.2)], false);
            p.polyline(&[(14.8, 4.2), (19.8, 4.2), (19.8, 9.2)], false);
            p.polyline(&[(19.8, 14.8), (19.8, 19.8), (14.8, 19.8)], false);
            p.polyline(&[(9.2, 19.8), (4.2, 19.8), (4.2, 14.8)], false);
            p.rrect(8.6, 9.4, 6.8, 5.2, 1.2);
        }

        // --- SIDEBAR NAVIGATION ---
        Glyphs::EQUALIZER => {
            // 3 sleek studio faders with balanced knobs
            p.line(5.5, 4.0, 5.5, 20.0);
            p.line(12.0, 4.0, 12.0, 20.0);
            p.line(18.5, 4.0, 18.5, 20.0);
            p.circle(5.5, 9.2, 2.6);
            p.circle(12.0, 15.6, 2.6);
            p.circle(18.5, 10.8, 2.6);
        }
        Glyphs::EFFECTS => {
            // Twin luminous 4-point sparkles (also used for Clarity & Sparkles!)
            p.fill_sparkle(10.2, 12.4, 7.6, 1.9);
            p.fill_sparkle(18.4, 6.4, 3.8, 1.0);
            p.circle(18.4, 17.2, 1.35);
        }
        Glyphs::APPS => {
            // Modern bento grid (3 crisp rounded squares + 1 solid accented tile)
            p.stroke_rrect(3.6, 3.6, 7.0, 7.0, 2.2);
            p.rrect(13.4, 3.6, 7.0, 7.0, 2.2);
            p.stroke_rrect(3.6, 13.4, 7.0, 7.0, 2.2);
            p.stroke_rrect(13.4, 13.4, 7.0, 7.0, 2.2);
        }
        Glyphs::PRESETS => {
            // Sleek playlist bars + floating music note
            p.line(3.5, 6.5, 14.5, 6.5);
            p.line(3.5, 11.5, 12.5, 11.5);
            p.line(3.5, 16.5, 10.0, 16.5);
            p.line(17.5, 16.2, 17.5, 7.2);
            p.line(17.5, 7.2, 20.8, 8.6);
            p.circle(15.4, 16.8, 2.4);
        }
        Glyphs::DEVICES => {
            // Sculptural over-ear headphones
            p.arc(12.0, 12.8, 8.2, 8.4, 184.0, 356.0, 20);
            p.rrect(3.0, 12.6, 4.2, 6.8, 2.1);
            p.rrect(16.8, 12.6, 4.2, 6.8, 2.1);
        }
        Glyphs::SETTINGS => {
            // Precision minimal gear: crisp outer ring + 8 rounded teeth + inner hole
            p.stroke_circle(12.0, 12.0, 6.0);
            p.circle(12.0, 12.0, 2.1);
            for i in 0..8 {
                let a = (i as f32) * PI / 4.0;
                let x0 = 12.0 + 6.4 * a.cos();
                let y0 = 12.0 + 6.4 * a.sin();
                let x1 = 12.0 + 9.2 * a.cos();
                let y1 = 12.0 + 9.2 * a.sin();
                p.line_w(x0, y0, x1, y1, 1.35);
            }
        }

        // --- TOOLBAR & AUDIO EFFECTS ---
        Glyphs::COMPARE => {
            // Crisp A/B horizontal swap arrows
            p.line(4.5, 8.5, 19.2, 8.5);
            p.polyline(&[(15.5, 5.0), (19.5, 8.5), (15.5, 12.0)], false);
            p.line(19.5, 15.5, 4.8, 15.5);
            p.polyline(&[(8.5, 12.0), (4.5, 15.5), (8.5, 19.0)], false);
        }
        Glyphs::BASS => {
            // Subwoofer cone with deep bass ring
            p.stroke_rrect(4.2, 3.0, 15.6, 18.0, 3.2);
            p.circle(12.0, 7.2, 1.5);
            p.stroke_circle(12.0, 14.5, 3.9);
            p.circle(12.0, 14.5, 1.5);
        }
        Glyphs::SPACE => {
            // 3D Spatial Audio concentric waves + center orb
            p.circle(12.0, 12.0, 2.3);
            p.arc(12.0, 12.0, 5.8, 5.8, -50.0, 50.0, 10);
            p.arc(12.0, 12.0, 5.8, 5.8, 130.0, 230.0, 10);
            p.arc(12.0, 12.0, 9.2, 9.2, -55.0, 55.0, 12);
            p.arc(12.0, 12.0, 9.2, 9.2, 125.0, 235.0, 12);
        }
        Glyphs::DIAL => {
            // Studio rotary leveler gauge
            p.arc(12.0, 12.6, 8.2, 8.2, 138.0, 402.0, 22);
            p.circle(12.0, 12.6, 2.3);
            p.line_w(12.0, 12.6, 16.4, 8.0, 1.1);
        }
        Glyphs::VOLUME => {
            // Solid speaker + twin smooth sound arcs
            p.fill_and_stroke_poly(
                &[(3.6, 9.2), (7.6, 9.2), (12.4, 5.2), (12.4, 18.8), (7.6, 14.8), (3.6, 14.8)],
                0.65,
            );
            p.arc(13.2, 12.0, 4.0, 4.4, -46.0, 46.0, 10);
            p.arc(13.2, 12.0, 7.2, 7.8, -50.0, 50.0, 12);
        }
        Glyphs::MUTE => {
            p.fill_and_stroke_poly(
                &[(3.2, 9.2), (7.0, 9.2), (11.6, 5.2), (11.6, 18.8), (7.0, 14.8), (3.2, 14.8)],
                0.65,
            );
            p.line(15.2, 9.0, 20.6, 15.0);
            p.line(20.6, 9.0, 15.2, 15.0);
        }
        Glyphs::TIPS => {
            // Minimal glowing bulb
            p.arc(12.0, 9.8, 5.8, 5.8, 128.0, 412.0, 18);
            p.line(9.2, 14.8, 9.6, 17.4);
            p.line(14.8, 14.8, 14.4, 17.4);
            p.line(9.6, 17.4, 14.4, 17.4);
            p.line(10.2, 20.2, 13.8, 20.2);
        }
        Glyphs::RESET => {
            p.arc(12.0, 12.0, 7.4, 7.4, -55.0, 235.0, 22);
            p.polyline(&[(4.2, 6.2), (4.6, 10.8), (9.2, 10.2)], false);
        }
        Glyphs::SAVE => {
            p.stroke_rrect(4.2, 4.2, 15.6, 15.6, 2.8);
            p.rrect(8.0, 4.2, 7.4, 5.2, 1.0);
            p.stroke_rrect(7.6, 13.0, 8.8, 6.8, 1.2);
        }
        Glyphs::IMPORT => {
            p.line(12.0, 4.2, 12.0, 14.8);
            p.polyline(&[(7.8, 11.0), (12.0, 15.4), (16.2, 11.0)], false);
            p.polyline(&[(4.5, 15.6), (4.5, 19.2), (19.5, 19.2), (19.5, 15.6)], false);
        }
        Glyphs::EXPORT => {
            p.line(12.0, 15.2, 12.0, 4.6);
            p.polyline(&[(7.8, 8.4), (12.0, 4.0), (16.2, 8.4)], false);
            p.polyline(&[(4.5, 15.6), (4.5, 19.2), (19.5, 19.2), (19.5, 15.6)], false);
        }
        Glyphs::ADD => {
            p.line_w(12.0, 5.2, 12.0, 18.8, 1.15);
            p.line_w(5.2, 12.0, 18.8, 12.0, 1.15);
        }
        Glyphs::DELETE => {
            p.line(4.5, 6.8, 19.5, 6.8);
            p.polyline(&[(9.0, 6.8), (9.6, 4.2), (14.4, 4.2), (15.0, 6.8)], false);
            p.polyline(&[(6.4, 7.0), (7.4, 19.4), (16.6, 19.4), (17.6, 7.0)], false);
            p.line(10.2, 10.6, 10.5, 16.0);
            p.line(13.8, 10.6, 13.5, 16.0);
        }
        Glyphs::EDIT => {
            p.polyline(&[(15.8, 4.2), (19.8, 8.2), (9.0, 19.0), (4.5, 19.8), (5.3, 15.2)], true);
        }
        Glyphs::CHECK => {
            p.polyline(&[(4.8, 12.6), (9.8, 17.6), (19.4, 6.8)], false);
        }
        Glyphs::WARNING => {
            p.polyline(&[(12.0, 3.8), (20.6, 19.2), (3.4, 19.2)], true);
            p.line(12.0, 9.6, 12.0, 13.6);
            p.circle(12.0, 16.6, 1.15);
        }
        Glyphs::WAVE => {
            p.rrect(3.2, 9.5, 2.4, 5.0, 1.2);
            p.rrect(7.2, 5.6, 2.4, 12.8, 1.2);
            p.rrect(11.2, 3.6, 2.4, 16.8, 1.2);
            p.rrect(15.2, 6.8, 2.4, 10.4, 1.2);
            p.rrect(19.2, 9.8, 2.4, 4.4, 1.2);
        }
        Glyphs::SHIELD => {
            p.polyline(
                &[(12.0, 3.2), (19.2, 6.2), (19.2, 11.8), (16.4, 17.4), (12.0, 20.6), (7.6, 17.4), (4.8, 11.8), (4.8, 6.2)],
                true,
            );
            p.polyline(&[(8.8, 12.2), (11.1, 14.5), (15.6, 9.6)], false);
        }
        Glyphs::GLOBE => {
            p.stroke_circle(12.0, 12.0, 8.6);
            p.line(3.6, 12.0, 20.4, 12.0);
            p.arc(12.0, 12.0, 4.2, 8.6, -90.0, 90.0, 14);
            p.arc(12.0, 12.0, 4.2, 8.6, 90.0, 270.0, 14);
        }
        Glyphs::STAR_FILL => {
            draw_five_star(&p, true);
        }
        Glyphs::SPEAKERS => {
            p.stroke_rrect(5.2, 3.0, 13.6, 18.0, 2.8);
            p.circle(12.0, 7.6, 1.6);
            p.stroke_circle(12.0, 14.6, 3.6);
            p.circle(12.0, 14.6, 1.2);
        }
        Glyphs::DISPLAY => {
            p.stroke_rrect(3.0, 4.2, 18.0, 12.2, 2.4);
            p.line(12.0, 16.6, 12.0, 19.8);
            p.line(8.2, 19.8, 15.8, 19.8);
        }
        Glyphs::USB => {
            p.stroke_rrect(7.2, 9.2, 9.6, 8.6, 2.2);
            p.stroke_rrect(9.0, 4.2, 6.0, 5.0, 1.0);
            p.line(12.0, 17.8, 12.0, 20.8);
        }
        Glyphs::VIRTUAL_DEVICE => {
            p.stroke_circle(6.4, 12.0, 3.0);
            p.stroke_circle(17.6, 12.0, 3.0);
            p.line(9.6, 12.0, 14.4, 12.0);
            p.circle(6.4, 12.0, 1.1);
            p.circle(17.6, 12.0, 1.1);
        }
        Glyphs::MUSIC => {
            // Plump beamed double musical notes
            p.circle(7.4, 17.4, 2.9);
            p.circle(16.6, 15.8, 2.9);
            p.line_w(9.8, 17.0, 9.8, 6.6, 1.05);
            p.line_w(19.0, 15.4, 19.0, 5.0, 1.05);
            p.line_w(9.8, 6.6, 19.0, 5.0, 1.6);
        }
        Glyphs::CHEVRON_DOWN => {
            p.polyline(&[(6.2, 9.2), (12.0, 15.0), (17.8, 9.2)], false);
        }
        Glyphs::CHEVRON_LEFT => {
            p.polyline(&[(14.8, 6.2), (9.0, 12.0), (14.8, 17.8)], false);
        }
        Glyphs::CHEVRON_RIGHT => {
            p.polyline(&[(9.2, 6.2), (15.0, 12.0), (9.2, 17.8)], false);
        }

        // --- PRESET GENRE SYMBOLS ---
        "\u{E738}" => {
            // Flat / Original
            p.line_w(4.2, 12.0, 19.8, 12.0, 1.25);
            p.circle(12.0, 12.0, 2.2);
        }
        "\u{E720}" | "\u{EC71}" => {
            // Studio microphone (V-Pop, Vocal, Hip-Hop)
            p.rrect(9.0, 3.6, 6.0, 9.6, 3.0);
            p.arc(12.0, 11.4, 5.6, 5.4, 10.0, 170.0, 14);
            p.line(12.0, 16.8, 12.0, 20.2);
            p.line(8.8, 20.2, 15.2, 20.2);
        }
        "\u{E734}" => {
            draw_five_star(&p, false);
        }
        "\u{EC4F}" => {
            // Single sleek eighth note (Ballad / default)
            p.circle(9.2, 17.0, 3.0);
            p.line_w(11.6, 16.8, 11.6, 5.2, 1.1);
            p.polyline(&[(11.6, 5.4), (17.2, 7.6), (17.2, 10.8)], false);
        }
        "\u{EB51}" => {
            // Smooth filled heart (Bolero)
            let mut pts = Vec::with_capacity(28);
            for i in 0..28 {
                let t = (i as f32 / 28.0) * 2.0 * PI;
                let hx = 16.0 * t.sin().powi(3);
                let hy = -(13.0 * t.cos() - 5.0 * (2.0 * t).cos() - 2.0 * (3.0 * t).cos() - (4.0 * t).cos());
                pts.push((12.0 + hx * 0.48, 12.6 + hy * 0.48));
            }
            p.fill_poly(&pts);
        }
        "\u{ECAD}" => {
            // Flame (Metal)
            p.fill_poly(&[
                (12.4, 3.2),
                (15.6, 7.2),
                (18.0, 11.4),
                (18.0, 15.6),
                (15.4, 19.2),
                (12.0, 20.4),
                (8.6, 19.2),
                (6.0, 15.6),
                (6.4, 11.0),
                (8.8, 8.6),
                (9.2, 11.4),
                (11.0, 8.2),
            ]);
        }
        "\u{E945}" => {
            // Bolt (EDM)
            p.fill_poly(&[
                (13.8, 3.2),
                (6.2, 13.0),
                (11.4, 13.0),
                (10.2, 20.8),
                (17.8, 11.0),
                (12.6, 11.0),
            ]);
        }
        "\u{E726}" => {
            // Dance rhythm bars
            p.rrect(4.2, 11.0, 2.8, 8.6, 1.4);
            p.rrect(8.6, 6.2, 2.8, 13.4, 1.4);
            p.rrect(13.0, 9.2, 2.8, 10.4, 1.4);
            p.rrect(17.4, 4.6, 2.8, 15.0, 1.4);
        }
        "\u{EC46}" | "\u{E708}" => {
            // Crescent moon + sparkle (Lo-fi / Night)
            p.arc(11.6, 12.2, 7.2, 7.2, 42.0, 286.0, 18);
            p.arc(14.6, 9.8, 5.2, 5.2, 85.0, 235.0, 14);
            p.circle(17.8, 6.4, 1.4);
        }
        "\u{E825}" => {
            // Classical columns
            p.polyline(&[(4.0, 8.2), (12.0, 4.0), (20.0, 8.2)], true);
            p.line(6.4, 8.8, 6.4, 17.6);
            p.line(10.2, 8.8, 10.2, 17.6);
            p.line(13.8, 8.8, 13.8, 17.6);
            p.line(17.6, 8.8, 17.6, 17.6);
            p.line(4.0, 19.0, 20.0, 19.0);
        }
        "\u{EC0A}" => {
            // Acoustic leaf
            p.polyline(
                &[(5.6, 18.8), (6.0, 11.0), (11.2, 5.6), (19.2, 4.8), (18.4, 12.8), (13.0, 18.0)],
                true,
            );
            p.line(5.8, 18.6, 14.8, 9.4);
        }
        "\u{E965}" => {
            // Piano keys
            p.stroke_rrect(3.6, 5.2, 16.8, 13.6, 2.2);
            p.line(9.2, 5.6, 9.2, 18.4);
            p.line(14.8, 5.6, 14.8, 18.4);
            p.rrect(7.6, 5.4, 3.2, 7.6, 0.8);
            p.rrect(13.2, 5.4, 3.2, 7.6, 0.8);
        }
        "\u{E77B}" => {
            // Podcast / Speech waves
            p.circle(8.4, 9.0, 2.8);
            p.arc(8.4, 18.6, 4.8, 4.4, 195.0, 345.0, 12);
            p.arc(13.4, 10.0, 4.2, 4.2, -45.0, 45.0, 10);
            p.arc(13.4, 10.0, 7.4, 7.4, -48.0, 48.0, 12);
        }
        "\u{EDA8}" | "\u{E8F2}" => {
            // Crisp waveform
            p.polyline(
                &[(3.0, 12.0), (6.2, 12.0), (8.4, 6.2), (11.4, 17.8), (14.6, 7.6), (17.2, 14.6), (19.2, 12.0), (21.0, 12.0)],
                false,
            );
        }
        "\u{E8B2}" => {
            // Movie / Cinema frame
            p.stroke_rrect(3.4, 5.2, 17.2, 13.6, 2.4);
            p.line(7.4, 5.4, 7.4, 18.6);
            p.line(16.6, 5.4, 16.6, 18.6);
            p.line(3.6, 9.6, 7.4, 9.6);
            p.line(3.6, 14.4, 7.4, 14.4);
            p.line(16.6, 9.6, 20.4, 9.6);
            p.line(16.6, 14.4, 20.4, 14.4);
        }
        "\u{E7FC}" => {
            // Gamepad
            p.stroke_rrect(3.4, 7.2, 17.2, 10.2, 5.0);
            p.line(7.8, 10.2, 7.8, 14.4);
            p.line(5.8, 12.3, 9.8, 12.3);
            p.circle(15.2, 11.2, 1.15);
            p.circle(17.2, 13.2, 1.15);
        }

        _ => return false,
    }
    true
}

fn draw_five_star(p: &Pen<'_, '_>, filled: bool) {
    let mut pts = Vec::with_capacity(10);
    for i in 0..10 {
        let a = -PI * 0.5 + (i as f32) * PI / 5.0;
        let r = if i % 2 == 0 { 8.4 } else { 3.7 };
        pts.push((12.0 + r * a.cos(), 12.4 + r * a.sin()));
    }
    if filled {
        p.fill_and_stroke_poly(&pts, 0.5);
    } else {
        p.polyline(&pts, true);
    }
}
