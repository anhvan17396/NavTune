//! Presets as a row of chips that scrolls sideways.

use crate::gfx::{FontSpec, TextAlign};
use crate::state::AppState;
use crate::ui::icons::Icon;
use crate::ui::theme::Color;
use crate::ui::widgets::{ButtonStyle, Id, Rect, Ui};

const ARROW: f32 = 24.0;

pub fn draw_preset_strip(ui: &mut Ui, state: &mut AppState, r: Rect) {
    let theme = ui.theme;
    let enabled = state.is_on();
    let is_small = r.h < 30.0;
    let (font, gap) = if is_small { (11.5, 5.0) } else { (12.0, 6.0) };
    let strip = Rect::new(r.x + ARROW + 4.0, r.y, r.w - (ARROW + 4.0) * 2.0, r.h);

    let measure = |ui: &mut Ui, name: &str| (ui.text_width(name, font, 500, 160.0) + 34.0).clamp(56.0, 152.0);
    let widths: Vec<f32> = state.all_presets().map(|p| measure(ui, p.display_name())).collect();
    let max = widths.iter().map(|w| w + gap).sum::<f32>() - gap - strip.w;
    let mut offset = ui.scroll_sideways(Id::PresetStrip, strip, max);

    for (icon, x, is_enabled, step) in [
        (Icon::ChevronLeft, r.x, offset > 1.0, 1.0),
        (Icon::ChevronRight, r.right() - ARROW, offset < max - 1.0, -1.0),
    ] {
        let arrow = Rect::new(x, r.y + 1.0, ARROW, r.h - 2.0);
        if ui.button(arrow, "", icon, ButtonStyle::Secondary, is_enabled) {
            offset = ui.scroll_by(Id::PresetStrip, step * strip.w * 0.6, max);
        }
    }

    ui.push_clip(strip.x, strip.y, strip.w, strip.h);
    let mut chosen = None;
    let mut x = strip.x - offset;
    for (preset, &width) in state.all_presets().zip(&widths) {
        let chip = Rect::new(x, r.y + 1.0, width, r.h - 2.0);
        x += width + gap;
        if chip.right() < strip.x || chip.x > strip.right() {
            continue;
        }
        let is_selected = preset.id == state.sound.preset_id;
        let is_over_strip = ui.is_pointer_in(strip);
        let hovered = is_over_strip && ui.hover(chip, enabled);
        if hovered && ui.input.pressed {
            chosen = Some(preset.clone());
        }
        let radius = chip.h * 0.5;
        if is_selected {
            ui.fill_brand_rrect(chip.x, chip.y, chip.w, chip.h, radius);
        } else {
            let fill = if hovered { theme.control_hover } else { theme.control_bg };
            ui.panel(chip, radius, fill, theme.border);
        }
        let color = match (is_selected, enabled) {
            (true, _) => Color::WHITE,
            (false, true) => theme.text_primary,
            (false, false) => theme.text_muted,
        };
        ui.icon(Icon::for_symbol(&preset.icon), Rect::new(chip.x + 8.0, chip.y, 14.0, chip.h), font - 0.5, color);
        let spec = FontSpec::ui(font, if is_selected { 600 } else { 500 });
        let text_rect = Rect::new(chip.x + 25.0, chip.y, chip.w - 31.0, chip.h);
        ui.text(preset.display_name(), text_rect, spec, color, TextAlign::Left);
    }
    ui.pop_clip();

    if let Some(preset) = chosen {
        state.apply_preset(&preset);
    }
}
