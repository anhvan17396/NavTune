//! The equalizer page: presets, the graph, and ten faders or freely placed filters.

use navtune_core::audio::FREQUENCIES;
use navtune_core::model::sound::MAX_PARAMETRIC_BANDS;
use navtune_core::model::{EQBand, EQMode, FilterKind, tr};

use crate::format;
use crate::gfx::{FontSpec, TextAlign};
use crate::state::{AppState, Range};
use crate::ui::UiAction;
use crate::ui::flyout::draw_transport;
use crate::ui::graph::{GraphKind, draw_frequency_graph};
use crate::ui::icons::Icon;
use crate::ui::pages::PageId;
use crate::ui::preset_strip::draw_preset_strip;
use crate::ui::theme::Color;
use crate::ui::widgets::{ButtonStyle, Choice, Id, Rect, Ui};

const POSITION: Range = Range::new(0.0, 1.0, 0.01, 0.0);

pub fn draw(
    ui: &mut Ui,
    state: &mut AppState,
    page: &mut PageId,
    x: f32,
    mut y: f32,
    w: f32,
) -> (f32, Option<UiAction>) {
    let enabled = state.is_on();
    let mut action = None;

    let modes = [tr("Đồ hoạ 10 băng", "Graphic (10-band)"), tr("Tham số (nâng cao)", "Parametric")];
    let mode = (state.sound.mode == EQMode::Parametric) as usize;
    if let Some(picked) = ui.segmented(Rect::new(x, y, 276.0, 34.0), &modes, mode, enabled) {
        state.set_eq_mode(if picked == 1 { EQMode::Parametric } else { EQMode::Graphic });
    }
    draw_auto_preset(ui, state, Rect::new(x + 290.0, y, w - 290.0, 34.0));
    y += 44.0;

    let all_width = 94.0;
    draw_preset_strip(ui, state, Rect::new(x, y, w - all_width - 8.0, 32.0));
    let all = Rect::new(x + w - all_width, y + 2.0, all_width, 28.0);
    if ui.button(all, tr("Tất cả…", "All…"), Icon::Presets, ButtonStyle::Ghost, true) {
        *page = PageId::Presets;
    }
    y += 42.0;

    let has_media = state.media.is_some();
    if has_media {
        action = draw_now_playing(ui, state, Rect::new(x, y, w, 52.0));
        y += 62.0;
    }
    if state.sound.mode == EQMode::Graphic {
        let graph_height = if has_media { 150.0 } else { 176.0 };
        draw_frequency_graph(ui, state, Rect::new(x, y, w, graph_height), GraphKind::Full, 11.0);
        y += graph_height + 10.0;
        let card = Rect::new(x, y, w, if has_media { 266.0 } else { 282.0 });
        action = draw_faders(ui, state, card).or(action);
        y = card.bottom();
    } else {
        let card = Rect::new(x, y, w, if has_media { 430.0 } else { 474.0 });
        action = draw_filters(ui, state, card).or(action);
        y = card.bottom();
    }
    (y, action)
}

fn draw_auto_preset(ui: &mut Ui, state: &mut AppState, r: Rect) {
    let theme = ui.theme;
    let enabled = state.is_on();
    let mut x = r.right() - 42.0;
    if ui.switch(x, r.y + 6.0, state.config.auto_preset, enabled) {
        state.set_auto_preset(!state.config.auto_preset);
    }
    let label = tr("Tự chọn preset theo nội dung", "Auto preset by content");
    let width = ui.text_width(label, 12.5, 500, 220.0);
    x -= width + 8.0;
    let color = if enabled { theme.text_primary } else { theme.text_muted };
    ui.label(label, Rect::new(x, r.y, width + 2.0, r.h), 12.5, 500, color);

    let room = x - r.x - 10.0;
    if state.config.auto_preset && room > 60.0 {
        let detected = state.detected_content_text();
        let width = (ui.text_width(detected, 11.5, 600, 160.0) + 32.0).min(room);
        let badge = Rect::new(x - 10.0 - width, r.y + 5.0, width, 24.0);
        ui.fill_rrect(badge.x, badge.y, badge.w, badge.h, 12.0, theme.pill_bg);
        ui.icon(Icon::Wave, Rect::new(badge.x + 7.0, badge.y, 14.0, 24.0), 11.5, Color::BRAND_ACCENT);
        ui.label(detected, Rect::new(badge.x + 24.0, badge.y, width - 30.0, 24.0), 11.5, 600, theme.pill_text);
    }
}

