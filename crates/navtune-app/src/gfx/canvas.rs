//! The drawing commands the interface is written with. Coordinates are points from the top left; shapes appear in the
//! order they are drawn.

use objc2_metal::MTLDevice;
use objc2::runtime::ProtocolObject;

use crate::gfx::atlas::Atlas;
use crate::gfx::gpu::{Gpu, Instance, PIXEL_FORMAT, PaintKind, ShapeKind, Shapes};
use crate::gfx::image::{Pixels, app_icon};
use crate::gfx::text::{MARGIN, Raster};
use crate::ui::icons::{Icon, draw_icon};
use crate::ui::theme::Color;

const PICTURE_ATLAS: usize = 1024;
/// Long curves are drawn in slices of this many segments, so each pixel only looks at the segments near it.
const SLICE: usize = 8;

pub type Point = (f32, f32);
pub type Stop = (f32, Color);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TextAlign {
    Left,
    Center,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum VAlign {
    Top,
    Center,
    Bottom,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FontSpec {
    pub size_tenth: u16,
    /// 400 regular, 500 medium, 600 semibold, 700 bold.
    pub weight: u16,
    pub wrap: bool,
}

impl FontSpec {
    pub fn ui(size: f32, weight: u16) -> Self {
        Self { size_tenth: (size * 10.0).round() as u16, weight, wrap: false }
    }

    pub fn ui_wrap(size: f32, weight: u16) -> Self {
        Self { wrap: true, ..Self::ui(size, weight) }
    }

    pub fn size(self) -> f32 {
        self.size_tenth as f32 / 10.0
    }
}

#[derive(Clone, Copy)]
enum Paint<'a> {
    Solid(Color),
    Linear { from: Point, to: Point, stops: &'a [Stop] },
    Radial { center: Point, radii: Point, stops: &'a [Stop] },
    Texture { kind: PaintKind, uv: [f32; 4], opacity: f32, angle: f32 },
}

#[derive(Clone, Copy)]
struct Clip {
    /// x0, y0, x1, y1
    bounds: [f32; 4],
    /// x, y, w, h and radius of the box with rounded corners, if any.
    rounded: ([f32; 4], f32),
}

pub struct Canvas<'a> {
    gpu: &'a mut Gpu,
    shapes: Shapes,
    scale: f32,
    clip: Clip,
    outer_clips: Vec<Clip>,
    background: Color,
}

impl<'a> Canvas<'a> {
    pub(super) fn new(gpu: &'a mut Gpu, shapes: Shapes, size: (f32, f32), scale: f32) -> Self {
        Self {
            gpu,
            shapes,
            scale,
            clip: Clip { bounds: [0.0, 0.0, size.0, size.1], rounded: ([0.0; 4], 0.0) },
            outer_clips: Vec::new(),
            background: Color::CLEAR,
        }
    }

    pub(super) fn finish(self) -> (Color, Shapes) {
        (self.background, self.shapes)
    }

    // MARK: - Adding shapes

    fn pixel(&self) -> f32 {
        1.0 / self.scale
    }

    fn is_visible(&self, [x0, y0, x1, y1]: [f32; 4]) -> bool {
        let clip = self.clip.bounds;
        x1 > clip[0] && y1 > clip[1] && x0 < clip[2] && y0 < clip[3]
    }

    fn add(&mut self, kind: ShapeKind, quad: [f32; 4], shape: [f32; 4], mut params: [f32; 4], paint: Paint<'_>) {
        if !self.is_visible(quad) {
            return;
        }
        let mut colors = [[0; 4]; 4];
        let mut stops = [u16::MAX; 4];
        let mut axis = [0.0; 4];
        let mut set_stops = |list: &[Stop]| {
            debug_assert!((1..=4).contains(&list.len()));
            for i in 0..4 {
                // The last color fills the unused places.
                if let Some(&(at, color)) = list.get(i).or(list.last()) {
                    colors[i] = premultiplied(color);
                    stops[i] = if i < list.len() { (at.clamp(0.0, 1.0) * 65535.0) as u16 } else { u16::MAX };
                }
            }
        };
        let paint_kind = match paint {
            Paint::Solid(color) => {
                colors[0] = premultiplied(color);
                PaintKind::Solid
            }
            Paint::Linear { from, to, stops } => {
                set_stops(stops);
                axis = [from.0, from.1, to.0, to.1];
                PaintKind::Linear
            }
            Paint::Radial { center, radii, stops } => {
                set_stops(stops);
                axis = [center.0, center.1, radii.0, radii.1];
                PaintKind::Radial
            }
            Paint::Texture { kind, uv, opacity, angle } => {
                colors[0] = premultiplied(Color::WHITE.with_alpha(opacity));
                axis = uv;
                params[2] = angle;
                kind
            }
        };
        let Clip { bounds, rounded: (clip, radius) } = self.clip;
        params[3] = radius;
        self.shapes.instances.push(Instance {
            quad: [
                quad[0].max(bounds[0]),
                quad[1].max(bounds[1]),
                quad[2].min(bounds[2]),
                quad[3].min(bounds[3]),
            ],
            clip,
            shape,
            params,
            axis,
            colors,
            stops,
            shape_kind: kind,
            paint_kind,
            count: 0,
            first: 0,
        });
    }

    fn rounded_box(&mut self, x: f32, y: f32, w: f32, h: f32, radius: f32, paint: Paint<'_>) {
        if w <= 0.0 || h <= 0.0 {
            return;
        }
        let m = self.pixel();
        self.add(
            ShapeKind::RoundedBox,
            [x - m, y - m, x + w + m, y + h + m],
            [x, y, w, h],
            [radius, 0.0, 0.0, 0.0],
            paint,
        );
    }

    fn segment(&mut self, from: Point, to: Point, width: f32, paint: Paint<'_>) {
        let reach = width * 0.5 + self.pixel();
        self.add(
            ShapeKind::Segment,
            [
                from.0.min(to.0) - reach,
                from.1.min(to.1) - reach,
                from.0.max(to.0) + reach,
                from.1.max(to.1) + reach,
            ],
            [from.0, from.1, to.0, to.1],
            [0.0, width, 0.0, 0.0],
            paint,
        );
    }

    /// Adds a shape made of points, covering the given range from left to right, or all of it.
    fn add_path(
        &mut self,
        kind: ShapeKind,
        path: &[Point],
        range: Option<(f32, f32)>,
        reach: f32,
        params: [f32; 4],
        paint: Paint<'_>,
    ) {
        let mut quad = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
        for &(x, y) in path {
            quad = [quad[0].min(x), quad[1].min(y), quad[2].max(x), quad[3].max(y)];
        }
        if kind == ShapeKind::Area {
            quad[1] = quad[1].min(params[0]);
            quad[3] = quad[3].max(params[0]);
        }
        quad = [quad[0] - reach, quad[1] - reach, quad[2] + reach, quad[3] + reach];
        if let Some((left, right)) = range {
            quad[0] = left;
            quad[2] = right;
        }
        let before = self.shapes.instances.len();
        self.add(kind, quad, [0.0; 4], params, paint);
        if let Some(instance) = self.shapes.instances.get_mut(before) {
            instance.first = self.shapes.points.len() as u32;
            instance.count = path.len() as u16;
            self.shapes.points.extend(path.iter().map(|&(x, y)| [x, y]));
        }
    }

    /// Splits a curve that runs from left to right into slices. Each slice also gets the neighbouring segments that
    /// reach into it, so nothing shows where slices meet.
    fn add_curve(&mut self, kind: ShapeKind, path: &[Point], reach: f32, params: [f32; 4], paint: Paint<'_>) {
        let last = path.len() - 1;
        for start in (0..last).step_by(SLICE) {
            let end = (start + SLICE).min(last);
            let left = if start == 0 { path[0].0 - reach } else { path[start].0 };
            let right = if end == last { path[last].0 + reach } else { path[end].0 };
            let (mut from, mut to) = (start, end);
            while from > 0 && path[from].0 > left - reach {
                from -= 1;
            }
            while to < last && path[to].0 < right + reach {
                to += 1;
            }
            self.add_path(kind, &path[from..=to], Some((left, right)), reach, params, paint);
        }
    }

    fn stroke_path(&mut self, path: &[Point], width: f32, paint: Paint<'_>) {
        if path.len() < 2 {
            return;
        }
        let reach = width * 0.5 + self.pixel();
        let params = [0.0, width, 0.0, 0.0];
        if path.len() > SLICE + 1 && path.windows(2).all(|p| p[0].0 < p[1].0) {
            self.add_curve(ShapeKind::Polyline, path, reach, params, paint);
        } else {
            self.add_path(ShapeKind::Polyline, path, None, reach, params, paint);
        }
    }

    // MARK: - Areas and clipping

    /// Replaces everything drawn so far with one color.
    pub fn clear(&mut self, color: Color) {
        self.shapes.instances.clear();
        self.shapes.points.clear();
        self.background = color;
    }

    pub fn push_clip(&mut self, x: f32, y: f32, w: f32, h: f32) {
        self.outer_clips.push(self.clip);
        let [x0, y0, x1, y1] = self.clip.bounds;
        self.clip.bounds = [x0.max(x), y0.max(y), x1.min(x + w), y1.min(y + h)];
    }

    /// Like `push_clip`, but with round corners. Only the innermost of these is rounded.
    pub fn push_rounded_clip(&mut self, x: f32, y: f32, w: f32, h: f32, radius: f32) {
        self.push_clip(x, y, w, h);
        self.clip.rounded = ([x, y, w, h], radius);
    }

    pub fn pop_clip(&mut self) {
        if let Some(clip) = self.outer_clips.pop() {
            self.clip = clip;
        }
    }

    pub fn fill_rect(&mut self, x: f32, y: f32, w: f32, h: f32, color: Color) {
        if color.a <= 0.0 || w <= 0.0 || h <= 0.0 {
            return;
        }
        let m = self.pixel();
        self.add(
            ShapeKind::Rectangle,
            [x - m, y - m, x + w + m, y + h + m],
            [x, y, w, h],
            [0.0; 4],
            Paint::Solid(color),
        );
    }

    pub fn fill_rrect(&mut self, x: f32, y: f32, w: f32, h: f32, radius: f32, color: Color) {
        if color.a > 0.0 {
            self.rounded_box(x, y, w, h, radius, Paint::Solid(color));
        }
    }

    /// A shadow in the shape of a box, fading out over `blur` on both sides of its outline.
    #[allow(clippy::too_many_arguments)]
    pub fn fill_shadow(&mut self, x: f32, y: f32, w: f32, h: f32, radius: f32, blur: f32, color: Color) {
        self.add(
            ShapeKind::RoundedBox,
            [x - blur, y - blur, x + w + blur, y + h + blur],
            [x, y, w, h],
            [radius, blur, 0.0, 0.0],
            Paint::Solid(color),
        );
    }

    /// The line lies inside the given rectangle.
    #[allow(clippy::too_many_arguments)]
    pub fn stroke_rrect(&mut self, x: f32, y: f32, w: f32, h: f32, radius: f32, color: Color, width: f32) {
        if color.a <= 0.0 || w <= width || h <= width {
            return;
        }
        let (m, half) = (self.pixel(), width * 0.5);
        self.add(
            ShapeKind::RoundedOutline,
            [x - m, y - m, x + w + m, y + h + m],
            [x + half, y + half, w - width, h - width],
            [radius, width, 0.0, 0.0],
            Paint::Solid(color),
        );
    }

    #[allow(clippy::too_many_arguments)]
    pub fn fill_grad_rrect(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        radius: f32,
        from: Point,
        to: Point,
        stops: &[Stop],
    ) {
        self.rounded_box(x, y, w, h, radius, Paint::Linear { from, to, stops });
    }

    pub fn fill_brand_rrect(&mut self, x: f32, y: f32, w: f32, h: f32, radius: f32) {
        self.fill_grad_rrect(x, y, w, h, radius, (x, y), (x + w, y + h), &Color::BRAND_GRADIENT);
    }

    // MARK: - Circles and lines

    pub fn fill_circle(&mut self, cx: f32, cy: f32, r: f32, color: Color) {
        self.fill_rrect(cx - r, cy - r, r * 2.0, r * 2.0, r, color);
    }

    pub fn fill_brand_circle(&mut self, cx: f32, cy: f32, r: f32) {
        self.fill_brand_rrect(cx - r, cy - r, r * 2.0, r * 2.0, r);
    }

    /// The line runs along the circle, half inside and half outside.
    pub fn stroke_circle(&mut self, cx: f32, cy: f32, r: f32, color: Color, width: f32) {
        let outer = r + width * 0.5;
        self.stroke_rrect(cx - outer, cy - outer, outer * 2.0, outer * 2.0, r, color, width);
    }

    /// Lines have round ends.
    pub fn draw_line(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, color: Color, width: f32) {
        if color.a > 0.0 {
            self.segment((x0, y0), (x1, y1), width, Paint::Solid(color));
        }
    }

    pub fn draw_grad_line(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, stops: &[Stop], width: f32) {
        let (from, to) = ((x0, y0), (x1, y1));
        self.segment(from, to, width, Paint::Linear { from, to, stops });
    }

    // MARK: - Paths

    pub fn draw_polyline(&mut self, path: &[Point], color: Color, width: f32) {
        if color.a > 0.0 {
            self.stroke_path(path, width, Paint::Solid(color));
        }
    }

    pub fn draw_grad_polyline(&mut self, path: &[Point], from: Point, to: Point, stops: &[Stop], width: f32) {
        self.stroke_path(path, width, Paint::Linear { from, to, stops });
    }

    /// Fills a closed outline, thickened by `grow` on all sides with rounded corners.
    pub fn fill_polygon(&mut self, corners: &[Point], grow: f32, color: Color) {
        if corners.len() >= 3 && color.a > 0.0 {
            let reach = grow + self.pixel();
            self.add_path(ShapeKind::Polygon, corners, None, reach, [grow, 0.0, 0.0, 0.0], Paint::Solid(color));
        }
    }

    /// Fills between a curve running from left to right and a horizontal line.
    pub fn fill_area_under_curve(
        &mut self,
        path: &[Point],
        baseline_y: f32,
        from: Point,
        to: Point,
        stops: &[Stop],
    ) {
        if path.len() >= 2 {
            let reach = self.pixel();
            self.add_curve(
                ShapeKind::Area,
                path,
                reach,
                [baseline_y, 0.0, 0.0, 0.0],
                Paint::Linear { from, to, stops },
            );
        }
    }

    /// The live spectrum: a soft hill through the middles of the given points.
    pub fn fill_smooth_spectrum(&mut self, points: &[Point], left: f32, right: f32, bottom: f32, top: f32) {
        let (Some(&first), Some(&last)) = (points.first(), points.last()) else { return };
        const STEPS: usize = 5;
        let mut path = Vec::with_capacity(points.len() * STEPS + 4);
        path.push((left, bottom));
        path.push(first);
        for pair in points.windows(2) {
            let ((x0, y0), (x1, y1)) = (pair[0], pair[1]);
            let end = ((x0 + x1) * 0.5, (y0 + y1) * 0.5);
            let start = path[path.len() - 1];
            let reach = end.0 - x0;
            let (a, b) = ((x0 + reach * 0.66, y0), (end.0 - reach * 0.33, end.1));
            for step in 1..=STEPS {
                let t = step as f32 / STEPS as f32;
                let u = 1.0 - t;
                let mix = |p0: f32, p1: f32, p2: f32, p3: f32| {
                    u * u * u * p0 + 3.0 * u * u * t * p1 + 3.0 * u * t * t * p2 + t * t * t * p3
                };
                path.push((mix(start.0, a.0, b.0, end.0), mix(start.1, a.1, b.1, end.1)));
            }
        }
        path.push(last);
        path.push((right, bottom));
        self.fill_area_under_curve(
            &path,
            bottom,
            (left, top),
            (left, bottom),
            &[
                (0.0, Color::rgba(34, 211, 238, 145)),
                (0.55, Color::rgba(99, 102, 241, 88)),
                (1.0, Color::rgba(168, 85, 247, 18)),
            ],
        );
    }

    pub fn fill_radial_glow(&mut self, cx: f32, cy: f32, rx: f32, ry: f32, inner: Color, outer: Color) {
        if inner.a <= 0.002 || rx <= 1.0 || ry <= 1.0 {
            return;
        }
        let stops = [(0.0, inner), (0.45, inner.with_alpha(inner.a * 0.48)), (1.0, outer)];
        self.add(
            ShapeKind::Rectangle,
            [cx - rx, cy - ry, cx + rx, cy + ry],
            [cx - rx, cy - ry, rx * 2.0, ry * 2.0],
            [0.0; 4],
            Paint::Radial { center: (cx, cy), radii: (rx, ry), stops: &stops },
        );
    }

    // MARK: - Text and icons

    /// Size of the text on one line, or wrapped to `max_width` if the font spec says so.
    pub fn measure_text(&mut self, text: &str, spec: FontSpec, max_width: f32) -> (f32, f32) {
        self.gpu.text.measure(text, spec, max_width)
    }

    /// Text that is too long ends in "…"; wrapped text is cut at the bottom of the box.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_text(
        &mut self,
        text: &str,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        spec: FontSpec,
        color: Color,
        h_align: TextAlign,
        v_align: VAlign,
    ) {
        if text.is_empty() || w <= 0.5 || h <= 0.5 || color.a <= 0.0 || !self.is_visible([x, y, x + w, y + h]) {
            return;
        }
        let Gpu { text: cache, glyphs, pictures, .. } = &mut *self.gpu;
        let device = glyphs.device();
        let image = cache.image(text, spec, w, h_align, self.scale, color, |raster| match raster {
            Raster::Mask { width, height, alpha } => {
                glyphs.insert(width, height, &alpha).map(|(x, y)| [x as f32, y as f32, 0.0, 0.0])
            }
            Raster::Picture(pixels) => insert_picture(&device, pictures, &pixels),
        });
        let Some(image) = image else { return };

        let left = match h_align {
            TextAlign::Left => x,
            TextAlign::Center => x + (w - image.size.0) * 0.5,
            TextAlign::Right => x + w - image.size.0,
        };
        let top = match v_align {
            VAlign::Top => y,
            VAlign::Center => y + (h - image.size.1) * 0.5,
            VAlign::Bottom => y + h - image.size.1,
        };
        // Whole pixels, because the image was drawn for them.
        let snap = |v: f32| (v * self.scale).round() / self.scale;
        let (left, top) = (snap(left - MARGIN), snap(top - MARGIN));
        let (width, height) = (image.pixels.0 / self.scale, image.pixels.1 / self.scale);
        let cut = image.size.1 > h + MARGIN;
        if cut {
            self.push_clip(x - MARGIN, y, w + MARGIN * 2.0, h);
        }
        let quad = [left, top, left + width, top + height];
        let shape = [left, top, width, height];
        if image.is_picture {
            let paint =
                Paint::Texture { kind: PaintKind::Picture, uv: image.place, opacity: color.a, angle: 0.0 };
            self.add(ShapeKind::Rectangle, quad, shape, [0.0; 4], paint);
        } else {
            let before = self.shapes.instances.len();
            self.add(ShapeKind::Glyphs, quad, shape, [0.0; 4], Paint::Solid(color));
            if let Some(instance) = self.shapes.instances.get_mut(before) {
                instance.axis = image.place;
            }
        }
        if cut {
            self.pop_clip();
        }
    }

    /// One of NavTune's own line icons, centered in the box.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_glyph(&mut self, icon: Icon, x: f32, y: f32, w: f32, h: f32, size: f32, color: Color) {
        if self.is_visible([x, y, x + w, y + h]) {
            draw_icon(self, icon, x, y, w, h, size, color);
        }
    }

    /// Returns false if the app has no icon to show.
    pub fn draw_app_icon(&mut self, path: Option<&str>, x: f32, y: f32, size: f32, opacity: f32) -> bool {
        let Some(path) = path else { return false };
        let side = (size * self.scale).round().max(1.0);
        let key = (path.to_string(), side as u32);
        let place = match self.gpu.icons.get(&key) {
            Some(known) => *known,
            None => {
                let device = self.gpu.glyphs.device();
                let place = app_icon(path, side as usize)
                    .and_then(|pixels| insert_picture(&device, &mut self.gpu.pictures, &pixels));
                self.gpu.icons.insert(key, place);
                place
            }
        };
        let Some(uv) = place else { return false };
        let (x, y) = ((x * self.scale).round() / self.scale, (y * self.scale).round() / self.scale);
        let size = side / self.scale;
        let paint = Paint::Texture { kind: PaintKind::Picture, uv, opacity, angle: 0.0 };
        self.add(ShapeKind::Rectangle, [x, y, x + size, y + size], [x, y, size, size], [0.0; 4], paint);
        true
    }

    // MARK: - Cards and the logo

    /// A frosted card with a soft shadow, a thin border and a light edge at the top.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_glass_card(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        radius: f32,
        fill: Color,
        border: Color,
        dark: bool,
    ) {
        let (shadow, sheen) = if dark {
            (Color::rgba(0, 0, 0, 56), Color::rgba(255, 255, 255, 36))
        } else {
            (Color::rgba(15, 23, 42, 18), Color::rgba(255, 255, 255, 210))
        };
        self.fill_rrect(x, y + 3.0, w, h, radius, shadow);
        self.fill_rrect(x, y, w, h, radius, fill);
        self.stroke_rrect(x, y, w, h, radius, border, 1.0);
        if w > radius * 2.0 + 16.0 {
            let none = sheen.with_alpha(0.0);
            self.draw_grad_line(
                x + radius,
                y + 1.0,
                x + w - radius,
                y + 1.0,
                &[(0.0, none), (0.28, sheen), (0.72, sheen), (1.0, none)],
                1.0,
            );
        }
    }

    pub fn draw_brand_icon(&mut self, x: f32, y: f32, size: f32, enabled: bool) {
        if enabled {
            let glow = Color::rgba(124, 58, 237, 88);
            self.fill_radial_glow(
                x + size * 0.5,
                y + size * 0.62,
                size * 0.62,
                size * 0.55,
                glow,
                glow.with_alpha(0.0),
            );
        }
        self.draw_logo(x, y, size, size * 0.255, enabled);
    }

    /// The logo without the glow around it.
    pub fn draw_logo(&mut self, x: f32, y: f32, size: f32, radius: f32, enabled: bool) {
        if enabled {
            self.fill_grad_rrect(
                x,
                y,
                size,
                size,
                radius,
                (x + size * 0.08, y),
                (x + size * 0.92, y + size),
                &[
                    (0.0, Color::rgb(6, 214, 240)),
                    (0.42, Color::rgb(79, 70, 229)),
                    (0.78, Color::rgb(168, 52, 235)),
                    (1.0, Color::rgb(236, 72, 153)),
                ],
            );
            // Light falling on the top left.
            self.fill_grad_rrect(
                x,
                y,
                size,
                size,
                radius,
                (x + size * 0.10, y),
                (x + size * 0.68, y + size * 0.62),
                &[
                    (0.0, Color::rgba(255, 255, 255, 84)),
                    (0.45, Color::rgba(255, 255, 255, 22)),
                    (1.0, Color::rgba(255, 255, 255, 0)),
                ],
            );
        } else {
            self.fill_grad_rrect(
                x,
                y,
                size,
                size,
                radius,
                (x, y),
                (x + size, y + size),
                &[(0.0, Color::rgb(122, 128, 146)), (1.0, Color::rgb(68, 72, 86))],
            );
        }
        let rim = Color::rgba(255, 255, 255, if enabled { 72 } else { 36 });
        self.stroke_rrect(x, y, size, size, radius, rim, 1.0);

        let small = size < 38.0;
        let (bars, bar_w, gap): (&[f32], f32, f32) = if small {
            (&[0.36, 0.66, 0.44], size * 0.145, size * 0.105)
        } else {
            (&[0.26, 0.54, 0.72, 0.48, 0.30], size * 0.098, size * 0.068)
        };
        let total = bars.len() as f32 * (bar_w + gap) - gap;
        let left = x + (size - total) * 0.5;
        let middle = y + size * 0.51;
        for (i, ratio) in bars.iter().enumerate() {
            let height = size * ratio;
            let (bx, by) = (left + i as f32 * (bar_w + gap), middle - height * 0.5);
            self.fill_rrect(bx, by + size * 0.025, bar_w, height, bar_w * 0.5, Color::rgba(12, 10, 42, 64));
            self.fill_grad_rrect(
                bx,
                by,
                bar_w,
                height,
                bar_w * 0.5,
                (bx, by),
                (bx, by + height),
                &[(0.0, Color::WHITE), (1.0, Color::rgb(220, 240, 255))],
            );
        }
    }

    // MARK: - Album art

    /// Decodes the cover when `revision` changes and returns its main colors.
    pub fn sync_album_art(&mut self, revision: u64, file: Option<&[u8]>) -> Option<[Color; 3]> {
        self.gpu.sync_album_art(revision, file)
    }

    pub fn has_cover(&self) -> bool {
        self.gpu.art.cover.is_some()
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_texture(
        &mut self,
        kind: PaintKind,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        radius: f32,
        uv: [f32; 4],
        opacity: f32,
        angle: f32,
    ) {
        if w > 1.0 && h > 1.0 && opacity > 0.002 {
            self.rounded_box(x, y, w, h, radius, Paint::Texture { kind, uv, opacity, angle });
        }
    }

    /// The cover, cropped to fill the box.
    pub fn draw_cover(&mut self, x: f32, y: f32, w: f32, h: f32, radius: f32, opacity: f32) {
        if self.has_cover() {
            self.draw_texture(PaintKind::Cover, x, y, w, h, radius, fill_crop(1.0, w / h), opacity, 0.0);
        }
    }

    /// Size in pixels of the live video's frames.
    pub fn video_size(&self) -> Option<(f32, f32)> {
        self.gpu.video_size()
    }

    /// The live video of the mini player. `crop` is the part of the frame to show, from 0 to 1.
    pub fn draw_video(&mut self, x: f32, y: f32, w: f32, h: f32, radius: f32, crop: [f32; 4]) {
        if self.video_size().is_some() {
            self.draw_texture(PaintKind::Video, x, y, w, h, radius, crop, 1.0, 0.0);
        }
    }

    /// The blurred cover with three glows in its colors that breathe with the bass.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_ambient_backdrop(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        radius: f32,
        palette: [Color; 3],
        bass: f32,
        dark: bool,
        intensity: f32,
    ) {
        if w <= 2.0 || h <= 2.0 || intensity <= 0.01 {
            return;
        }
        let b = bass.clamp(0.0, 1.0);
        self.push_clip(x, y, w, h);
        if self.gpu.art.backdrop.is_some() {
            let zoom = 1.08 + b * 0.06;
            let (zw, zh) = (w * zoom, h * zoom);
            let opacity = (if dark { 0.38 } else { 0.18 }) * intensity + b * 0.06 * intensity;
            self.draw_texture(
                PaintKind::Backdrop,
                x - (zw - w) * 0.5,
                y - (zh - h) * 0.5,
                zw,
                zh,
                radius,
                fill_crop(1.0, zw / zh),
                opacity.min(0.54),
                0.0,
            );
        }

        let glow = (if dark { 0.42 } else { 0.22 }) * intensity;
        let side = w.max(h);
        // Where, how wide, how flat, how strong, and in which color.
        let orbs = [
            ((0.16, 0.12), 0.56 * (1.0 + b * 0.20), 0.82, (glow + b * 0.14 * intensity).min(0.62), palette[0]),
            ((0.88, 0.86), 0.52 * (1.0 + b * 0.16), 0.82, (glow * 0.98 + b * 0.12 * intensity).min(0.60), palette[2]),
            ((0.60, 0.26), 0.40 * (1.0 + b * 0.24), 0.78, (glow * 0.68 + b * 0.10 * intensity).min(0.45), palette[1]),
        ];
        for ((at_x, at_y), radius, flat, alpha, color) in orbs {
            let r = side * radius;
            self.fill_radial_glow(
                x + w * at_x,
                y + h * at_y,
                r,
                r * flat,
                color.with_alpha(alpha),
                color.with_alpha(0.0),
            );
        }
        self.pop_clip();
    }

    /// The cover as a tile, or a colored tile with an icon when there is none.
    pub fn draw_album_cover_tile(
        &mut self,
        x: f32,
        y: f32,
        size: f32,
        radius: f32,
        palette: [Color; 3],
        fallback: Icon,
    ) {
        if self.has_cover() {
            self.draw_cover(x, y, size, size, radius, 1.0);
            self.stroke_rrect(x, y, size, size, radius, Color::rgba(255, 255, 255, 36), 1.0);
        } else {
            self.fill_grad_rrect(
                x,
                y,
                size,
                size,
                radius,
                (x, y),
                (x + size, y + size),
                &[(0.0, palette[0]), (0.55, palette[1]), (1.0, palette[2])],
            );
            self.draw_glyph(fallback, x, y, size, size, size * 0.44, Color::WHITE);
        }
    }

    /// A record with the cover as its label. The arm rests on it while music plays (`tonearm` 1) and lifts when paused.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_spinning_vinyl_disc(
        &mut self,
        cx: f32,
        cy: f32,
        outer_r: f32,
        angle: f32,
        tonearm: f32,
        bass: f32,
        palette: [Color; 3],
        dark: bool,
    ) {
        let white = |alpha: u8| Color::rgba(255, 255, 255, alpha);
        let b = bass.clamp(0.0, 1.0);
        let r = outer_r + b * 1.3;

        // Glow and shadow.
        self.fill_radial_glow(
            cx,
            cy + 2.0,
            r * 1.48 + b * 8.0,
            r * 1.42 + b * 8.0,
            palette[0].with_alpha(if dark { 0.44 } else { 0.26 }),
            palette[0].with_alpha(0.0),
        );
        self.fill_circle(cx, cy + 3.2, r, Color::rgba(0, 0, 0, if dark { 118 } else { 48 }));

        // Disc and grooves.
        self.fill_circle(cx, cy, r, Color::rgb(16, 18, 26));
        self.stroke_circle(cx, cy, r * 0.94, white(24), 0.75);
        self.stroke_circle(cx, cy, r * 0.87, white(16), 0.75);
        self.stroke_circle(cx, cy, r - 0.5, white(if dark { 54 } else { 115 }), 1.0);

        // Label.
        let art_r = r * 0.78;
        if self.has_cover() {
            self.draw_texture(
                PaintKind::Cover,
                cx - art_r,
                cy - art_r,
                art_r * 2.0,
                art_r * 2.0,
                art_r,
                [0.0, 0.0, 1.0, 1.0],
                1.0,
                angle,
            );
        } else {
            let (dx, dy) = (art_r * angle.cos(), art_r * angle.sin());
            self.fill_grad_rrect(
                cx - art_r,
                cy - art_r,
                art_r * 2.0,
                art_r * 2.0,
                art_r,
                (cx - dx, cy - dy),
                (cx + dx, cy + dy),
                &[(0.0, palette[0]), (0.5, palette[1]), (1.0, palette[2])],
            );
            self.draw_glyph(
                Icon::Music,
                cx - art_r * 0.5,
                cy - art_r * 0.5,
                art_r,
                art_r,
                art_r * 0.62,
                Color::WHITE.with_alpha(0.92),
            );
        }

        // The rim, and a gloss that doesn't turn with the disc.
        self.stroke_circle(cx, cy, art_r, white(42), 0.9);
        self.fill_radial_glow(cx - r * 0.32, cy - r * 0.36, r * 0.72, r * 0.54, white(68), white(0));

        // Spindle.
        let (ring_r, hole_r) = ((r * 0.21).max(5.5), (r * 0.11).max(3.0));
        self.fill_circle(cx, cy, ring_r, Color::rgba(16, 18, 26, 200));
        self.stroke_circle(cx, cy, ring_r, white(88), 1.0);
        self.fill_circle(cx, cy, hole_r, Color::rgb(235, 240, 250));

        // Arm.
        let (pivot_x, pivot_y) = (cx + outer_r * 0.88, cy - outer_r * 0.80);
        let t = tonearm.clamp(0.0, 1.0);
        let turn = 1.92 - t * 0.34;
        let length = outer_r * 0.92;
        let (tip_x, tip_y) = (pivot_x + turn.cos() * length, pivot_y + turn.sin() * length);
        let metal = if dark { Color::rgb(225, 232, 246) } else { Color::rgb(68, 78, 102) };
        self.draw_line(pivot_x, pivot_y + 2.0, tip_x, tip_y + 2.0, Color::rgba(0, 0, 0, 82), 2.4);
        self.draw_line(pivot_x, pivot_y, tip_x, tip_y, metal, 1.9);
        self.fill_circle(tip_x, tip_y, 2.4, if t > 0.5 { palette[0].lerp(Color::WHITE, 0.45) } else { metal });
        self.fill_circle(pivot_x, pivot_y, 3.8, Color::rgb(30, 34, 48));
        self.stroke_circle(pivot_x, pivot_y, 3.8, metal.with_alpha(0.85), 1.1);
        self.fill_circle(pivot_x, pivot_y, 1.4, Color::WHITE);
    }
}

