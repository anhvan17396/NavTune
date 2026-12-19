use std::collections::HashMap;

use crate::ui::d2d::{D2dCanvas, FontSpec, TextAlign, VAlign};
use crate::ui::theme::{Color, Glyphs, Theme};

#[derive(Debug, Clone, Copy, Default)]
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

    pub fn contains(self, px: f32, py: f32) -> bool {
        px >= self.x && px <= self.right() && py >= self.y && py <= self.bottom()
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct InputState {
    pub mx: f32,
    pub my: f32,
    pub left_down: bool,
    pub left_pressed: bool,
    pub left_released: bool,
    pub double_clicked: bool,
    pub wheel_y: f32,
}

#[derive(Debug, Clone)]
pub struct DropdownOption {
    pub id: String,
    pub label: String,
    pub selected: bool,
}

#[derive(Debug, Clone)]
pub struct DropdownPopup {
    pub id: u64,
    pub anchor: Rect,
    pub options: Vec<DropdownOption>,
}

#[derive(Default)]
pub struct UiMemory {
    pub active_drag: Option<u64>,
    pub open_dropdown: Option<DropdownPopup>,
    pub selected_dropdown_result: Option<(u64, String)>,
    pub scroll_offsets: HashMap<u64, f32>,
    pub quick_preset_scroll: f32,
    pub flyout_preset_scroll: f32,
    pub cursor_hand: bool,
    pub tooltip: Option<(f32, f32, String)>,
    pub want_repaint: bool,
}

impl UiMemory {
    pub fn begin_frame(&mut self, input: &mut InputState, win_h: f32) {
        self.cursor_hand = false;
        self.tooltip = None;
        self.selected_dropdown_result = None;
        if input.left_released {
            self.active_drag = None;
        }
        // Intercept clicks if a dropdown popup is currently open!
        if let Some(ref dd) = self.open_dropdown.clone() {
            let popup_rect = dropdown_popup_rect(dd, win_h);
            if input.left_pressed {
                if popup_rect.contains(input.mx, input.my) {
                    let item_h = 32.0;
                    let rel_y = input.my - (popup_rect.y + 4.0);
                    let idx = (rel_y / item_h).floor() as isize;
                    if idx >= 0 && (idx as usize) < dd.options.len() {
                        self.selected_dropdown_result = Some((dd.id, dd.options[idx as usize].id.clone()));
                    }
                    self.open_dropdown = None;
                    input.left_pressed = false;
                    self.want_repaint = true;
                } else if !dd.anchor.contains(input.mx, input.my) {
                    self.open_dropdown = None;
                    input.left_pressed = false;
                    self.want_repaint = true;
                }
            }
        }
    }

    pub fn is_blocked_by_popup(&self, x: f32, y: f32, win_h: f32) -> bool {
        if let Some(ref dd) = self.open_dropdown {
            return dropdown_popup_rect(dd, win_h).contains(x, y);
        }
        false
    }
}

pub fn dropdown_popup_rect(dd: &DropdownPopup, win_h: f32) -> Rect {
    let item_h = 32.0;
    let h = (dd.options.len() as f32 * item_h + 8.0).min(280.0);
    let w = dd.anchor.w.max(180.0);
    let mut y = dd.anchor.bottom() + 4.0;
    if y + h > win_h - 8.0 {
        y = (dd.anchor.y - h - 4.0).max(8.0);
    }
    Rect::new(dd.anchor.x, y, w, h)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ButtonStyle {
    Secondary,
    PrimaryGradient,
    ToggleActive,
    Ghost,
    Danger,
}

pub fn draw_button(
    c: &mut D2dCanvas<'_>,
    theme: &Theme,
    input: &InputState,
    mem: &mut UiMemory,
    rect: Rect,
    label: &str,
    glyph: Option<&str>,
    style: ButtonStyle,
    enabled: bool,
) -> bool {
    let hovered = enabled && mem.active_drag.is_none() && rect.contains(input.mx, input.my);
    if hovered {
        mem.cursor_hand = true;
    }
    let clicked = hovered && input.left_pressed;

    let alpha_scale = if enabled { 1.0 } else { 0.45 };
    match style {
        ButtonStyle::PrimaryGradient => {
            if enabled {
                c.fill_brand_rrect(rect.x, rect.y, rect.w, rect.h, 8.0);
                c.stroke_rrect(
                    rect.x + 0.5,
                    rect.y + 0.5,
                    rect.w - 1.0,
                    rect.h - 1.0,
                    7.5,
                    Color::rgba(255, 255, 255, 52),
                    1.0,
                );
                if hovered {
                    c.fill_rrect(rect.x, rect.y, rect.w, rect.h, 8.0, Color::rgba(255, 255, 255, 28));
                }
            } else {
                c.fill_rrect(rect.x, rect.y, rect.w, rect.h, 8.0, theme.control_bg);
            }
        }
        ButtonStyle::ToggleActive => {
            c.fill_rrect(
                rect.x,
                rect.y,
                rect.w,
                rect.h,
                8.0,
                Color::BRAND_ACCENT.with_alpha(if hovered { 0.30 } else { 0.22 } * alpha_scale),
            );
            c.stroke_rrect(
                rect.x,
                rect.y,
                rect.w,
                rect.h,
                8.0,
                Color::BRAND_ACCENT.with_alpha(0.75 * alpha_scale),
                1.0,
            );
        }
        ButtonStyle::Danger => {
            let bg = if hovered {
                Color::BRAND_RED
            } else {
                Color::BRAND_RED.with_alpha(0.88)
            };
            c.fill_rrect(rect.x, rect.y, rect.w, rect.h, 8.0, bg.with_alpha(bg.a * alpha_scale));
        }
        ButtonStyle::Ghost => {
            if hovered {
                c.fill_rrect(rect.x, rect.y, rect.w, rect.h, 8.0, theme.control_hover);
            }
        }
        ButtonStyle::Secondary => {
            let bg = if hovered { theme.control_hover } else { theme.control_bg };
            c.fill_rrect(rect.x, rect.y, rect.w, rect.h, 8.0, bg.with_alpha(bg.a * alpha_scale));
            c.stroke_rrect(
                rect.x,
                rect.y,
                rect.w,
                rect.h,
                8.0,
                theme.border.with_alpha(theme.border.a * alpha_scale),
                1.0,
            );
        }
    }

    let fg = match style {
        ButtonStyle::PrimaryGradient | ButtonStyle::Danger => Color::WHITE.with_alpha(alpha_scale),
        ButtonStyle::ToggleActive => {
            if theme.dark {
                Color::rgb(196, 198, 255).with_alpha(alpha_scale)
            } else {
                Color::BRAND_INDIGO.with_alpha(alpha_scale)
            }
        }
        _ => theme.text_primary.with_alpha(alpha_scale),
    };

    let spec = FontSpec::ui(12.5, if style == ButtonStyle::PrimaryGradient { 600 } else { 500 });
    if let Some(g) = glyph {
        if label.is_empty() {
            c.draw_glyph(g, rect.x, rect.y, rect.w, rect.h, 13.5, fg);
        } else {
            let (tw, _) = c.measure_text(label, spec, rect.w - 28.0);
            let total_w = 16.0 + 6.0 + tw;
            let start_x = rect.x + ((rect.w - total_w) * 0.5).max(8.0);
            c.draw_glyph(g, start_x, rect.y, 16.0, rect.h, 12.5, fg);
            c.draw_text(
                label,
                start_x + 21.0,
                rect.y,
                (rect.right() - (start_x + 21.0) - 6.0).max(4.0),
                rect.h,
                spec,
                fg,
                TextAlign::Left,
                VAlign::Center,
            );
        }
    } else {
        c.draw_text(
            label,
            rect.x + 8.0,
            rect.y,
            (rect.w - 16.0).max(4.0),
            rect.h,
            spec,
            fg,
            TextAlign::Center,
            VAlign::Center,
        );
    }

    clicked
}

pub fn draw_switch(
    c: &mut D2dCanvas<'_>,
    theme: &Theme,
    input: &InputState,
    mem: &mut UiMemory,
    x: f32,
    y: f32,
    checked: bool,
    enabled: bool,
) -> bool {
    let w = 42.0;
    let h = 22.0;
    let rect = Rect::new(x, y, w, h);
    let hovered = enabled && mem.active_drag.is_none() && rect.contains(input.mx, input.my);
    if hovered {
        mem.cursor_hand = true;
    }
    let toggled = hovered && input.left_pressed;
    let alpha = if enabled { 1.0 } else { 0.45 };

    if checked {
        if enabled {
            c.fill_brand_rrect(x, y, w, h, h * 0.5);
            if hovered {
                c.fill_rrect(x, y, w, h, h * 0.5, Color::rgba(255, 255, 255, 22));
            }
        } else {
            c.fill_rrect(x, y, w, h, h * 0.5, Color::BRAND_ACCENT.with_alpha(0.4));
        }
    } else {
        let bg = if hovered { theme.control_hover } else { theme.control_bg };
        c.fill_rrect(x, y, w, h, h * 0.5, bg.with_alpha(bg.a * alpha));
        c.stroke_rrect(x, y, w, h, h * 0.5, theme.border_strong.with_alpha(theme.border_strong.a * alpha), 1.0);
    }

    let knob_r = 7.5;
    let knob_x = if checked { x + w - 11.0 } else { x + 11.0 };
    let knob_y = y + h * 0.5;
    let knob_col = if checked {
        Color::WHITE.with_alpha(alpha)
    } else if theme.dark {
        Color::rgb(198, 204, 220).with_alpha(alpha)
    } else {
        Color::rgb(100, 112, 134).with_alpha(alpha)
    };
    c.fill_circle(knob_x, knob_y, knob_r, knob_col);

    toggled
}

pub fn draw_segmented(
    c: &mut D2dCanvas<'_>,
    theme: &Theme,
    input: &InputState,
    mem: &mut UiMemory,
    rect: Rect,
    labels: &[&str],
    selected: usize,
    enabled: bool,
) -> Option<usize> {
    c.fill_rrect(rect.x, rect.y, rect.w, rect.h, 9.0, theme.inset_bg);
    c.stroke_rrect(rect.x, rect.y, rect.w, rect.h, 9.0, theme.border, 1.0);

    let pad = 3.0;
    let item_w = (rect.w - pad * 2.0) / labels.len().max(1) as f32;
    let item_h = rect.h - pad * 2.0;
    let mut clicked = None;

    for (i, label) in labels.iter().enumerate() {
        let ir = Rect::new(rect.x + pad + i as f32 * item_w, rect.y + pad, item_w, item_h);
        let is_sel = i == selected;
        let hov = enabled && mem.active_drag.is_none() && ir.contains(input.mx, input.my);
        if hov {
            mem.cursor_hand = true;
            if input.left_pressed {
                clicked = Some(i);
            }
        }
        if is_sel {
            c.fill_rrect(
                ir.x,
                ir.y,
                ir.w,
                ir.h,
                6.5,
                if theme.dark { theme.card_hover } else { Color::WHITE },
            );
            c.stroke_rrect(ir.x, ir.y, ir.w, ir.h, 6.5, theme.border, 1.0);
        } else if hov {
            c.fill_rrect(ir.x, ir.y, ir.w, ir.h, 6.5, theme.control_bg);
        }
        let fg = if !enabled {
            theme.text_muted
        } else if is_sel {
            theme.text_primary
        } else {
            theme.text_secondary
        };
        c.draw_text(
            label,
            ir.x + 6.0,
            ir.y,
            ir.w - 12.0,
            ir.h,
            FontSpec::ui(12.5, if is_sel { 600 } else { 400 }),
            fg,
            TextAlign::Center,
            VAlign::Center,
        );
    }
    clicked
}

pub fn draw_pill(c: &mut D2dCanvas<'_>, theme: &Theme, rect: Rect, text: &str) {
    c.fill_rrect(rect.x, rect.y, rect.w, rect.h, rect.h * 0.5, theme.pill_bg);
    c.draw_text(
        text,
        rect.x + 6.0,
        rect.y,
        (rect.w - 12.0).max(4.0),
        rect.h,
        FontSpec::ui(11.5, 600),
        theme.pill_text,
        TextAlign::Center,
        VAlign::Center,
    );
}

pub fn draw_icon_badge(c: &mut D2dCanvas<'_>, x: f32, y: f32, size: f32, glyph: &str) {
    let r = size * 0.30;
    c.fill_radial_glow(
        x + size * 0.5,
        y + size * 0.6,
        size * 0.65,
        size * 0.58,
        Color::rgba(99, 102, 241, 68),
        Color::rgba(99, 102, 241, 0),
    );
    c.fill_brand_rrect(x, y, size, size, r);
    c.stroke_rrect(
        x + 0.5,
        y + 0.5,
        size - 1.0,
        size - 1.0,
        r - 0.5,
        Color::rgba(255, 255, 255, 62),
        1.0,
    );
    c.draw_glyph(glyph, x, y, size, size, size * 0.48, Color::WHITE);
}

pub fn draw_status_badge(
    c: &mut D2dCanvas<'_>,
    theme: &Theme,
    x: f32,
    y: f32,
    h: f32,
    text: &str,
    rgb: (u8, u8, u8),
) -> f32 {
    let spec = FontSpec::ui(12.0, 600);
    let (tw, _) = c.measure_text(text, spec, 200.0);
    let w = 26.0 + tw + 12.0;
    let col = Color::rgb(rgb.0, rgb.1, rgb.2);
    c.fill_rrect(x, y, w, h, h * 0.5, col.with_alpha(if theme.dark { 0.18 } else { 0.14 }));
    c.stroke_rrect(x, y, w, h, h * 0.5, col.with_alpha(0.32), 1.0);
    c.fill_circle(x + 13.0, y + h * 0.5, 3.8, col);
    let txt_col = if theme.dark {
        Color::rgb(
            rgb.0.saturating_add(55),
            rgb.1.saturating_add(55),
            rgb.2.saturating_add(55),
        )
    } else {
        col
    };
    c.draw_text(
        text,
        x + 22.0,
        y,
        tw + 6.0,
        h,
        spec,
        txt_col,
        TextAlign::Left,
        VAlign::Center,
    );
    w
}

/// Horizontal slider with optional bipolar center origin, double-click reset, and wheel adjust.
pub fn draw_h_slider(
    c: &mut D2dCanvas<'_>,
    theme: &Theme,
    input: &InputState,
    mem: &mut UiMemory,
    id: u64,
    rect: Rect,
    value: f32,
    min: f32,
    max: f32,
    step: f32,
    default_val: f32,
    bipolar: bool,
    enabled: bool,
) -> Option<f32> {
    let pad = 9.0;
    let track_x = rect.x + pad;
    let track_w = (rect.w - pad * 2.0).max(1.0);
    let cy = rect.y + rect.h * 0.5;
    let hit = Rect::new(rect.x, rect.y - 2.0, rect.w, rect.h + 4.0);
    let hovered = enabled && (mem.active_drag.is_none() || mem.active_drag == Some(id)) && hit.contains(input.mx, input.my);

    if hovered {
        mem.cursor_hand = true;
    }

    let mut next_val: Option<f32> = None;
    if enabled {
        if hovered && input.double_clicked {
            next_val = Some(default_val);
            mem.active_drag = None;
        } else if hovered && input.left_pressed {
            mem.active_drag = Some(id);
            let t = ((input.mx - track_x) / track_w).clamp(0.0, 1.0);
            next_val = Some(min + (max - min) * t);
        } else if mem.active_drag == Some(id) && input.left_down {
            let t = ((input.mx - track_x) / track_w).clamp(0.0, 1.0);
            next_val = Some(min + (max - min) * t);
        } else if hovered && input.wheel_y.abs() > 0.0 {
            let delta = if input.wheel_y > 0.0 { step } else { -step };
            next_val = Some((value + delta).clamp(min, max));
        }
    }

    let shown = next_val.unwrap_or(value).clamp(min, max);
    let frac = ((shown - min) / (max - min).max(1e-6)).clamp(0.0, 1.0);
    let kx = track_x + track_w * frac;
    let alpha = if enabled { 1.0 } else { 0.4 };

    // Background rail
    c.draw_line(
        track_x,
        cy,
        track_x + track_w,
        cy,
        theme.track_bg.with_alpha(theme.track_bg.a * alpha),
        4.0,
    );

    // Zero tick for bipolar sliders
    if bipolar && min < 0.0 && max > 0.0 {
        let zero_x = track_x + track_w * ((0.0 - min) / (max - min));
        c.fill_rect(zero_x - 0.75, cy - 6.0, 1.5, 12.0, theme.border_strong);
        if (kx - zero_x).abs() > 1.0 {
            let (a, b) = if kx >= zero_x { (zero_x, kx) } else { (kx, zero_x) };
            c.draw_grad_line(
                a,
                cy,
                b,
                cy,
                &[
                    (0.0, Color::BRAND_CYAN.with_alpha(alpha)),
                    (1.0, Color::BRAND_PURPLE.with_alpha(alpha)),
                ],
                4.0,
            );
        }
    } else if frac > 0.002 {
        c.draw_grad_line(
            track_x,
            cy,
            kx,
            cy,
            &[
                (0.0, Color::BRAND_CYAN.with_alpha(alpha)),
                (1.0, Color::BRAND_PURPLE.with_alpha(alpha)),
            ],
            4.0,
        );
    }

    // Thumb
    let active = mem.active_drag == Some(id);
    if (hovered || active) && enabled {
        c.fill_circle(kx, cy, 11.5, Color::BRAND_ACCENT.with_alpha(0.28));
    }
    let r = if active { 7.5 } else if hovered { 7.0 } else { 6.2 };
    c.fill_circle(kx, cy, r + 1.2, Color::BRAND_ACCENT.with_alpha(0.9 * alpha));
    c.fill_circle(kx, cy, r - 0.8, Color::WHITE.with_alpha(alpha));

    next_val
}

/// Vertical EQ fader (-12..+12 dB) with center-origin gradient fill, double-click reset to 0 dB, and mouse wheel step.
pub fn draw_v_slider(
    c: &mut D2dCanvas<'_>,
    theme: &Theme,
    input: &InputState,
    mem: &mut UiMemory,
    id: u64,
    rect: Rect,
    value: f32,
    min: f32,
    max: f32,
    enabled: bool,
) -> Option<f32> {
    let pad = 10.0;
    let cx = rect.x + rect.w * 0.5;
    let top_y = rect.y + pad;
    let bot_y = rect.bottom() - pad;
    let span = (bot_y - top_y).max(1.0);

    let hovered = enabled && (mem.active_drag.is_none() || mem.active_drag == Some(id)) && rect.contains(input.mx, input.my);
    if hovered {
        mem.cursor_hand = true;
    }

    let mut next_val = None;
    if enabled {
        if hovered && input.double_clicked {
            next_val = Some(0.0);
            mem.active_drag = None;
        } else if hovered && input.left_pressed {
            mem.active_drag = Some(id);
            let t = ((bot_y - input.my) / span).clamp(0.0, 1.0);
            next_val = Some(min + (max - min) * t);
        } else if mem.active_drag == Some(id) && input.left_down {
            let t = ((bot_y - input.my) / span).clamp(0.0, 1.0);
            next_val = Some(min + (max - min) * t);
        } else if hovered && input.wheel_y.abs() > 0.0 {
            let delta = if input.wheel_y > 0.0 { 0.5 } else { -0.5 };
            next_val = Some((value + delta).clamp(min, max));
        }
    }

    let shown = next_val.unwrap_or(value).clamp(min, max);
    let frac = ((shown - min) / (max - min).max(1e-6)).clamp(0.0, 1.0);
    let ky = bot_y - span * frac;
    let zero_y = bot_y - span * ((0.0 - min) / (max - min));
    let alpha = if enabled { 1.0 } else { 0.4 };

    // Rail
    c.draw_line(cx, top_y, cx, bot_y, theme.track_bg.with_alpha(theme.track_bg.a * alpha), 4.0);
    // Subtle 0 dB center mark
    c.draw_line(cx - 8.0, zero_y, cx + 8.0, zero_y, theme.border_strong.with_alpha(0.6), 1.0);

    // Active fill from 0 dB to knob
    if (ky - zero_y).abs() > 1.0 {
        let (c0, c1) = if ky < zero_y {
            (Color::BRAND_CYAN.with_alpha(alpha), Color::BRAND_INDIGO.with_alpha(alpha))
        } else {
            (Color::BRAND_INDIGO.with_alpha(alpha), Color::BRAND_PURPLE.with_alpha(alpha))
        };
        c.draw_grad_line(cx, ky, cx, zero_y, &[(0.0, c0), (1.0, c1)], 4.2);
    }

    let active = mem.active_drag == Some(id);
    if (hovered || active) && enabled {
        c.fill_circle(cx, ky, 12.0, Color::BRAND_ACCENT.with_alpha(0.28));
    }
    let r = if active { 7.8 } else if hovered { 7.2 } else { 6.5 };
    c.fill_circle(cx, ky, r + 1.2, Color::BRAND_ACCENT.with_alpha(0.95 * alpha));
    c.fill_circle(cx, ky, r - 0.8, Color::WHITE.with_alpha(alpha));

    next_val
}

pub fn draw_dropdown(
    c: &mut D2dCanvas<'_>,
    theme: &Theme,
    input: &InputState,
    mem: &mut UiMemory,
    id: u64,
    rect: Rect,
    current_label: &str,
    options: Vec<DropdownOption>,
    enabled: bool,
) -> Option<String> {
    let hovered = enabled && mem.active_drag.is_none() && rect.contains(input.mx, input.my);
    if hovered {
        mem.cursor_hand = true;
    }
    let is_open = mem.open_dropdown.as_ref().map(|d| d.id) == Some(id);

    if hovered && input.left_pressed {
        if is_open {
            mem.open_dropdown = None;
        } else {
            mem.open_dropdown = Some(DropdownPopup {
                id,
                anchor: rect,
                options,
            });
        }
        mem.want_repaint = true;
    }

    let bg = if is_open || hovered {
        theme.control_hover
    } else {
        theme.control_bg
    };
    let border = if is_open {
        Color::BRAND_ACCENT
    } else {
        theme.border
    };
    c.fill_rrect(rect.x, rect.y, rect.w, rect.h, 8.0, bg);
    c.stroke_rrect(rect.x, rect.y, rect.w, rect.h, 8.0, border, 1.0);
    let fg = if enabled {
        theme.text_primary
    } else {
        theme.text_muted
    };
    c.draw_text(
        current_label,
        rect.x + 11.0,
        rect.y,
        (rect.w - 34.0).max(4.0),
        rect.h,
        FontSpec::ui(12.5, 400),
        fg,
        TextAlign::Left,
        VAlign::Center,
    );
    c.draw_glyph(
        Glyphs::CHEVRON_DOWN,
        rect.right() - 26.0,
        rect.y,
        22.0,
        rect.h,
        10.0,
        theme.text_secondary,
    );

    if let Some((res_id, ref val)) = mem.selected_dropdown_result {
        if res_id == id {
            return Some(val.clone());
        }
    }
    None
}

pub fn draw_dropdown_overlay(
    c: &mut D2dCanvas<'_>,
    theme: &Theme,
    input: &InputState,
    mem: &mut UiMemory,
    win_h: f32,
) {
    let Some(dd) = mem.open_dropdown.clone() else {
        return;
    };
    let rect = dropdown_popup_rect(&dd, win_h);
    // Soft shadow
    c.fill_rrect(
        rect.x - 2.0,
        rect.y + 4.0,
        rect.w + 4.0,
        rect.h + 4.0,
        12.0,
        Color::rgba(0, 0, 0, if theme.dark { 120 } else { 42 }),
    );
    c.fill_rrect(rect.x, rect.y, rect.w, rect.h, 10.0, theme.popup_bg);
    c.stroke_rrect(rect.x, rect.y, rect.w, rect.h, 10.0, theme.border_strong, 1.0);

    c.push_clip(rect.x + 2.0, rect.y + 2.0, rect.w - 4.0, rect.h - 4.0);
    let item_h = 32.0;
    for (i, opt) in dd.options.iter().enumerate() {
        let ir = Rect::new(rect.x + 4.0, rect.y + 4.0 + i as f32 * item_h, rect.w - 8.0, item_h);
        let hov = ir.contains(input.mx, input.my);
        if hov {
            mem.cursor_hand = true;
            c.fill_rrect(ir.x, ir.y, ir.w, ir.h, 6.0, theme.control_hover);
        } else if opt.selected {
            c.fill_rrect(ir.x, ir.y, ir.w, ir.h, 6.0, Color::BRAND_ACCENT.with_alpha(0.16));
        }
        if opt.selected {
            c.fill_rrect(ir.x + 2.0, ir.y + 7.0, 3.0, ir.h - 14.0, 1.5, Color::BRAND_ACCENT);
        }
        c.draw_text(
            &opt.label,
            ir.x + 12.0,
            ir.y,
            (ir.w - 30.0).max(4.0),
            ir.h,
            FontSpec::ui(12.5, if opt.selected { 600 } else { 400 }),
            theme.text_primary,
            TextAlign::Left,
            VAlign::Center,
        );
        if opt.selected {
            c.draw_glyph(
                Glyphs::CHECK,
                ir.right() - 24.0,
                ir.y,
                18.0,
                ir.h,
                11.0,
                Color::BRAND_ACCENT,
            );
        }
    }
    c.pop_clip();
}

pub fn draw_level_meter(c: &mut D2dCanvas<'_>, theme: &Theme, rect: Rect, level: f32) {
    let r = rect.h * 0.5;
    c.fill_rrect(rect.x, rect.y, rect.w, rect.h, r, theme.track_bg);
    let clamped = level.clamp(0.0, 1.0);
    if clamped > 0.01 {
        let fw = (rect.w * clamped).max(rect.h);
        c.fill_grad_rrect(
            rect.x,
            rect.y,
            fw,
            rect.h,
            r,
            (rect.x, rect.y),
            (rect.right(), rect.y),
            &[
                (0.0, Color::BRAND_CYAN),
                (0.65, Color::BRAND_INDIGO),
                (1.0, Color::BRAND_PURPLE),
            ],
        );
    }
}

pub fn draw_mini_curve(c: &mut D2dCanvas<'_>, rect: Rect, gains: &[f32]) {
    if gains.len() < 2 {
        return;
    }
    let mid_y = rect.y + rect.h * 0.5;
    c.draw_line(rect.x, mid_y, rect.right(), mid_y, Color::rgba(255, 255, 255, 26), 1.0);
    let mut pts = Vec::with_capacity(gains.len());
    let span = (gains.len() - 1) as f32;
    for (i, &g) in gains.iter().enumerate() {
        let x = rect.x + rect.w * (i as f32 / span);
        let y = mid_y - (g / 12.0).clamp(-1.0, 1.0) * (rect.h * 0.42);
        pts.push((x, y));
    }
    c.draw_grad_polyline(
        &pts,
        (rect.x, mid_y),
        (rect.right(), mid_y),
        &[(0.0, Color::BRAND_CYAN), (1.0, Color::BRAND_PURPLE)],
        2.0,
    );
}