fn draw_now_playing(ui: &mut Ui, state: &mut AppState, r: Rect) -> Option<UiAction> {
    let media = state.media.clone()?;
    let (theme, palette) = (ui.theme, state.visuals.palette);
    let border = if media.is_playing { palette[0].with_alpha(0.46) } else { theme.border };
    ui.draw_glass_card(r.x, r.y, r.w, r.h, 12.0, theme.card_bg, border, theme.dark);
    ui.push_rounded_clip(r.x + 1.0, r.y + 1.0, r.w - 2.0, r.h - 2.0, 11.0);
    let glow = |color: Color, dark: f32, light: f32| {
        (color.with_alpha(if theme.dark { dark } else { light }), color.with_alpha(0.0))
    };
    let (left, right) = (glow(palette[0], 0.28, 0.17), glow(palette[2], 0.22, 0.13));
    let middle = r.center().1;
    ui.fill_radial_glow(r.x + 64.0, middle, 170.0 + state.visuals.bass * 42.0, r.h * 1.5, left.0, left.1);
    ui.fill_radial_glow(r.right() - 80.0, middle, 150.0, r.h * 1.4, right.0, right.1);
    ui.pop_clip();
    ui.draw_album_cover_tile(r.x + 8.0, r.y + 7.0, 38.0, 8.0, palette, Icon::Music);

    let mini = Rect::new(r.right() - 38.0, r.y + 11.0, 30.0, 30.0);
    let next = Rect::new(mini.x - 36.0, r.y + 11.0, 28.0, 30.0);
    let play = Rect::new(next.x - 36.0, r.y + 10.0, 32.0, 32.0);
    let previous = Rect::new(play.x - 32.0, r.y + 11.0, 28.0, 30.0);
    draw_transport(ui, state, previous, play, next, media.is_playing);
    let opens_mini = ui.button(mini, "", Icon::MiniPlayer, ButtonStyle::Secondary, true);

    // Title with a badge right after it, and the artist below.
    let (x, room) = (r.x + 56.0, previous.x - r.x - 70.0);
    let status = if media.is_playing { tr("Đang phát", "Playing") } else { tr("Tạm dừng", "Paused") };
    let badge_text =
        if media.source.is_empty() { status.to_string() } else { format!("{} · {status}", media.source) };
    let badge_width = (ui.text_width(&badge_text, 10.5, 600, 180.0) + 24.0).min(165.0);
    let title_room = (room - badge_width - 10.0).max(60.0);
    let title_width = ui.text_width(&media.title, 13.0, 700, title_room).min(title_room);
    ui.label(&media.title, Rect::new(x, r.y + 7.0, title_room, 19.0), 13.0, 700, theme.text_primary);
    let badge = Rect::new(x + title_width + 8.0, r.y + 8.0, badge_width, 18.0);
    let fill = palette[0].with_alpha(if theme.dark { 0.22 } else { 0.16 });
    ui.fill_rrect(badge.x, badge.y, badge.w, badge.h, 9.0, fill);
    let light = if media.is_playing { Color::BRAND_GREEN } else { theme.text_muted };
    ui.fill_circle(badge.x + 8.0, badge.y + 9.0, 3.0, light);
    let color = match theme.dark {
        true => palette[0].lerp(Color::WHITE, 0.55),
        false => palette[1].lerp(Color::rgb(15, 23, 42), 0.35),
    };
    ui.label(&badge_text, Rect::new(badge.x + 15.0, badge.y, badge.w - 20.0, 18.0), 10.5, 600, color);
    let detail = if media.artist.is_empty() { state.active_device_name() } else { &media.artist };
    ui.label(detail, Rect::new(x, r.y + 28.0, room, 16.0), 11.5, 400, theme.text_secondary);
    opens_mini.then_some(UiAction::ToggleMiniPlayer)
}

