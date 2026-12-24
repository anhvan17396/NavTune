//! Colors and the five looks.

use navtune_core::model::tr;

use crate::gfx::canvas::Stop;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThemeStyle {
    Auto,
    Dark,
    Light,
    Neon,
    Minimal,
}

impl ThemeStyle {
    pub const ALL: [ThemeStyle; 5] = [
        ThemeStyle::Auto,
        ThemeStyle::Dark,
        ThemeStyle::Light,
        ThemeStyle::Neon,
        ThemeStyle::Minimal,
    ];

    pub fn parse(code: &str) -> Self {
        match code {
            "dark" => Self::Dark,
            "light" => Self::Light,
            "neon" => Self::Neon,
            "minimal" => Self::Minimal,
            _ => Self::Auto,
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Dark => "dark",
            Self::Light => "light",
            Self::Neon => "neon",
            Self::Minimal => "minimal",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Auto => tr("Theo macOS", "Match macOS"),
            Self::Dark => tr("Kính tối (Midnight)", "Midnight Glass"),
            Self::Light => tr("Kính sáng (Porcelain)", "Frosted Light"),
            Self::Neon => tr("Cyber Neon", "Cyber Neon"),
            Self::Minimal => tr("OLED Tối giản", "Pure OLED"),
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Auto => Self::Dark,
            Self::Dark => Self::Neon,
            Self::Neon => Self::Minimal,
            Self::Minimal => Self::Light,
            Self::Light => Self::Auto,
        }
    }

    pub fn glow_multiplier(self) -> f32 {
        match self {
            Self::Neon => 1.40,
            Self::Minimal => 0.22,
            _ => 1.0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Color {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Color {
    pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self {
            r: r as f32 / 255.0,
            g: g as f32 / 255.0,
            b: b as f32 / 255.0,
            a: a as f32 / 255.0,
        }
    }

    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self::rgba(r, g, b, 255)
    }

    pub const fn with_alpha(self, alpha: f32) -> Self {
        Self { a: alpha, ..self }
    }

    pub fn lerp(self, other: Self, t: f32) -> Self {
        let t = t.clamp(0.0, 1.0);
        Self {
            r: self.r + (other.r - self.r) * t,
            g: self.g + (other.g - self.g) * t,
            b: self.b + (other.b - self.b) * t,
            a: self.a + (other.a - self.a) * t,
        }
    }

    pub fn to_bytes(self) -> [u8; 4] {
        [self.r, self.g, self.b, self.a].map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8)
    }

    pub const CLEAR: Self = Self::rgba(0, 0, 0, 0);
    pub const WHITE: Self = Self::rgb(255, 255, 255);

    // Brand colors
    pub const BRAND_CYAN: Self = Self::rgb(6, 182, 212);
    pub const BRAND_INDIGO: Self = Self::rgb(99, 102, 241);
    pub const BRAND_ACCENT: Self = Self::rgb(108, 99, 255);
    pub const BRAND_PURPLE: Self = Self::rgb(168, 85, 247);
    pub const BRAND_GREEN: Self = Self::rgb(34, 197, 94);
    pub const BRAND_AMBER: Self = Self::rgb(245, 158, 11);
    pub const BRAND_RED: Self = Self::rgb(239, 68, 68);
    pub const BRAND_GRADIENT: [Stop; 3] =
        [(0.0, Self::BRAND_CYAN), (0.5, Self::BRAND_INDIGO), (1.0, Self::BRAND_PURPLE)];
}

#[derive(Debug, Clone, Copy)]
pub struct Theme {
    pub dark: bool,
    pub sidebar_bg: Color,
    pub content_bg: Color,
    pub card_bg: Color,
    pub card_hover: Color,
    pub inset_bg: Color,
    pub border: Color,
    pub border_strong: Color,
    pub separator: Color,
    pub text_primary: Color,
    pub text_secondary: Color,
    pub text_muted: Color,
    pub control_bg: Color,
    pub control_hover: Color,
    pub pill_bg: Color,
    pub pill_text: Color,
    pub track_bg: Color,
    pub smoke_bg: Color,
    pub graph_top: Color,
    pub graph_bottom: Color,
}

impl Theme {
    pub fn dark() -> Self {
        Self {
            dark: true,
            sidebar_bg: Color::rgb(18, 21, 29),
            content_bg: Color::rgb(22, 25, 35),
            card_bg: Color::rgb(29, 33, 46),
            card_hover: Color::rgb(36, 41, 57),
            inset_bg: Color::rgb(22, 26, 37),
            border: Color::rgba(255, 255, 255, 20),
            border_strong: Color::rgba(255, 255, 255, 38),
            separator: Color::rgba(255, 255, 255, 16),
            text_primary: Color::rgb(243, 245, 250),
            text_secondary: Color::rgb(160, 168, 188),
            text_muted: Color::rgb(112, 121, 144),
            control_bg: Color::rgba(255, 255, 255, 16),
            control_hover: Color::rgba(255, 255, 255, 28),
            pill_bg: Color::rgba(108, 99, 255, 44),
            pill_text: Color::rgb(165, 168, 255),
            track_bg: Color::rgba(255, 255, 255, 32),
            smoke_bg: Color::rgba(8, 10, 16, 175),
            graph_top: Color::rgb(13, 17, 36),
            graph_bottom: Color::rgb(26, 19, 52),
        }
    }

