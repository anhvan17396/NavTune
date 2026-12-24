//! The panel under the menu bar icon.

use navtune_core::audio::MediaCommand;
use navtune_core::model::tr;

use crate::format;
use crate::gfx::{FontSpec, TextAlign, VAlign};
use crate::state::{AppState, Effect};
use crate::ui::UiAction;
use crate::ui::graph::{GraphKind, draw_frequency_graph};
use crate::ui::icons::Icon;
use crate::ui::preset_strip::draw_preset_strip;
use crate::ui::theme::{Color, ThemeStyle};
use crate::ui::widgets::{ButtonStyle, Choice, Id, Rect, Ui};

pub const FLYOUT_WIDTH: f32 = 368.0;
const PAD: f32 = 16.0;

pub fn flyout_height(state: &AppState) -> f32 {
    let mut height = 436.0;
    if state.media.is_some() {
        height += 50.0;
    }
    if state.issue.is_some() {
        height += 42.0;
    }
    if state.config.auto_preset {
        height += 12.0;
    }
    if state.quick_mute_apps().next().is_some() {
        height += 54.0;
    }
    height
}

pub fn draw_flyout(ui: &mut Ui, state: &mut AppState) -> Option<UiAction> {
    let (theme, w, h) = (ui.theme, ui.width, ui.height);
    ui.clear(theme.card_bg);
    let cover = ui.sync_album_art(state.media_revision, state.cover());
    state.step_visuals(cover);

    let style = state.theme_style();
    if state.config.dynamic_background && style != ThemeStyle::Minimal {
        let strength = if state.has_playing_media() { 0.85 } else { 0.45 } * style.glow_multiplier();
        let (palette, bass) = (state.visuals.palette, state.visuals.bass);
        ui.draw_ambient_backdrop(0.0, 0.0, w, h, 0.0, palette, bass, theme.dark, strength);
        let veil = if theme.dark { theme.card_bg.with_alpha(0.68) } else { Color::rgba(255, 255, 255, 190) };
        ui.fill_rect(0.0, 0.0, w, h, veil);
    }

    let width = w - PAD * 2.0;
    let enabled = state.is_on();
    let text_color = if enabled { theme.text_primary } else { theme.text_muted };
    let switch_x = w - PAD - 42.0;
    let mut y = 14.0;

    ui.draw_brand_icon(PAD, y, 30.0, enabled);
    ui.label("NavTune", Rect::new(PAD + 38.0, y - 1.0, 150.0, 18.0), 14.5, 700, theme.text_primary);
    let device_icon = Icon::for_device(state.active_device.as_ref());
    ui.icon(device_icon, Rect::new(PAD + 38.0, y + 17.0, 14.0, 15.0), 10.5, theme.text_secondary);
    let device_rect = Rect::new(PAD + 54.0, y + 16.0, width - 110.0, 16.0);
    ui.label(state.active_device_name(), device_rect, 11.5, 400, theme.text_secondary);
    if ui.switch(switch_x, y + 4.0, enabled, true) {
        state.set_is_on(!enabled);
    }
    y += 42.0;

    if state.media.is_some() {
        draw_now_playing(ui, state, Rect::new(PAD, y, width, 42.0));
        y += 50.0;
    }
    if let Some(issue) = state.issue_text() {
        ui.fill_rrect(PAD, y, width, 34.0, 7.0, Color::BRAND_AMBER.with_alpha(0.15));
        ui.draw_text(
            &issue,
            PAD + 8.0,
            y + 3.0,
            width - 16.0,
            28.0,
            FontSpec::ui_wrap(10.5, 500),
            Color::BRAND_AMBER,
            TextAlign::Left,
            VAlign::Center,
        );
        y += 42.0;
    }

    // Graph with the preset's name and a status light.
    let graph = Rect::new(PAD, y, width, 74.0);
    draw_frequency_graph(ui, state, graph, GraphKind::Small, 9.0);
    let name = state.current_preset_name();
    let badge = Rect::new(graph.x + 8.0, graph.y + 7.0, ui.text_width(&name, 11.0, 600, 160.0) + 14.0, 20.0);
    ui.fill_rrect(badge.x, badge.y, badge.w, badge.h, 6.0, Color::rgba(12, 16, 32, 195));
    ui.text(&name, badge, FontSpec::ui(11.0, 600), Color::WHITE, TextAlign::Center);
    ui.fill_circle(graph.right() - 12.0, graph.y + 14.0, 4.0, state.status_color());
    y += 84.0;

    draw_preset_strip(ui, state, Rect::new(PAD, y, width, 28.0));
    y += 38.0;

    let auto_label = tr("Tự chọn preset theo nội dung", "Auto preset by content");
    ui.label(auto_label, Rect::new(PAD, y, width - 54.0, 22.0), 12.5, 500, text_color);
    if ui.switch(switch_x, y, state.config.auto_preset, enabled) {
        state.set_auto_preset(!state.config.auto_preset);
    }
    if state.config.auto_preset {
        let detected = Rect::new(PAD, y + 21.0, width - 54.0, 14.0);
        ui.label(state.detected_content_text(), detected, 11.0, 500, Color::BRAND_ACCENT);
        y += 12.0;
    }
    y += 30.0;

    ui.label(tr("Thiết bị", "Device"), Rect::new(PAD, y, 56.0, 30.0), 12.5, 400, theme.text_secondary);
    draw_device_menu(ui, state, Rect::new(PAD + 58.0, y, width - 58.0, 30.0));
    y += 40.0;

    for (effect, icon, title) in [
        (Effect::Bass, Icon::Bass, "Bass"),
        (Effect::Boost, Icon::Volume, tr("Tăng âm lượng", "Volume boost")),
    ] {
        let value = state.effect(effect);
        ui.icon(icon, Rect::new(PAD, y, 16.0, 20.0), 12.5, Color::BRAND_ACCENT);
        ui.label(title, Rect::new(PAD + 22.0, y, 140.0, 20.0), 12.5, 500, text_color);
        ui.pill(Rect::new(w - PAD - 60.0, y, 60.0, 20.0), &format::decibels(value));
        let slider = Rect::new(PAD - 2.0, y + 22.0, width + 4.0, 20.0);
        if let Some(value) = ui.slider(Id::Effect(effect), slider, value, effect.range(), enabled) {
            state.set_effect(effect, value);
        }
        y += 48.0;
    }

    let compare_label = tr("Nghe bản gốc (so sánh)", "Original sound (compare)");
    ui.label(compare_label, Rect::new(PAD, y, width - 54.0, 22.0), 12.5, 400, text_color);
    if ui.switch(switch_x, y, state.bypass, enabled) {
        state.set_bypass(!state.bypass);
    }
    y += 32.0;

    if state.quick_mute_apps().next().is_some() {
        draw_quick_mute(ui, state, Rect::new(PAD, y, width, 46.0));
        y += 54.0;
    }

    ui.separator(PAD, w - PAD, y + 2.0);
    y += 12.0;
    let open = Rect::new(PAD, y, 126.0, 32.0);
    let mini = Rect::new(PAD + 134.0, y, 92.0, 32.0);
    let quit = Rect::new(w - PAD - 76.0, y, 76.0, 32.0);
    let mut action = None;
    if ui.button(open, tr("Mở NavTune", "Open NavTune"), None, ButtonStyle::Primary, true) {
        action = Some(UiAction::OpenMainWindow);
    }
    if ui.button(mini, "Mini", Icon::MiniPlayer, ButtonStyle::Secondary, true) {
        action = Some(UiAction::ToggleMiniPlayer);
    }
    if ui.button(quit, tr("Thoát", "Quit"), None, ButtonStyle::Secondary, true) {
        action = Some(UiAction::Quit);
    }
    action
}