/// Icon, title, a hint next to it, and the preset's name on the right.
fn draw_card_header(ui: &mut Ui, state: &AppState, card: Rect, icon: Icon, title: &str, hint: &str) {
    let theme = ui.theme;
    ui.card(card);
    ui.icon_badge(icon, card.x + 14.0, card.y + 12.0, 26.0);
    let title_width = ui.text_width(title, 14.0, 600, 240.0) + 2.0;
    let x = card.x + 48.0;
    ui.label(title, Rect::new(x, card.y + 12.0, title_width, 26.0), 14.0, 600, theme.text_primary);
    let preset = state.current_preset_name();
    let pill_width = (ui.text_width(&preset, 11.5, 600, 160.0) + 22.0).max(56.0);
    let pill = Rect::new(card.right() - 14.0 - pill_width, card.y + 13.0, pill_width, 24.0);
    ui.pill(pill, &preset);
    let hint_x = x + title_width + 12.0;
    ui.label(hint, Rect::new(hint_x, card.y + 13.0, pill.x - hint_x - 10.0, 26.0), 11.0, 400, theme.text_muted);
}

fn draw_faders(ui: &mut Ui, state: &mut AppState, card: Rect) -> Option<UiAction> {
    let theme = ui.theme;
    let enabled = state.is_on();
    draw_card_header(
        ui,
        state,
        card,
        Icon::Equalizer,
        tr("Bộ chỉnh âm 10 băng", "10-band equalizer"),
        tr("Nhấp đúp thanh trượt để đưa về 0 dB", "Double-click a slider to reset it to 0 dB"),
    );
    let (top, height) = (card.y + 44.0, card.h - 102.0);
    for (text, y) in [("+12", top + 20.0), ("0", top + height * 0.5 - 9.0), ("-12", top + height - 38.0)] {
        ui.label(text, Rect::new(card.x + 12.0, y, 28.0, 14.0), 10.0, 500, theme.text_muted);
    }
    let width = (card.w - 54.0) / 10.0;
    for (i, frequency) in FREQUENCIES.iter().enumerate() {
        let x = card.x + 40.0 + i as f32 * width;
        let gain = state.sound.gains[i];
        let is_zero = gain.abs() < 0.05;
        let color = if enabled && !is_zero { Color::BRAND_ACCENT } else { theme.text_secondary };
        let spec = FontSpec::ui(11.0, if is_zero { 400 } else { 600 });
        ui.text(&format::signed(gain), Rect::new(x, top, width, 16.0), spec, color, TextAlign::Center);
        let fader = Rect::new(x + (width - 30.0) * 0.5, top + 18.0, 30.0, height - 40.0);
        if let Some(value) = ui.fader(Id::Gain(i), fader, gain, enabled) {
            state.set_gain(i, value);
        }
        let color = if enabled { theme.text_primary } else { theme.text_muted };
        let label = Rect::new(x, top + height - 20.0, width, 18.0);
        ui.text(&format::short_frequency(*frequency), label, FontSpec::ui(11.5, 600), color, TextAlign::Center);
    }
    draw_footer(ui, state, card)
}