    pub fn light() -> Self {
        Self {
            dark: false,
            sidebar_bg: Color::rgb(235, 239, 247),
            content_bg: Color::rgb(247, 249, 252),
            card_bg: Color::rgb(255, 255, 255),
            card_hover: Color::rgb(248, 250, 254),
            inset_bg: Color::rgb(241, 244, 250),
            border: Color::rgba(15, 23, 42, 20),
            border_strong: Color::rgba(15, 23, 42, 36),
            separator: Color::rgba(15, 23, 42, 16),
            text_primary: Color::rgb(17, 24, 39),
            text_secondary: Color::rgb(82, 94, 117),
            text_muted: Color::rgb(132, 144, 166),
            control_bg: Color::rgba(15, 23, 42, 12),
            control_hover: Color::rgba(15, 23, 42, 22),
            pill_bg: Color::rgba(99, 102, 241, 26),
            pill_text: Color::rgb(79, 70, 229),
            track_bg: Color::rgba(15, 23, 42, 28),
            smoke_bg: Color::rgba(15, 23, 42, 110),
            graph_top: Color::rgb(17, 22, 46),
            graph_bottom: Color::rgb(31, 22, 60),
        }
    }

    pub fn neon() -> Self {
        Self {
            dark: true,
            sidebar_bg: Color::rgb(11, 10, 24),
            content_bg: Color::rgb(14, 12, 30),
            card_bg: Color::rgb(22, 19, 46),
            card_hover: Color::rgb(31, 26, 62),
            inset_bg: Color::rgb(15, 13, 34),
            border: Color::rgba(139, 92, 246, 56),
            border_strong: Color::rgba(56, 189, 248, 88),
            separator: Color::rgba(167, 139, 250, 34),
            text_primary: Color::rgb(245, 247, 255),
            text_secondary: Color::rgb(176, 182, 218),
            text_muted: Color::rgb(122, 128, 170),
            control_bg: Color::rgba(139, 92, 246, 30),
            control_hover: Color::rgba(139, 92, 246, 52),
            pill_bg: Color::rgba(6, 182, 212, 46),
            pill_text: Color::rgb(103, 232, 249),
            track_bg: Color::rgba(167, 139, 250, 44),
            smoke_bg: Color::rgba(6, 5, 16, 185),
            graph_top: Color::rgb(9, 11, 30),
            graph_bottom: Color::rgb(28, 12, 54),
        }
    }

    pub fn minimal() -> Self {
        Self {
            dark: true,
            sidebar_bg: Color::rgb(9, 10, 13),
            content_bg: Color::rgb(12, 13, 17),
            card_bg: Color::rgb(18, 20, 25),
            card_hover: Color::rgb(25, 28, 35),
            inset_bg: Color::rgb(14, 15, 20),
            border: Color::rgba(255, 255, 255, 18),
            border_strong: Color::rgba(255, 255, 255, 34),
            separator: Color::rgba(255, 255, 255, 14),
            text_primary: Color::rgb(244, 244, 246),
            text_secondary: Color::rgb(154, 158, 168),
            text_muted: Color::rgb(104, 108, 120),
            control_bg: Color::rgba(255, 255, 255, 14),
            control_hover: Color::rgba(255, 255, 255, 24),
            pill_bg: Color::rgba(255, 255, 255, 20),
            pill_text: Color::rgb(220, 224, 234),
            track_bg: Color::rgba(255, 255, 255, 26),
            smoke_bg: Color::rgba(4, 5, 8, 190),
            graph_top: Color::rgb(8, 9, 13),
            graph_bottom: Color::rgb(14, 15, 22),
        }
    }

    /// The same look with see-through surfaces, for drawing over the moving glow.
    pub fn see_through(self, style: ThemeStyle) -> Self {
        if !self.dark {
            return Self {
                sidebar_bg: Color::rgba(235, 240, 250, 162),
                content_bg: Color::rgba(248, 250, 254, 194),
                card_bg: Color::rgba(255, 255, 255, 216),
                inset_bg: Color::rgba(241, 244, 252, 206),
                border: Color::rgba(15, 23, 42, 24),
                ..self
            };
        }
        let is_neon = style == ThemeStyle::Neon;
        Self {
            sidebar_bg: self.sidebar_bg.with_alpha(if is_neon { 0.44 } else { 0.48 }),
            content_bg: self.content_bg.with_alpha(if is_neon { 0.58 } else { 0.62 }),
            card_bg: self.card_bg.with_alpha(0.75),
            inset_bg: self.inset_bg.with_alpha(0.74),
            border: if is_neon { self.border } else { Color::rgba(255, 255, 255, 32) },
            border_strong: if is_neon { self.border_strong } else { Color::rgba(255, 255, 255, 52) },
            ..self
        }
    }

    pub fn for_mode(dark: bool) -> Self {
        if dark { Self::dark() } else { Self::light() }
    }

    pub fn for_style(style: ThemeStyle, system_dark: bool) -> Self {
        match style {
            ThemeStyle::Auto => Self::for_mode(system_dark),
            ThemeStyle::Dark => Self::dark(),
            ThemeStyle::Light => Self::light(),
            ThemeStyle::Neon => Self::neon(),
            ThemeStyle::Minimal => Self::minimal(),
        }
    }
}
