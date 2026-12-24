//! The presets page: the user's own and the built-in ones.

use navtune_core::model::{Preset, tr};

use crate::gfx::{FontSpec, TextAlign};
use crate::state::AppState;
use crate::ui::UiAction;
use crate::ui::icons::Icon;
use crate::ui::theme::Color;
use crate::ui::widgets::{ButtonStyle, Rect, Ui};

const ROW: f32 = 44.0;

pub fn draw(ui: &mut Ui, state: &mut AppState, x: f32, mut y: f32, w: f32) -> (f32, Option<UiAction>) {
    let theme = ui.theme;
    let mut action = None;
    let save = Rect::new(x, y, 176.0, 32.0);
    let export = Rect::new(x + w - 92.0, y, 92.0, 32.0);
    let import = Rect::new(export.x - 102.0, y, 94.0, 32.0);
    let save_label = tr("Lưu EQ hiện tại…", "Save current EQ…");
    if ui.button(save, save_label, Icon::Add, ButtonStyle::Primary, state.is_on()) {
        action = Some(UiAction::SavePreset);
    }
    if ui.button(import, tr("Nhập…", "Import…"), Icon::Import, ButtonStyle::Secondary, true) {
        action = Some(UiAction::ImportPresets);
    }
    let has_own = !state.config.user_presets.is_empty();
    if ui.button(export, tr("Xuất…", "Export…"), Icon::Export, ButtonStyle::Secondary, has_own) {
        action = Some(UiAction::ExportPresets);
    }
    if let Some(message) = &state.preset_message {
        let r = Rect::new(save.right() + 10.0, y, import.x - save.right() - 20.0, 32.0);
        ui.text(message, r, FontSpec::ui(12.0, 500), theme.text_secondary, TextAlign::Right);
    }
    y += 44.0;

    let heading = |ui: &mut Ui, text: &str, y: f32| {
        ui.label(text, Rect::new(x + 2.0, y, 220.0, 22.0), 13.0, 600, theme.text_secondary);
    };
    heading(ui, tr("Preset của tôi", "My presets"), y);
    y += 26.0;
    if has_own {
        let presets = state.config.user_presets.clone();
        y = draw_list(ui, state, &presets, true, x, y, w, &mut action);
    } else {
        let r = Rect::new(x, y, w, 54.0);
        ui.panel(r, 10.0, theme.card_bg, theme.border);
        let text = tr(
            "Chưa có preset nào. Chỉnh EQ theo ý anh rồi bấm “Lưu EQ hiện tại…”. Nhập được cả file preset xuất từ NavTune trên Windows.",
            "No presets yet. Shape the EQ the way you like, then click “Save current EQ…”. Preset files from NavTune on Windows work too.",
        );
        ui.paragraph(text, Rect::new(x + 14.0, y + 11.0, w - 28.0, 36.0), 12.0, theme.text_secondary);
        y = r.bottom();
    }
    y += 16.0;

    heading(ui, tr("Preset có sẵn", "Built-in presets"), y);
    y += 26.0;
    y = draw_list(ui, state, Preset::built_ins(), false, x, y, w, &mut action);
    (y, action)
}

#[allow(clippy::too_many_arguments)]
fn draw_list(
    ui: &mut Ui,
    state: &mut AppState,
    presets: &[Preset],
    is_own: bool,
    x: f32,
    y: f32,
    w: f32,
    action: &mut Option<UiAction>,
) -> f32 {
    let theme = ui.theme;
    let card = Rect::new(x, y, w, presets.len() as f32 * ROW + 10.0);
    ui.panel(card, 10.0, theme.card_bg, theme.border);
    for (i, preset) in presets.iter().enumerate() {
        let row = Rect::new(x + 6.0, y + 5.0 + i as f32 * ROW, w - 12.0, ROW);
        if let Some(clicked) = draw_preset(ui, state, preset, is_own, row) {
            *action = Some(clicked);
        }
    }
    card.bottom()
}

fn draw_preset(ui: &mut Ui, state: &mut AppState, preset: &Preset, is_own: bool, r: Rect) -> Option<UiAction> {
    let theme = ui.theme;
    let is_current = state.sound.preset_id == preset.id;
    if ui.is_pointer_in(r) {
        ui.fill_rrect(r.x, r.y, r.w, r.h, 7.0, theme.control_bg);
    }
    let middle = r.center().1;
    ui.icon_badge(Icon::for_symbol(&preset.icon), r.x + 8.0, middle - 13.0, 26.0);
    let name = Rect::new(r.x + 44.0, r.y, r.w - 370.0, r.h);
    ui.label(preset.display_name(), name, 13.0, if is_current { 600 } else { 400 }, theme.text_primary);

    let mut action = None;
    let mut button = Rect::new(r.right() - 8.0, middle - 14.0, 30.0, 28.0);
    if is_own {
        button.x -= button.w;
        if ui.button(button, "", Icon::Delete, ButtonStyle::Ghost, true) {
            state.delete_preset(&preset.id);
        }
        button.x -= button.w + 4.0;
        if ui.button(button, "", Icon::Edit, ButtonStyle::Ghost, true) {
            action = Some(UiAction::RenamePreset { id: preset.id.clone(), name: preset.name.clone() });
        }
        button.x -= 6.0;
    }
    button.w = 86.0;
    button.x -= button.w;
    let (label, style) = if is_current {
        (tr("Đang dùng", "Active"), ButtonStyle::Active)
    } else {
        (tr("Dùng", "Use"), ButtonStyle::Secondary)
    };
    if ui.button(button, label, None, style, state.is_on()) && !is_current {
        state.apply_preset(preset);
    }
    if is_current {
        ui.icon(Icon::Check, Rect::new(button.x - 26.0, r.y, 18.0, r.h), 13.0, Color::BRAND_GREEN);
    }
    draw_curve(ui, Rect::new(button.x - 130.0, middle - 12.0, 92.0, 24.0), preset);
    action
}

fn draw_curve(ui: &mut Ui, r: Rect, preset: &Preset) {
    const SAMPLE_RATE: f64 = 48000.0;
    let gains = match &preset.bands {
        None => preset.gains.clone(),
        Some(bands) => {
            let filters: Vec<_> = bands.iter().filter(|b| b.enabled).map(|b| b.to_biquad(SAMPLE_RATE)).collect();
            let level = |frequency| filters.iter().map(|f| f.magnitude_db(frequency, SAMPLE_RATE)).sum::<f64>();
            (0..32).map(|i| level(20.0 * 1000.0_f64.powf(i as f64 / 31.0)) as f32).collect()
        }
    };
    let middle = r.center().1;
    ui.separator(r.x, r.right(), middle);
    let step = r.w / (gains.len().max(2) - 1) as f32;
    let place = |(i, gain): (usize, &f32)| (r.x + step * i as f32, middle - gain / 12.0 * r.h * 0.42);
    let points: Vec<_> = gains.iter().enumerate().map(place).collect();
    let stops = [(0.0, Color::BRAND_CYAN), (1.0, Color::BRAND_PURPLE)];
    ui.draw_grad_polyline(&points, (r.x, middle), (r.right(), middle), &stops, 2.0);
}
