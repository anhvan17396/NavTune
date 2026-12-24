//! What every screen is built from: one frame's context, and controls that draw themselves and answer the mouse.

use std::collections::HashMap;
use std::ops::{Deref, DerefMut};

use uuid::Uuid;

use crate::gfx::{Canvas, FontSpec, TextAlign, VAlign};
use crate::state::{Effect, Range};
use crate::ui::icons::Icon;
use crate::ui::pages::PageId;
use crate::ui::theme::{Color, Theme};

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    pub fn right(self) -> f32 {
        self.x + self.w
    }

    pub fn bottom(self) -> f32 {
        self.y + self.h
    }

    pub fn center(self) -> (f32, f32) {
        (self.x + self.w * 0.5, self.y + self.h * 0.5)
    }

    pub fn contains(self, x: f32, y: f32) -> bool {
        x >= self.x && x < self.right() && y >= self.y && y < self.bottom()
    }

    /// Smaller by `d` on every side.
    pub fn inset(self, d: f32) -> Self {
        Self::new(self.x + d, self.y + d, self.w - d * 2.0, self.h - d * 2.0)
    }
}

/// The pointer and what happened since the last frame.
#[derive(Debug, Clone, Copy)]
pub struct Input {
    pub x: f32,
    pub y: f32,
    pub is_down: bool,
    pub pressed: bool,
    pub double_clicked: bool,
    /// Points to scroll, positive towards the start.
    pub scroll: (f32, f32),
    /// The scrolling comes from a mouse wheel, which has no sideways direction.
    pub is_wheel: bool,
}

impl Input {
    /// The pointer is somewhere else.
    pub const AWAY: Self = Self {
        x: -1e4,
        y: -1e4,
        is_down: false,
        pressed: false,
        double_clicked: false,
        scroll: (0.0, 0.0),
        is_wheel: false,
    };
}

/// Names a control across frames.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Id {
    Page(PageId),
    PresetStrip,
    Gain(usize),
    Preamp,
    Effect(Effect),
    /// A point on the graph.
    Band(Uuid),
    BandKind,
    BandFrequency,
    BandGain,
    BandWidth,
    /// Hash of the app's id: rows may trade places while one of them is being dragged.
    AppVolume(u64),
    AppSound(u64),
    Device,
    Language,
    Style,
    Visualizer,
    MiniPreset,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Choice {
    pub id: String,
    pub label: String,
    pub is_selected: bool,
    pub starts_group: bool,
}

impl Choice {
    pub fn new(id: impl Into<String>, label: impl Into<String>, is_selected: bool) -> Self {
        Self { id: id.into(), label: label.into(), is_selected, starts_group: false }
    }

    /// Draws a separator above this choice.
    pub fn starting_group(mut self) -> Self {
        self.starts_group = true;
        self
    }
}

/// A menu the window should open. The answer goes to `UiMemory::choice`.
pub struct MenuRequest {
    pub id: Id,
    pub anchor: Rect,
    pub choices: Vec<Choice>,
}

/// What a window remembers between frames.
#[derive(Default)]
pub struct UiMemory {
    pub drag: Option<Id>,
    pub scroll: HashMap<Id, f32>,
    pub menu: Option<MenuRequest>,
    pub choice: Option<(Id, String)>,
    /// The pointer is over a control. Elsewhere, dragging moves the window.
    pub is_over_control: bool,
    is_scroll_used: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ButtonStyle {
    Secondary,
    Primary,
    /// A toggle that is on.
    Active,
    Ghost,
    Danger,
}

pub struct Ui<'a, 'gpu> {
    canvas: &'a mut Canvas<'gpu>,
    pub theme: Theme,
    pub input: Input,
    pub mem: &'a mut UiMemory,
    pub width: f32,
    pub height: f32,
}

impl<'gpu> Deref for Ui<'_, 'gpu> {
    type Target = Canvas<'gpu>;

    fn deref(&self) -> &Self::Target {
        self.canvas
    }
}

impl DerefMut for Ui<'_, '_> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.canvas
    }
}