/// Preamp, reset and save.
fn draw_footer(ui: &mut Ui, state: &mut AppState, card: Rect) -> Option<UiAction> {
    let theme = ui.theme;
    let enabled = state.is_on();
    let (x, y) = (card.x + 14.0, card.bottom() - 48.0);
    ui.separator(x, card.right() - 14.0, y - 6.0);
    let save = Rect::new(card.right() - 14.0 - 148.0, y + 3.0, 148.0, 30.0);
    let reset = Rect::new(save.x - 102.0, y + 3.0, 94.0, 30.0);
    if ui.button(reset, tr("Đặt lại", "Reset"), Icon::Reset, ButtonStyle::Secondary, enabled) {
        state.reset_eq();
    }
    let label = tr("Âm lượng đầu vào", "Preamp");
    let width = ui.text_width(label, 12.5, 500, 140.0);
    let color = if enabled { theme.text_primary } else { theme.text_muted };
    ui.label(label, Rect::new(x, y, width + 4.0, 36.0), 12.5, 500, color);
    let slider_x = x + width + 12.0;
    let slider_width = (reset.x - 90.0 - slider_x).clamp(80.0, 260.0);
    let slider = Rect::new(slider_x, y + 7.0, slider_width, 22.0);
    if let Some(value) = ui.slider(Id::Preamp, slider, state.sound.preamp, Range::PREAMP, enabled) {
        state.set_preamp(value);
    }
    ui.pill(Rect::new(slider.right() + 10.0, y + 6.0, 64.0, 24.0), &format::decibels(state.sound.preamp));
    ui.button(save, tr("Lưu preset…", "Save preset…"), Icon::Save, ButtonStyle::Secondary, enabled)
        .then_some(UiAction::SavePreset)
}

fn draw_filters(ui: &mut Ui, state: &mut AppState, card: Rect) -> Option<UiAction> {
    let theme = ui.theme;
    let enabled = state.is_on();
    draw_card_header(
        ui,
        state,
        card,
        Icon::Dial,
        tr("EQ tham số", "Parametric EQ"),
        tr("Kéo điểm trên biểu đồ · Nhấp đúp để về 0 dB", "Drag points on the graph · Double-click to zero"),
    );
    let graph = Rect::new(card.x + 14.0, card.y + 46.0, card.w - 28.0, card.h - 266.0);
    draw_frequency_graph(ui, state, graph, GraphKind::Editor, 10.0);

    let mut chip = Rect::new(graph.x, graph.bottom() + 10.0, 44.0, 36.0);
    let selected = state.selected_band().map(|b| b.id);
    let bands: Vec<EQBand> = state.sound.bands.clone();
    for (i, band) in bands.iter().enumerate() {
        let hovered = ui.hover(chip, enabled);
        if hovered && ui.input.pressed {
            state.selected_band_id = Some(band.id);
        }
        let opacity = if !enabled { 0.4 } else if band.enabled { 1.0 } else { 0.55 };
        let (number, frequency) = if selected == Some(band.id) {
            ui.fill_brand_rrect(chip.x, chip.y, chip.w, chip.h, 8.0);
            (Color::WHITE, Color::WHITE.with_alpha(0.9))
        } else {
            let fill = if hovered { theme.control_hover } else { theme.control_bg };
            ui.fill_rrect(chip.x, chip.y, chip.w, chip.h, 8.0, fill);
            (theme.text_primary.with_alpha(opacity), theme.text_secondary.with_alpha(opacity))
        };
        let row = |y: f32, h: f32| Rect::new(chip.x, chip.y + y, chip.w, h);
        ui.text(&(i + 1).to_string(), row(3.0, 16.0), FontSpec::ui(11.5, 700), number, TextAlign::Center);
        let text = format::short_frequency(band.frequency);
        ui.text(&text, row(18.0, 15.0), FontSpec::ui(10.0, 400), frequency, TextAlign::Center);
        chip.x += 50.0;
    }
    if bands.len() < MAX_PARAMETRIC_BANDS {
        let add = Rect::new(chip.x + 2.0, chip.y + 3.0, 108.0, 30.0);
        if ui.button(add, tr("Thêm băng", "Add band"), Icon::Add, ButtonStyle::Secondary, enabled) {
            state.add_band();
        }
    }
    draw_inspector(ui, state, Rect::new(graph.x, chip.bottom() + 8.0, graph.w, 104.0));
    draw_footer(ui, state, card)
}

