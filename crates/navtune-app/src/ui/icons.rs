//! NavTune's icons, drawn as shapes on a 24 by 24 grid so they stay sharp at every size.

use std::f32::consts::{PI, TAU};

use navtune_core::audio::{AudioDevice, DeviceTransport};

use crate::gfx::Canvas;
use crate::ui::theme::Color;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    // Pages
    Equalizer,
    Effects,
    Apps,
    Presets,
    Devices,
    Settings,
    // Sound
    Compare,
    Bass,
    Space,
    Dial,
    Warmth,
    Volume,
    Mute,
    Wave,
    // Devices
    Speakers,
    Display,
    Usb,
    VirtualDevice,
    // Playback
    Play,
    Pause,
    Previous,
    Next,
    // Windows
    Close,
    Expand,
    MiniPlayer,
    Video,
    Vinyl,
    Crop,
    Rotate,
    ChevronDown,
    ChevronLeft,
    ChevronRight,
    // Actions and signs
    Tips,
    Reset,
    Save,
    Import,
    Export,
    Add,
    Delete,
    Edit,
    Check,
    Warning,
    Shield,
    Globe,
    // Presets
    Flat,
    Microphone,
    Star,
    StarFilled,
    Note,
    Music,
    Heart,
    Flame,
    Bolt,
    Dance,
    Moon,
    Columns,
    Leaf,
    Piano,
    Speech,
    Waveform,
    Film,
    Gamepad,
}

impl Icon {
    /// Presets name their icons after Apple's symbols, so that preset files work on every platform.
    pub fn for_symbol(symbol: &str) -> Self {
        match symbol {
            "minus" => Self::Flat,
            "music.mic" | "mic" => Self::Microphone,
            "star" => Self::Star,
            "heart" => Self::Heart,
            "guitars" | "music.quarternote.3" => Self::Music,
            "flame" => Self::Flame,
            "bolt" => Self::Bolt,
            "figure.dance" => Self::Dance,
            "sparkles" => Self::Effects,
            "cloud.moon" | "moon.stars" => Self::Moon,
            "music.note.list" => Self::Presets,
            "building.columns" => Self::Columns,
            "leaf" => Self::Leaf,
            "pianokeys" => Self::Piano,
            "person.wave.2" => Self::Speech,
            "speaker.wave.3" => Self::Bass,
            "waveform.path" | "waveform" => Self::Waveform,
            "film" => Self::Film,
            "gamecontroller" => Self::Gamepad,
            "dial.medium" => Self::Dial,
            _ => Self::Note,
        }
    }

    pub fn for_device(device: Option<&AudioDevice>) -> Self {
        match device.map(|d| d.transport) {
            None => Self::Mute,
            Some(DeviceTransport::Virtual | DeviceTransport::Aggregate) => Self::VirtualDevice,
            Some(DeviceTransport::Bluetooth) => Self::Devices,
            Some(DeviceTransport::Hdmi | DeviceTransport::DisplayPort) => Self::Display,
            Some(DeviceTransport::Usb) => Self::Usb,
            Some(_) => Self::Speakers,
        }
    }
}

struct Pen<'p, 'c> {
    canvas: &'p mut Canvas<'c>,
    origin: (f32, f32),
    scale: f32,
    width: f32,
    color: Color,
}

impl Pen<'_, '_> {
    fn at(&self, x: f32, y: f32) -> (f32, f32) {
        (self.origin.0 + x * self.scale, self.origin.1 + y * self.scale)
    }

    fn line(&mut self, x0: f32, y0: f32, x1: f32, y1: f32) {
        self.wide_line(x0, y0, x1, y1, 1.0);
    }

    fn wide_line(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, width: f32) {
        let ((x0, y0), (x1, y1)) = (self.at(x0, y0), self.at(x1, y1));
        self.canvas.draw_line(x0, y0, x1, y1, self.color, self.width * width);
    }

    fn dot(&mut self, x: f32, y: f32, r: f32) {
        let (x, y) = self.at(x, y);
        self.canvas.fill_circle(x, y, r * self.scale, self.color);
    }

    fn ring(&mut self, x: f32, y: f32, r: f32) {
        let (x, y) = self.at(x, y);
        self.canvas.stroke_circle(x, y, r * self.scale, self.color, self.width);
    }