impl<'a, 'gpu> Ui<'a, 'gpu> {
    pub fn new(
        canvas: &'a mut Canvas<'gpu>,
        theme: Theme,
        input: Input,
        mem: &'a mut UiMemory,
        (width, height): (f32, f32),
    ) -> Self {
        if !input.is_down {
            mem.drag = None;
        }
        mem.is_over_control = false;
        mem.is_scroll_used = false;
        Self { canvas, theme, input, mem, width, height }
    }

    // MARK: - Pointer

    pub fn is_pointer_in(&self, rect: Rect) -> bool {
        rect.contains(self.input.x, self.input.y)
    }

    /// The pointer is over a control that takes clicks.
    pub fn hover(&mut self, rect: Rect, enabled: bool) -> bool {
        let is_inside = self.is_pointer_in(rect);
        self.mem.is_over_control |= is_inside;
        is_inside && enabled && self.mem.drag.is_none()
    }

    /// Scrolls sideways while the pointer is over `area`. Returns the new position, from 0 to `max`.
    pub fn scroll_sideways(&mut self, id: Id, area: Rect, max: f32) -> f32 {
        let (x, y) = self.input.scroll;
        let uses_wheel = self.input.is_wheel && x == 0.0;
        let is_inside = self.is_pointer_in(area);
        self.mem.is_scroll_used |= is_inside && uses_wheel;
        let delta = match is_inside {
            true if uses_wheel => y,
            true => x,
            false => 0.0,
        };
        self.scroll_by(id, delta, max)
    }

    pub fn scroll_vertically(&mut self, id: Id, area: Rect, max: f32) -> f32 {
        let is_used = self.is_pointer_in(area) && !self.mem.is_scroll_used;
        self.scroll_by(id, if is_used { self.input.scroll.1 } else { 0.0 }, max)
    }

    pub fn scroll_by(&mut self, id: Id, delta: f32, max: f32) -> f32 {
        let offset = self.mem.scroll.entry(id).or_default();
        *offset = (*offset - delta).clamp(0.0, max.max(0.0));
        *offset
    }

    // MARK: - Surfaces and text

    pub fn panel(&mut self, r: Rect, radius: f32, fill: Color, border: Color) {
        self.fill_rrect(r.x, r.y, r.w, r.h, radius, fill);
        self.stroke_rrect(r.x, r.y, r.w, r.h, radius, border, 1.0);
    }

    pub fn card(&mut self, r: Rect) {
        let theme = self.theme;
        self.draw_glass_card(r.x, r.y, r.w, r.h, 12.0, theme.card_bg, theme.border, theme.dark);
    }

    /// One line, centered vertically, cut off with "…" where it doesn't fit.
    pub fn label(&mut self, text: &str, r: Rect, size: f32, weight: u16, color: Color) {
        self.text(text, r, FontSpec::ui(size, weight), color, TextAlign::Left);
    }

    pub fn text(&mut self, text: &str, r: Rect, spec: FontSpec, color: Color, align: TextAlign) {
        self.draw_text(text, r.x, r.y, r.w, r.h, spec, color, align, VAlign::Center);
    }

    /// Several lines from the top left.
    pub fn paragraph(&mut self, text: &str, r: Rect, size: f32, color: Color) {
        self.draw_text(
            text,
            r.x,
            r.y,
            r.w,
            r.h,
            FontSpec::ui_wrap(size, 400),
            color,
            TextAlign::Left,
            VAlign::Top,
        );
    }

    pub fn text_width(&mut self, text: &str, size: f32, weight: u16, max: f32) -> f32 {
        self.measure_text(text, FontSpec::ui(size, weight), max).0
    }

    pub fn icon(&mut self, icon: Icon, r: Rect, size: f32, color: Color) {
        self.draw_glyph(icon, r.x, r.y, r.w, r.h, size, color);
    }

    pub fn separator(&mut self, x0: f32, x1: f32, y: f32) {
        let color = self.theme.separator;
        self.draw_line(x0, y, x1, y, color, 1.0);
    }

    pub fn pill(&mut self, r: Rect, text: &str) {
        let theme = self.theme;
        self.fill_rrect(r.x, r.y, r.w, r.h, r.h * 0.5, theme.pill_bg);
        let text_rect = Rect::new(r.x + 6.0, r.y, r.w - 12.0, r.h);
        self.text(text, text_rect, FontSpec::ui(11.5, 600), theme.pill_text, TextAlign::Center);
    }