/// Everything about the selected filter.
fn draw_inspector(ui: &mut Ui, state: &mut AppState, r: Rect) {
    let theme = ui.theme;
    let enabled = state.is_on();
    ui.panel(r, 9.0, theme.inset_bg, theme.border);
    let Some(band) = state.selected_band().cloned() else { return };

    let y = r.y + 10.0;
    let kind_label = tr("Kiểu lọc", "Filter type");
    ui.label(kind_label, Rect::new(r.x + 12.0, y, 68.0, 30.0), 12.5, 400, theme.text_secondary);
    let menu = Rect::new(r.x + 80.0, y, 196.0, 30.0);
    let picked = ui.dropdown(Id::BandKind, menu, band.kind.title(), enabled, || {
        FilterKind::ALL.iter().map(|k| Choice::new(k.title(), k.title(), *k == band.kind)).collect()
    });
    if let Some(kind) = picked.and_then(|title| FilterKind::ALL.into_iter().find(|k| k.title() == title)) {
        state.update_band(band.id, |b| b.kind = kind);
    }
    ui.label(tr("Bật", "On"), Rect::new(r.x + 292.0, y, 32.0, 30.0), 12.5, 400, theme.text_primary);
    if ui.switch(r.x + 324.0, y + 4.0, band.enabled, enabled) {
        state.update_band(band.id, |b| b.enabled = !b.enabled);
    }
    let remove = Rect::new(r.right() - 110.0, y, 98.0, 30.0);
    let can_remove = enabled && state.sound.bands.len() > 1;
    if ui.button(remove, tr("Xoá băng", "Remove"), Icon::Delete, ButtonStyle::Secondary, can_remove) {
        state.remove_band(band.id);
    }

    // Frequency and width move in equal ratios, so their sliders run from 0 to 1.
    let width = (r.w - 60.0) / 3.0;
    let column = |i: usize| Rect::new(r.x + 12.0 + i as f32 * (width + 18.0), r.y + 48.0, width, 20.0);
    let mut field = |i: usize, title: &str, text: &str, pill_width: f32, slider: (Id, f32, Range, bool)| {
        let c = column(i);
        ui.label(title, Rect { w: c.w - pill_width - 4.0, ..c }, 12.0, 500, theme.text_primary);
        ui.pill(Rect::new(c.right() - pill_width, c.y, pill_width, 20.0), text);
        let (id, value, range, is_enabled) = slider;
        ui.slider(id, Rect::new(c.x, c.y + 24.0, c.w, 22.0), value, range, is_enabled)
    };
    let position = ((band.frequency / 20.0).log10() / 3.0) as f32;
    let range = Range { default: 0.566, ..POSITION };
    let text = format::frequency(band.frequency);
    let slider = (Id::BandFrequency, position, range, enabled);
    if let Some(t) = field(0, tr("Tần số", "Frequency"), &text, 72.0, slider) {
        let frequency = (20.0 * 10.0_f64.powf(t as f64 * 3.0)).round();
        state.update_band(band.id, |b| b.frequency = frequency);
    }
    let slider = (Id::BandGain, band.gain, Range::GAIN, enabled && band.kind.has_gain());
    if let Some(gain) = field(1, tr("Mức", "Gain"), &format::decibels(band.gain), 66.0, slider) {
        let range = Range::GAIN;
        state.update_band(band.id, |b| b.gain = format::snap(gain, range.step, range.min, range.max));
    }
    let position = (band.q / 0.2).ln() / 60.0_f64.ln();
    let range = Range { default: 0.393, ..POSITION };
    let slider = (Id::BandWidth, position as f32, range, enabled);
    if let Some(t) = field(2, tr("Độ rộng (Q)", "Width (Q)"), &format!("{:.2}", band.q), 50.0, slider) {
        let q = (0.2 * 60.0_f64.powf(t as f64) * 100.0).round() / 100.0;
        state.update_band(band.id, |b| b.q = q);
    }
}
