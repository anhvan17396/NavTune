//! The apps page: each app's sound, volume and mute button.

use std::hash::{DefaultHasher, Hash, Hasher};

use navtune_core::model::app_rule::{AppMode, MAX_APP_VOLUME};
use navtune_core::model::{Preset, tr};

use crate::format;
use crate::gfx::{FontSpec, TextAlign};
use crate::state::{AppEntry, AppState, Range};
use crate::ui::icons::Icon;
use crate::ui::theme::Color;
use crate::ui::widgets::{ButtonStyle, Choice, Id, Rect, Ui};

const VOLUME: Range = Range::new(0.0, MAX_APP_VOLUME, 0.05, 1.0);

pub fn draw(ui: &mut Ui, state: &mut AppState, x: f32, mut y: f32, w: f32) -> f32 {
    let theme = ui.theme;
    let intro = Rect::new(x, y, w, 118.0);
    ui.card(intro);
    ui.icon_badge(Icon::Apps, x + 14.0, y + 12.0, 26.0);
    let title = tr("Âm thanh riêng cho từng ứng dụng", "Per-app sound");
    ui.label(title, Rect::new(x + 48.0, y + 12.0, w - 64.0, 26.0), 14.0, 600, theme.text_primary);
    let detail = tr(
        "Mặc định mọi ứng dụng dùng EQ chung. Anh có thể cho một ứng dụng dùng preset riêng, giữ nguyên âm thanh gốc, hoặc chỉnh to nhỏ riêng.",
        "By default every app uses the main EQ. Give an app its own preset, keep its original sound, or make it louder or quieter.",
    );
    ui.paragraph(detail, Rect::new(x + 14.0, y + 45.0, w - 28.0, 34.0), 12.0, theme.text_secondary);
    ui.icon(Icon::Mute, Rect::new(x + 14.0, y + 81.0, 16.0, 16.0), 12.0, Color::BRAND_RED);
    let mute = tr(
        "Tắt tiếng chỉ tắt ở loa, tai nghe của anh. Livestream (OBS) và phần mềm ghi màn hình vẫn thu được tiếng.",
        "Mute only silences your own speakers. Livestreams (OBS) and screen recorders still capture the app.",
    );
    ui.paragraph(mute, Rect::new(x + 36.0, y + 81.0, w - 50.0, 34.0), 12.0, theme.text_secondary);
    y += intro.h + 12.0;

    let apps = state.apps.clone();
    if apps.is_empty() {
        let r = Rect::new(x, y, w, 110.0);
        ui.card(r);
        ui.icon(Icon::Music, Rect::new(x, y + 18.0, w, 34.0), 28.0, theme.text_muted);
        let text = tr(
            "Chưa có ứng dụng nào dùng âm thanh. Mở YouTube, Spotify… rồi quay lại đây.",
            "No apps are using audio yet. Open YouTube, Spotify… and come back here.",
        );
        let text_rect = Rect::new(x + 24.0, y + 58.0, w - 48.0, 24.0);
        ui.text(text, text_rect, FontSpec::ui(12.5, 400), theme.text_secondary, TextAlign::Center);
        return r.bottom();
    }
    for app in &apps {
        draw_app(ui, state, app, Rect::new(x, y, w, 60.0));
        y += 68.0;
    }
    y - 8.0
}

fn draw_app(ui: &mut Ui, state: &mut AppState, app: &AppEntry, r: Rect) {
    let theme = ui.theme;
    let is_muted = app.is_muted();
    let enabled = state.is_on();
    let key = {
        let mut hasher = DefaultHasher::new();
        app.app_id.hash(&mut hasher);
        hasher.finish()
    };
    ui.panel(r, 10.0, theme.card_bg, if is_muted { Color::BRAND_RED.with_alpha(0.7) } else { theme.border });

    let opacity = if is_muted { 0.45 } else { 1.0 };
    let icon = Rect::new(r.x + 14.0, r.y + 14.0, 32.0, 32.0);
    if !ui.draw_app_icon(app.path.as_deref(), icon.x, icon.y, 32.0, opacity) {
        ui.fill_rrect(icon.x, icon.y, icon.w, icon.h, 8.0, theme.control_bg);
        ui.icon(Icon::Apps, icon, 16.0, theme.text_secondary.with_alpha(opacity));
    }

    let pill = Rect::new(r.right() - 66.0, r.y + 18.0, 52.0, 24.0);
    let slider = Rect::new(pill.x - 134.0, r.y + 19.0, 128.0, 22.0);
    let mute = Rect::new(slider.x - 42.0, r.y + 15.0, 36.0, 30.0);
    let sound = Rect::new(mute.x - 168.0, r.y + 15.0, 160.0, 30.0);

    let name = Rect::new(r.x + 58.0, r.y + 11.0, sound.x - r.x - 68.0, 20.0);
    ui.label(&app.name, name, 13.5, 600, theme.text_primary);
    let (status, color) = if is_muted {
        (tr("Đã tắt tiếng ở loa", "Muted on speakers"), Color::BRAND_RED)
    } else if app.is_playing {
        (tr("Đang phát", "Playing"), Color::BRAND_GREEN)
    } else if app.is_running {
        (tr("Đang mở", "Open"), theme.text_secondary)
    } else {
        (tr("Chưa mở", "Not running"), theme.text_muted)
    };
    ui.label(status, Rect { y: r.y + 32.0, h: 16.0, ..name }, 11.5, 500, color);

    draw_sound_menu(ui, state, app, Id::AppSound(key), sound, enabled && !is_muted);
    let (mute_icon, style) =
        if is_muted { (Icon::Mute, ButtonStyle::Danger) } else { (Icon::Volume, ButtonStyle::Secondary) };
    if ui.button(mute, "", mute_icon, style, enabled) {
        state.set_app_muted(app, !is_muted);
    }
    let volume = app.rule.volume;
    if let Some(value) = ui.slider(Id::AppVolume(key), slider, volume, VOLUME, enabled && !app.rule.muted) {
        state.set_app_volume(app, format::snap(value, VOLUME.step, VOLUME.min, VOLUME.max));
    }
    ui.pill(pill, &format::percent(volume));
}

fn draw_sound_menu(ui: &mut Ui, state: &mut AppState, app: &AppEntry, id: Id, r: Rect, enabled: bool) {
    let (main, original) = (tr("EQ chung", "Main EQ"), tr("Âm thanh gốc", "Original sound"));
    let mode = app.rule.mode;
    let own = state.find_preset(&app.rule.preset_id).map_or("—", Preset::display_name);
    let current = match mode {
        AppMode::Main => main,
        AppMode::Original => original,
        AppMode::Preset => own,
    };
    let picked = ui.dropdown(id, r, current, enabled, || {
        let mut choices = vec![
            Choice::new("main", main, mode == AppMode::Main),
            Choice::new("original", original, mode == AppMode::Original),
        ];
        for (i, preset) in state.all_presets().enumerate() {
            let is_selected = mode == AppMode::Preset && preset.id == app.rule.preset_id;
            let choice = Choice::new(format!("preset:{}", preset.id), preset.display_name(), is_selected);
            choices.push(if i == 0 { choice.starting_group() } else { choice });
        }
        choices
    });
    match picked.as_deref() {
        None => {}
        Some("main") => state.set_app_sound(app, AppMode::Main, None),
        Some("original") => state.set_app_sound(app, AppMode::Original, None),
        Some(choice) => state.set_app_sound(app, AppMode::Preset, choice.strip_prefix("preset:")),
    }
}