    fn block(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32) {
        let ((x, y), s) = (self.at(x, y), self.scale);
        self.canvas.fill_rrect(x, y, w * s, h * s, r * s, self.color);
    }

    fn frame(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32) {
        let ((x, y), s) = (self.at(x, y), self.scale);
        self.canvas.stroke_rrect(x, y, w * s, h * s, r * s, self.color, self.width);
    }

    fn path(&mut self, points: &[(f32, f32)]) {
        let points: Vec<_> = points.iter().map(|&(x, y)| self.at(x, y)).collect();
        self.canvas.draw_polyline(&points, self.color, self.width);
    }

    fn outline(&mut self, points: &[(f32, f32)]) {
        let mut points = points.to_vec();
        points.push(points[0]);
        self.path(&points);
    }

    /// Filled, with corners rounded by a line of the given relative width.
    fn solid(&mut self, points: &[(f32, f32)], rounding: f32) {
        let points: Vec<_> = points.iter().map(|&(x, y)| self.at(x, y)).collect();
        self.canvas.fill_polygon(&points, self.width * rounding * 0.5, self.color);
    }

    /// Angles in degrees, clockwise from the right.
    #[allow(clippy::too_many_arguments)]
    fn arc(&mut self, cx: f32, cy: f32, rx: f32, ry: f32, from: f32, to: f32, steps: usize) {
        let points: Vec<_> = (0..=steps)
            .map(|i| {
                let angle = (from + (to - from) * i as f32 / steps as f32).to_radians();
                (cx + rx * angle.cos(), cy + ry * angle.sin())
            })
            .collect();
        self.path(&points);
    }

    fn sparkle(&mut self, cx: f32, cy: f32, outer: f32, inner: f32) {
        const POINTS: usize = 32;
        let points: Vec<_> = (0..POINTS)
            .map(|i| {
                let angle = i as f32 / POINTS as f32 * TAU;
                let r = inner + (outer - inner) * (angle * 2.0).cos().abs().powf(3.2);
                (cx + r * angle.cos(), cy + r * angle.sin())
            })
            .collect();
        self.solid(&points, 0.0);
    }

    fn star(&mut self, filled: bool) {
        let points: Vec<_> = (0..10)
            .map(|i| {
                let angle = -PI * 0.5 + i as f32 * PI / 5.0;
                let r = if i % 2 == 0 { 8.4 } else { 3.7 };
                (12.0 + r * angle.cos(), 12.4 + r * angle.sin())
            })
            .collect();
        if filled { self.solid(&points, 0.5) } else { self.outline(&points) }
    }

    fn speaker(&mut self, x: f32) {
        self.solid(
            &[
                (x, 9.2),
                (x + 3.8, 9.2),
                (x + 8.4, 5.2),
                (x + 8.4, 18.8),
                (x + 3.8, 14.8),
                (x, 14.8),
            ],
            0.65,
        );
    }
}