fn draw_now_playing(ui: &mut Ui, state: &mut AppState, r: Rect) {
    let Some(media) = state.media.clone() else { return };
    let (theme, palette) = (ui.theme, state.visuals.palette);
    let fill = if theme.dark { Color::rgba(255, 255, 255, 14) } else { Color::rgba(15, 23, 42, 10) };
    let border = if media.is_playing { palette[0].with_alpha(0.38) } else { theme.border };
    ui.panel(r, 9.0, fill, border);
    ui.draw_album_cover_tile(r.x + 5.0, r.y + 5.0, 32.0, 7.0, palette, Icon::Music);

    let next = Rect::new(r.right() - 28.0, r.y + 8.0, 24.0, 26.0);
    let play = Rect::new(next.x - 28.0, r.y + 7.0, 26.0, 28.0);
    let previous = Rect::new(play.x - 26.0, r.y + 8.0, 24.0, 26.0);
    draw_transport(ui, state, previous, play, next, media.is_playing);

    let (x, width) = (r.x + 44.0, previous.x - r.x - 50.0);
    ui.label(&media.title, Rect::new(x, r.y + 5.0, width, 17.0), 12.0, 600, theme.text_primary);
    let detail: Vec<&str> =
        [media.artist.as_str(), media.source.as_str()].into_iter().filter(|text| !text.is_empty()).collect();
    ui.label(&detail.join(" · "), Rect::new(x, r.y + 22.0, width, 14.0), 10.5, 400, theme.text_secondary);
}