    pub fn icon_badge(&mut self, icon: Icon, x: f32, y: f32, size: f32) {
        let radius = size * 0.30;
        self.fill_radial_glow(
            x + size * 0.5,
            y + size * 0.6,
            size * 0.65,
            size * 0.58,
            Color::rgba(99, 102, 241, 68),
            Color::rgba(99, 102, 241, 0),
        );
        self.fill_brand_rrect(x, y, size, size, radius);
        self.stroke_rrect(x, y, size, size, radius, Color::rgba(255, 255, 255, 62), 1.0);
        self.draw_glyph(icon, x, y, size, size, size * 0.48, Color::WHITE);
    }

    pub fn level_meter(&mut self, r: Rect, level: f32) {
        let track = self.theme.track_bg;
        self.fill_rrect(r.x, r.y, r.w, r.h, r.h * 0.5, track);
        if level > 0.01 {
            self.fill_grad_rrect(
                r.x,
                r.y,
                (r.w * level.min(1.0)).max(r.h),
                r.h,
                r.h * 0.5,
                (r.x, r.y),
                (r.right(), r.y),
                &Color::BRAND_GRADIENT,
            );
        }
    }

    // MARK: - Controls

    pub fn button(
        &mut self,
        r: Rect,
        label: &str,
        icon: impl Into<Option<Icon>>,
        style: ButtonStyle,
        enabled: bool,
    ) -> bool {
        let theme = self.theme;
        let hovered = self.hover(r, enabled);
        let opacity = if enabled { 1.0 } else { 0.45 };
        let faded = |color: Color| color.with_alpha(color.a * opacity);
        match style {
            ButtonStyle::Primary if enabled => {
                self.fill_brand_rrect(r.x, r.y, r.w, r.h, 8.0);
                self.stroke_rrect(r.x, r.y, r.w, r.h, 8.0, Color::rgba(255, 255, 255, 52), 1.0);
                if hovered {
                    self.fill_rrect(r.x, r.y, r.w, r.h, 8.0, Color::rgba(255, 255, 255, 28));
                }
            }
            ButtonStyle::Primary => self.fill_rrect(r.x, r.y, r.w, r.h, 8.0, theme.control_bg),
            ButtonStyle::Active => {
                let fill = Color::BRAND_ACCENT.with_alpha(if hovered { 0.30 } else { 0.22 });
                self.panel(r, 8.0, faded(fill), faded(Color::BRAND_ACCENT.with_alpha(0.75)));
            }
            ButtonStyle::Danger => {
                let fill = Color::BRAND_RED.with_alpha(if hovered { 1.0 } else { 0.88 });
                self.fill_rrect(r.x, r.y, r.w, r.h, 8.0, faded(fill));
            }
            ButtonStyle::Ghost => {
                if hovered {
                    self.fill_rrect(r.x, r.y, r.w, r.h, 8.0, theme.control_hover);
                }
            }
            ButtonStyle::Secondary => {
                let fill = if hovered { theme.control_hover } else { theme.control_bg };
                self.panel(r, 8.0, faded(fill), faded(theme.border));
            }
        }

        let color = faded(match style {
            ButtonStyle::Primary | ButtonStyle::Danger => Color::WHITE,
            ButtonStyle::Active if theme.dark => Color::rgb(196, 198, 255),
            ButtonStyle::Active => Color::BRAND_INDIGO,
            _ => theme.text_primary,
        });
        let spec = FontSpec::ui(12.5, if style == ButtonStyle::Primary { 600 } else { 500 });
        match icon.into() {
            Some(icon) if label.is_empty() => self.icon(icon, r, 13.5, color),
            Some(icon) => {
                let text_width = self.measure_text(label, spec, r.w - 28.0).0;
                let x = r.x + ((r.w - 22.0 - text_width) * 0.5).max(8.0);
                self.draw_glyph(icon, x, r.y, 16.0, r.h, 12.5, color);
                let text_rect = Rect::new(x + 21.0, r.y, r.right() - x - 25.0, r.h);
                self.text(label, text_rect, spec, color, TextAlign::Left);
            }
            None => self.text(label, Rect::new(r.x + 8.0, r.y, r.w - 16.0, r.h), spec, color, TextAlign::Center),
        }
        hovered && self.input.pressed
    }