/// Draws an icon in the middle of the box.
#[allow(clippy::too_many_arguments)]
pub fn draw_icon(canvas: &mut Canvas<'_>, icon: Icon, x: f32, y: f32, w: f32, h: f32, size: f32, color: Color) {
    if color.a <= 0.002 {
        return;
    }
    // The shapes don't fill their grid; drawn a little larger they look as big as text of that size.
    let side = (size * 1.18).max(8.0);
    let p = &mut Pen {
        canvas,
        origin: (x + (w - side) * 0.5, y + (h - side) * 0.5),
        scale: side / 24.0,
        width: (side * 0.088).clamp(1.25, 2.25),
        color,
    };
    match icon {
        Icon::Play => p.solid(&[(7.6, 5.2), (19.2, 12.0), (7.6, 18.8)], 0.9),
        Icon::Pause => {
            p.block(5.8, 4.6, 4.6, 14.8, 2.0);
            p.block(13.6, 4.6, 4.6, 14.8, 2.0);
        }
        Icon::Previous => {
            p.block(5.0, 5.6, 2.6, 12.8, 1.3);
            p.solid(&[(18.6, 6.0), (9.4, 12.0), (18.6, 18.0)], 0.75);
        }
        Icon::Next => {
            p.solid(&[(5.4, 6.0), (14.6, 12.0), (5.4, 18.0)], 0.75);
            p.block(16.4, 5.6, 2.6, 12.8, 1.3);
        }

        Icon::Close => {
            p.wide_line(6.2, 6.2, 17.8, 17.8, 1.05);
            p.wide_line(17.8, 6.2, 6.2, 17.8, 1.05);
        }
        Icon::Expand => {
            p.path(&[(13.5, 5.2), (18.8, 5.2), (18.8, 10.5)]);
            p.line(18.5, 5.5, 13.4, 10.6);
            p.path(&[(10.5, 18.8), (5.2, 18.8), (5.2, 13.5)]);
            p.line(5.5, 18.5, 10.6, 13.4);
        }
        Icon::MiniPlayer => {
            p.frame(2.8, 4.2, 18.4, 15.6, 3.2);
            p.block(10.8, 11.2, 8.0, 6.0, 1.8);
        }
        Icon::Video => {
            p.frame(2.6, 6.0, 13.0, 12.0, 3.0);
            p.solid(&[(16.2, 10.2), (21.2, 7.2), (21.2, 16.8), (16.2, 13.8)], 0.5);
        }
        Icon::Vinyl => {
            p.ring(12.0, 12.0, 8.8);
            p.arc(12.0, 12.0, 5.6, 5.6, -55.0, 35.0, 8);
            p.arc(12.0, 12.0, 5.6, 5.6, 125.0, 215.0, 8);
            p.dot(12.0, 12.0, 2.3);
        }
        Icon::Crop => {
            p.path(&[(4.2, 9.2), (4.2, 4.2), (9.2, 4.2)]);
            p.path(&[(14.8, 4.2), (19.8, 4.2), (19.8, 9.2)]);
            p.path(&[(19.8, 14.8), (19.8, 19.8), (14.8, 19.8)]);
            p.path(&[(9.2, 19.8), (4.2, 19.8), (4.2, 14.8)]);
            p.block(8.6, 9.4, 6.8, 5.2, 1.2);
        }
        Icon::Rotate => {
            // A card and the arrow that turns it upright.
            p.frame(3.4, 10.4, 11.2, 9.0, 2.0);
            p.arc(11.4, 12.4, 8.0, 8.0, -90.0, -4.0, 10);
            p.path(&[(16.6, 9.4), (19.4, 12.4), (22.0, 9.2)]);
        }
        Icon::ChevronDown => p.path(&[(6.2, 9.2), (12.0, 15.0), (17.8, 9.2)]),
        Icon::ChevronLeft => p.path(&[(14.8, 6.2), (9.0, 12.0), (14.8, 17.8)]),
        Icon::ChevronRight => p.path(&[(9.2, 6.2), (15.0, 12.0), (9.2, 17.8)]),

        Icon::Equalizer => {
            for (x, knob) in [(5.5, 9.2), (12.0, 15.6), (18.5, 10.8)] {
                p.line(x, 4.0, x, 20.0);
                p.dot(x, knob, 2.6);
            }
        }
        Icon::Effects => {
            p.sparkle(10.2, 12.4, 7.6, 1.9);
            p.sparkle(18.4, 6.4, 3.8, 1.0);
            p.dot(18.4, 17.2, 1.35);
        }
        Icon::Apps => {
            p.frame(3.6, 3.6, 7.0, 7.0, 2.2);
            p.block(13.4, 3.6, 7.0, 7.0, 2.2);
            p.frame(3.6, 13.4, 7.0, 7.0, 2.2);
            p.frame(13.4, 13.4, 7.0, 7.0, 2.2);
        }
        Icon::Presets => {
            p.line(3.5, 6.5, 14.5, 6.5);
            p.line(3.5, 11.5, 12.5, 11.5);
            p.line(3.5, 16.5, 10.0, 16.5);
            p.line(17.5, 16.2, 17.5, 7.2);
            p.line(17.5, 7.2, 20.8, 8.6);
            p.dot(15.4, 16.8, 2.4);
        }
        Icon::Devices => {
            p.arc(12.0, 12.8, 8.2, 8.4, 184.0, 356.0, 20);
            p.block(3.0, 12.6, 4.2, 6.8, 2.1);
            p.block(16.8, 12.6, 4.2, 6.8, 2.1);
        }
        Icon::Settings => {
            p.ring(12.0, 12.0, 6.0);
            p.dot(12.0, 12.0, 2.1);
            for i in 0..8 {
                let (sin, cos) = (i as f32 * PI / 4.0).sin_cos();
                p.wide_line(
                    12.0 + 6.4 * cos,
                    12.0 + 6.4 * sin,
                    12.0 + 9.2 * cos,
                    12.0 + 9.2 * sin,
                    1.35,
                );
            }
        }

        Icon::Compare => {
            p.line(4.5, 8.5, 19.2, 8.5);
            p.path(&[(15.5, 5.0), (19.5, 8.5), (15.5, 12.0)]);
            p.line(19.5, 15.5, 4.8, 15.5);
            p.path(&[(8.5, 12.0), (4.5, 15.5), (8.5, 19.0)]);
        }
        Icon::Bass => {
            p.frame(4.2, 3.0, 15.6, 18.0, 3.2);
            p.dot(12.0, 7.2, 1.5);
            p.ring(12.0, 14.5, 3.9);
            p.dot(12.0, 14.5, 1.5);
        }
        Icon::Space => {
            p.dot(12.0, 12.0, 2.3);
            p.arc(12.0, 12.0, 5.8, 5.8, -50.0, 50.0, 10);
            p.arc(12.0, 12.0, 5.8, 5.8, 130.0, 230.0, 10);
            p.arc(12.0, 12.0, 9.2, 9.2, -55.0, 55.0, 12);
            p.arc(12.0, 12.0, 9.2, 9.2, 125.0, 235.0, 12);
        }
        Icon::Dial => {
            p.arc(12.0, 12.6, 8.2, 8.2, 138.0, 402.0, 22);
            p.dot(12.0, 12.6, 2.3);
            p.wide_line(12.0, 12.6, 16.4, 8.0, 1.1);
        }
        Icon::Warmth => {
            p.dot(12.0, 12.6, 3.4);
            p.arc(12.0, 12.6, 7.2, 7.2, 200.0, 340.0, 14);
            p.line(12.0, 3.2, 12.0, 5.4);
            p.line(5.4, 6.0, 7.0, 7.6);
            p.line(18.6, 6.0, 17.0, 7.6);
            p.line(4.5, 18.6, 19.5, 18.6);
        }
        Icon::Volume => {
            p.speaker(3.6);
            p.arc(13.2, 12.0, 4.0, 4.4, -46.0, 46.0, 10);
            p.arc(13.2, 12.0, 7.2, 7.8, -50.0, 50.0, 12);
        }
        Icon::Mute => {
            p.speaker(3.2);
            p.line(15.2, 9.0, 20.6, 15.0);
            p.line(20.6, 9.0, 15.2, 15.0);
        }
        Icon::Wave => {
            for (x, y, height) in
                [(3.2, 9.5, 5.0), (7.2, 5.6, 12.8), (11.2, 3.6, 16.8), (15.2, 6.8, 10.4), (19.2, 9.8, 4.4)]
            {
                p.block(x, y, 2.4, height, 1.2);
            }
        }

        Icon::Speakers => {
            p.frame(5.2, 3.0, 13.6, 18.0, 2.8);
            p.dot(12.0, 7.6, 1.6);
            p.ring(12.0, 14.6, 3.6);
            p.dot(12.0, 14.6, 1.2);
        }
        Icon::Display => {
            p.frame(3.0, 4.2, 18.0, 12.2, 2.4);
            p.line(12.0, 16.6, 12.0, 19.8);
            p.line(8.2, 19.8, 15.8, 19.8);
        }
        Icon::Usb => {
            p.frame(7.2, 9.2, 9.6, 8.6, 2.2);
            p.frame(9.0, 4.2, 6.0, 5.0, 1.0);
            p.line(12.0, 17.8, 12.0, 20.8);
        }
        Icon::VirtualDevice => {
            p.ring(6.4, 12.0, 3.0);
            p.ring(17.6, 12.0, 3.0);
            p.line(9.6, 12.0, 14.4, 12.0);
            p.dot(6.4, 12.0, 1.1);
            p.dot(17.6, 12.0, 1.1);
        }

        Icon::Tips => {
            p.arc(12.0, 9.8, 5.8, 5.8, 128.0, 412.0, 18);
            p.line(9.2, 14.8, 9.6, 17.4);
            p.line(14.8, 14.8, 14.4, 17.4);
            p.line(9.6, 17.4, 14.4, 17.4);
            p.line(10.2, 20.2, 13.8, 20.2);
        }
        Icon::Reset => {
            p.arc(12.0, 12.0, 7.4, 7.4, -55.0, 235.0, 22);
            p.path(&[(4.2, 6.2), (4.6, 10.8), (9.2, 10.2)]);
        }
        Icon::Save => {
            p.frame(4.2, 4.2, 15.6, 15.6, 2.8);
            p.block(8.0, 4.2, 7.4, 5.2, 1.0);
            p.frame(7.6, 13.0, 8.8, 6.8, 1.2);
        }
        Icon::Import | Icon::Export => {
            if icon == Icon::Import {
                p.line(12.0, 4.2, 12.0, 14.8);
                p.path(&[(7.8, 11.0), (12.0, 15.4), (16.2, 11.0)]);
            } else {
                p.line(12.0, 15.2, 12.0, 4.6);
                p.path(&[(7.8, 8.4), (12.0, 4.0), (16.2, 8.4)]);
            }
            p.path(&[(4.5, 15.6), (4.5, 19.2), (19.5, 19.2), (19.5, 15.6)]);
        }
        Icon::Add => {
            p.wide_line(12.0, 5.2, 12.0, 18.8, 1.15);
            p.wide_line(5.2, 12.0, 18.8, 12.0, 1.15);
        }
        Icon::Delete => {
            p.line(4.5, 6.8, 19.5, 6.8);
            p.path(&[(9.0, 6.8), (9.6, 4.2), (14.4, 4.2), (15.0, 6.8)]);
            p.path(&[(6.4, 7.0), (7.4, 19.4), (16.6, 19.4), (17.6, 7.0)]);
            p.line(10.2, 10.6, 10.5, 16.0);
            p.line(13.8, 10.6, 13.5, 16.0);
        }
        Icon::Edit => p.outline(&[(15.8, 4.2), (19.8, 8.2), (9.0, 19.0), (4.5, 19.8), (5.3, 15.2)]),
        Icon::Check => p.path(&[(4.8, 12.6), (9.8, 17.6), (19.4, 6.8)]),
        Icon::Warning => {
            p.outline(&[(12.0, 3.8), (20.6, 19.2), (3.4, 19.2)]);
            p.line(12.0, 9.6, 12.0, 13.6);
            p.dot(12.0, 16.6, 1.15);
        }
        Icon::Shield => {
            p.outline(&[
                (12.0, 3.2),
                (19.2, 6.2),
                (19.2, 11.8),
                (16.4, 17.4),
                (12.0, 20.6),
                (7.6, 17.4),
                (4.8, 11.8),
                (4.8, 6.2),
            ]);
            p.path(&[(8.8, 12.2), (11.1, 14.5), (15.6, 9.6)]);
        }
        Icon::Globe => {
            p.ring(12.0, 12.0, 8.6);
            p.line(3.6, 12.0, 20.4, 12.0);
            p.arc(12.0, 12.0, 4.2, 8.6, 0.0, 360.0, 28);
        }

        Icon::Flat => {
            p.wide_line(4.2, 12.0, 19.8, 12.0, 1.25);
            p.dot(12.0, 12.0, 2.2);
        }
        Icon::Microphone => {
            p.block(9.0, 3.6, 6.0, 9.6, 3.0);
            p.arc(12.0, 11.4, 5.6, 5.4, 10.0, 170.0, 14);
            p.line(12.0, 16.8, 12.0, 20.2);
            p.line(8.8, 20.2, 15.2, 20.2);
        }
        Icon::Star => p.star(false),
        Icon::StarFilled => p.star(true),
        Icon::Note => {
            p.dot(9.2, 17.0, 3.0);
            p.wide_line(11.6, 16.8, 11.6, 5.2, 1.1);
            p.path(&[(11.6, 5.4), (17.2, 7.6), (17.2, 10.8)]);
        }
        Icon::Music => {
            p.dot(7.4, 17.4, 2.9);
            p.dot(16.6, 15.8, 2.9);
            p.wide_line(9.8, 17.0, 9.8, 6.6, 1.05);
            p.wide_line(19.0, 15.4, 19.0, 5.0, 1.05);
            p.wide_line(9.8, 6.6, 19.0, 5.0, 1.6);
        }
        Icon::Heart => {
            let points: Vec<_> = (0..28)
                .map(|i| {
                    let t = i as f32 / 28.0 * TAU;
                    let x = 16.0 * t.sin().powi(3);
                    let y = -(13.0 * t.cos()
                        - 5.0 * (2.0 * t).cos()
                        - 2.0 * (3.0 * t).cos()
                        - (4.0 * t).cos());
                    (12.0 + x * 0.48, 12.6 + y * 0.48)
                })
                .collect();
            p.solid(&points, 0.0);
        }
        Icon::Flame => p.solid(
            &[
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
            ],
            0.3,
        ),
        Icon::Bolt => p.solid(
            &[(13.8, 3.2), (6.2, 13.0), (11.4, 13.0), (10.2, 20.8), (17.8, 11.0), (12.6, 11.0)],
            0.3,
        ),
        Icon::Dance => {
            for (x, y) in [(4.2, 11.0), (8.6, 6.2), (13.0, 9.2), (17.4, 4.6)] {
                p.block(x, y, 2.8, 19.6 - y, 1.4);
            }
        }
        Icon::Moon => {
            p.arc(11.6, 12.2, 7.2, 7.2, 42.0, 286.0, 18);
            p.arc(16.0, 8.9, 6.4, 6.4, 107.0, 201.0, 12);
            p.dot(18.2, 6.0, 1.4);
        }
        Icon::Columns => {
            p.outline(&[(4.0, 8.2), (12.0, 4.0), (20.0, 8.2)]);
            for x in [6.4, 10.2, 13.8, 17.6] {
                p.line(x, 8.8, x, 17.6);
            }
            p.line(4.0, 19.0, 20.0, 19.0);
        }
        Icon::Leaf => {
            p.outline(&[(5.6, 18.8), (6.0, 11.0), (11.2, 5.6), (19.2, 4.8), (18.4, 12.8), (13.0, 18.0)]);
            p.line(5.8, 18.6, 14.8, 9.4);
        }
        Icon::Piano => {
            p.frame(3.6, 5.2, 16.8, 13.6, 2.2);
            p.line(9.2, 5.6, 9.2, 18.4);
            p.line(14.8, 5.6, 14.8, 18.4);
            p.block(7.6, 5.4, 3.2, 7.6, 0.8);
            p.block(13.2, 5.4, 3.2, 7.6, 0.8);
        }
        Icon::Speech => {
            p.dot(8.4, 9.0, 2.8);
            p.arc(8.4, 18.6, 4.8, 4.4, 195.0, 345.0, 12);
            p.arc(13.4, 10.0, 4.2, 4.2, -45.0, 45.0, 10);
            p.arc(13.4, 10.0, 7.4, 7.4, -48.0, 48.0, 12);
        }
        Icon::Waveform => p.path(&[
            (3.0, 12.0),
            (6.2, 12.0),
            (8.4, 6.2),
            (11.4, 17.8),
            (14.6, 7.6),
            (17.2, 14.6),
            (19.2, 12.0),
            (21.0, 12.0),
        ]),
        Icon::Film => {
            p.frame(3.4, 5.2, 17.2, 13.6, 2.4);
            p.line(7.4, 5.4, 7.4, 18.6);
            p.line(16.6, 5.4, 16.6, 18.6);
            for y in [9.6, 14.4] {
                p.line(3.6, y, 7.4, y);
                p.line(16.6, y, 20.4, y);
            }
        }
        Icon::Gamepad => {
            p.frame(3.4, 7.2, 17.2, 10.2, 5.0);
            p.line(7.8, 10.2, 7.8, 14.4);
            p.line(5.8, 12.3, 9.8, 12.3);
            p.dot(15.2, 11.2, 1.15);
            p.dot(17.2, 13.2, 1.15);
        }
    }
}