/// Previous, play or pause, and next.
pub fn draw_transport(ui: &mut Ui, state: &mut AppState, previous: Rect, play: Rect, next: Rect, is_playing: bool) {
    let play_icon = if is_playing { Icon::Pause } else { Icon::Play };
    for (r, icon, style, command) in [
        (previous, Icon::Previous, ButtonStyle::Ghost, MediaCommand::Previous),
        (play, play_icon, ButtonStyle::Primary, MediaCommand::TogglePlayPause),
        (next, Icon::Next, ButtonStyle::Ghost, MediaCommand::Next),
    ] {
        if ui.button(r, "", icon, style, true) {
            state.media_command(command);
        }
    }
}

fn draw_device_menu(ui: &mut Ui, state: &mut AppState, r: Rect) {
    let preferred = state.config.preferred_device_id.as_deref();
    let follow = tr("Theo thiết bị mặc định của macOS", "Follow the macOS default device");
    let current = match preferred {
        None => follow,
        Some(id) => {
            state.devices.iter().find(|d| d.id == id).map_or(state.active_device_name(), |d| d.name.as_str())
        }
    };
    let picked = ui.dropdown(Id::Device, r, current, state.is_on(), || {
        let devices = state.devices.iter().enumerate().map(|(i, device)| {
            let choice = Choice::new(&device.id, &device.name, preferred == Some(&device.id));
            if i == 0 { choice.starting_group() } else { choice }
        });
        std::iter::once(Choice::new("", follow, preferred.is_none())).chain(devices).collect()
    });
    if let Some(id) = picked {
        state.set_preferred_device((!id.is_empty()).then_some(id));
    }
}

/// Playing and muted apps; one click silences them on the speakers only.
fn draw_quick_mute(ui: &mut Ui, state: &mut AppState, r: Rect) {
    let theme = ui.theme;
    let title = tr("Tắt tiếng ở loa (livestream vẫn có tiếng)", "Mute on speakers (streams keep the sound)");
    ui.label(title, Rect::new(r.x, r.y, r.w, 16.0), 11.0, 500, theme.text_muted);
    let apps: Vec<_> = state.quick_mute_apps().cloned().collect();
    let mut x = r.x;
    for app in &apps {
        let is_muted = app.is_muted();
        let width = (ui.text_width(&app.name, 11.5, 500, 100.0) + 48.0).min(148.0);
        if x + width > r.right() + 2.0 {
            break;
        }
        let chip = Rect::new(x, r.y + 20.0, width, 26.0);
        x += width + 6.0;
        let hovered = ui.hover(chip, state.is_on());
        if hovered && ui.input.pressed {
            state.set_app_muted(app, !is_muted);
        }
        let (fill, border) = match (is_muted, hovered) {
            (true, _) => (Color::BRAND_RED.with_alpha(0.20), Color::BRAND_RED.with_alpha(0.55)),
            (false, true) => (theme.control_hover, Color::CLEAR),
            (false, false) => (theme.control_bg, Color::CLEAR),
        };
        ui.panel(chip, 13.0, fill, border);
        let opacity = if is_muted { 0.5 } else { 1.0 };
        if !ui.draw_app_icon(app.path.as_deref(), chip.x + 7.0, chip.y + 5.0, 16.0, opacity) {
            ui.icon(Icon::Apps, Rect::new(chip.x + 7.0, chip.y, 16.0, chip.h), 11.0, theme.text_secondary);
        }
        let color = if is_muted { Color::BRAND_RED } else { theme.text_primary };
        ui.label(&app.name, Rect::new(chip.x + 26.0, chip.y, chip.w - 46.0, chip.h), 11.5, 500, color);
        let icon = if is_muted { Icon::Mute } else { Icon::Volume };
        ui.icon(icon, Rect::new(chip.right() - 19.0, chip.y, 14.0, chip.h), 10.0, color);
    }
}