    /// 42 by 22 points. Returns true when it should flip.
    pub fn switch(&mut self, x: f32, y: f32, is_on: bool, enabled: bool) -> bool {
        let theme = self.theme;
        let r = Rect::new(x, y, 42.0, 22.0);
        let hovered = self.hover(r, enabled);
        let opacity = if enabled { 1.0 } else { 0.45 };
        let faded = |color: Color| color.with_alpha(color.a * opacity);
        if !is_on {
            let fill = if hovered { theme.control_hover } else { theme.control_bg };
            self.panel(r, 11.0, faded(fill), faded(theme.border_strong));
        } else if enabled {
            self.fill_brand_rrect(r.x, r.y, r.w, r.h, 11.0);
            if hovered {
                self.fill_rrect(r.x, r.y, r.w, r.h, 11.0, Color::rgba(255, 255, 255, 22));
            }
        } else {
            self.fill_rrect(r.x, r.y, r.w, r.h, 11.0, Color::BRAND_ACCENT.with_alpha(0.4));
        }
        let knob = match (is_on, theme.dark) {
            (true, _) => Color::WHITE,
            (false, true) => Color::rgb(198, 204, 220),
            (false, false) => Color::rgb(100, 112, 134),
        };
        self.fill_circle(if is_on { r.right() - 11.0 } else { x + 11.0 }, y + 11.0, 7.5, faded(knob));
        hovered && self.input.pressed
    }

    /// Returns the index of a clicked segment.
    pub fn segmented(&mut self, r: Rect, labels: &[&str], selected: usize, enabled: bool) -> Option<usize> {
        let theme = self.theme;
        self.panel(r, 9.0, theme.inset_bg, theme.border);
        let width = (r.w - 6.0) / labels.len() as f32;
        let mut clicked = None;
        for (i, label) in labels.iter().enumerate() {
            let item = Rect::new(r.x + 3.0 + i as f32 * width, r.y + 3.0, width, r.h - 6.0);
            let is_selected = i == selected;
            let hovered = self.hover(item, enabled);
            if hovered && self.input.pressed && !is_selected {
                clicked = Some(i);
            }
            if is_selected {
                let fill = if theme.dark { theme.card_hover } else { Color::WHITE };
                self.panel(item, 6.5, fill, theme.border);
            } else if hovered {
                self.fill_rrect(item.x, item.y, item.w, item.h, 6.5, theme.control_bg);
            }
            let color = match (enabled, is_selected) {
                (false, _) => theme.text_muted,
                (true, true) => theme.text_primary,
                (true, false) => theme.text_secondary,
            };
            let spec = FontSpec::ui(12.5, if is_selected { 600 } else { 400 });
            let text_rect = Rect::new(item.x + 6.0, item.y, item.w - 12.0, item.h);
            self.text(label, text_rect, spec, color, TextAlign::Center);
        }
        clicked
    }

    /// The value a slider is being set to by a click, a drag or a double-click, which restores the default.
    /// `position` is where the pointer is along the slider.
    fn track(&mut self, id: Id, area: Rect, position: f32, range: Range, enabled: bool) -> (bool, Option<f32>) {
        let hovered = self.hover(area, enabled);
        if hovered && self.input.double_clicked {
            return (true, Some(range.default));
        }
        if hovered && self.input.pressed {
            self.mem.drag = Some(id);
        }
        let is_active = enabled && self.mem.drag == Some(id);
        let value = is_active.then(|| range.min + (range.max - range.min) * position.clamp(0.0, 1.0));
        (hovered || is_active, value)
    }

    fn knob(&mut self, id: Id, x: f32, y: f32, radius: f32, hovered: bool, opacity: f32) {
        let is_active = self.mem.drag == Some(id);
        if hovered {
            self.fill_circle(x, y, radius + 5.3, Color::BRAND_ACCENT.with_alpha(0.28));
        }
        let radius = radius + if is_active { 1.3 } else if hovered { 0.8 } else { 0.0 };
        self.fill_circle(x, y, radius + 1.2, Color::BRAND_ACCENT.with_alpha(0.9 * opacity));
        self.fill_circle(x, y, radius - 0.8, Color::WHITE.with_alpha(opacity));
    }