/// The part of a picture that fills a box without distortion. Both shapes are given as width by height.
pub fn fill_crop(picture: f32, view: f32) -> [f32; 4] {
    let (w, h) = if view > picture { (1.0, picture / view) } else { (view / picture, 1.0) };
    [(1.0 - w) * 0.5, (1.0 - h) * 0.5, (1.0 + w) * 0.5, (1.0 + h) * 0.5]
}

fn premultiplied(color: Color) -> [u16; 4] {
    let a = color.a.clamp(0.0, 1.0);
    [color.r * a, color.g * a, color.b * a, a].map(|v| (v.clamp(0.0, 1.0) * 65535.0).round() as u16)
}

/// Copies a picture into the shared atlas, creating that on first use, and returns its texture coordinates.
fn insert_picture(
    device: &ProtocolObject<dyn MTLDevice>,
    atlas: &mut Option<Atlas>,
    pixels: &Pixels,
) -> Option<[f32; 4]> {
    if atlas.is_none() {
        *atlas = Atlas::new(device, PICTURE_ATLAS, PIXEL_FORMAT);
    }
    let atlas = atlas.as_mut()?;
    let (x, y) = atlas.insert(pixels.width, pixels.height, &pixels.bgra)?;
    Some([x, y, x + pixels.width, y + pixels.height].map(|v| v as f32 / PICTURE_ATLAS as f32))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crop_keeps_the_middle() {
        assert_eq!(fill_crop(1.0, 1.0), [0.0, 0.0, 1.0, 1.0]);
        assert_eq!(fill_crop(1.0, 2.0), [0.0, 0.25, 1.0, 0.75]);
        assert_eq!(fill_crop(2.0, 1.0), [0.25, 0.0, 0.75, 1.0]);
    }

    #[test]
    fn colors_are_premultiplied() {
        assert_eq!(premultiplied(Color::rgba(255, 0, 0, 0)), [0; 4]);
        assert_eq!(premultiplied(Color::WHITE), [65535; 4]);
    }
}