    /// Returns the new value while the user changes it. Ranges that go below zero fill from zero.
    pub fn slider(&mut self, id: Id, r: Rect, value: f32, range: Range, enabled: bool) -> Option<f32> {
        let theme = self.theme;
        let (left, width) = (r.x + 9.0, (r.w - 18.0).max(1.0));
        let area = Rect::new(r.x, r.y - 2.0, r.w, r.h + 4.0);
        let (hovered, changed) = self.track(id, area, (self.input.x - left) / width, range, enabled);

        let place = |v: f32| left + width * ((v - range.min) / (range.max - range.min)).clamp(0.0, 1.0);
        let (x, y) = (place(changed.unwrap_or(value)), r.y + r.h * 0.5);
        let opacity = if enabled { 1.0 } else { 0.4 };
        let rail = theme.track_bg.with_alpha(theme.track_bg.a * opacity);
        self.draw_line(left, y, left + width, y, rail, 4.0);
        let origin = place(0.0);
        if range.min < 0.0 {
            self.fill_rect(origin - 0.75, y - 6.0, 1.5, 12.0, theme.border_strong);
        }
        if (x - origin).abs() > 1.0 {
            let stops = [Color::BRAND_CYAN, Color::BRAND_PURPLE].map(|color| color.with_alpha(opacity));
            self.draw_grad_line(x.min(origin), y, x.max(origin), y, &[(0.0, stops[0]), (1.0, stops[1])], 4.0);
        }
        self.knob(id, x, y, 6.2, hovered, opacity);
        changed
    }

    /// An upright slider for one band of the equalizer.
    pub fn fader(&mut self, id: Id, r: Rect, value: f32, enabled: bool) -> Option<f32> {
        let theme = self.theme;
        let range = Range::GAIN;
        let (top, bottom) = (r.y + 10.0, r.bottom() - 10.0);
        let position = (bottom - self.input.y) / (bottom - top);
        let (hovered, changed) = self.track(id, r, position, range, enabled);

        let place = |v: f32| bottom - (bottom - top) * ((v - range.min) / (range.max - range.min)).clamp(0.0, 1.0);
        let (x, y, zero) = (r.x + r.w * 0.5, place(changed.unwrap_or(value)), place(0.0));
        let opacity = if enabled { 1.0 } else { 0.4 };
        self.draw_line(x, top, x, bottom, theme.track_bg.with_alpha(theme.track_bg.a * opacity), 4.0);
        self.draw_line(x - 8.0, zero, x + 8.0, zero, theme.border_strong.with_alpha(0.6), 1.0);
        if (y - zero).abs() > 1.0 {
            let end = if y < zero { Color::BRAND_CYAN } else { Color::BRAND_PURPLE };
            let stops = [(0.0, end.with_alpha(opacity)), (1.0, Color::BRAND_INDIGO.with_alpha(opacity))];
            self.draw_grad_line(x, y, x, zero, &stops, 4.2);
        }
        self.knob(id, x, y, 6.5, hovered, opacity);
        changed
    }

    /// Opens a menu when clicked. Returns the id of the choice once the user has picked one.
    pub fn dropdown(
        &mut self,
        id: Id,
        r: Rect,
        current: &str,
        enabled: bool,
        choices: impl FnOnce() -> Vec<Choice>,
    ) -> Option<String> {
        let theme = self.theme;
        let hovered = self.hover(r, enabled);
        if hovered && self.input.pressed {
            self.open_menu(id, r, choices());
        }
        self.panel(r, 8.0, if hovered { theme.control_hover } else { theme.control_bg }, theme.border);
        let color = if enabled { theme.text_primary } else { theme.text_muted };
        self.label(current, Rect::new(r.x + 11.0, r.y, r.w - 34.0, r.h), 12.5, 400, color);
        self.icon(Icon::ChevronDown, Rect::new(r.right() - 26.0, r.y, 22.0, r.h), 10.0, theme.text_secondary);
        self.picked(id)
    }

    pub fn open_menu(&mut self, id: Id, anchor: Rect, choices: Vec<Choice>) {
        self.mem.menu = Some(MenuRequest { id, anchor, choices });
    }

    pub fn picked(&mut self, id: Id) -> Option<String> {
        self.mem.choice.take_if(|(menu, _)| *menu == id).map(|(_, choice)| choice)
    }
}
