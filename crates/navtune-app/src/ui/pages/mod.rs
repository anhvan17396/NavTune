//! The main window: sidebar, header and one of six pages.

mod apps;
mod devices;
mod effects;
mod equalizer;
mod presets;
mod settings;
mod welcome;

use navtune_core::model::tr;

use crate::gfx::{FontSpec, TextAlign, VAlign};
use crate::state::{AppState, EngineIssue, VERSION};
use crate::ui::UiAction;
use crate::ui::icons::Icon;
use crate::ui::theme::{Color, ThemeStyle};
use crate::ui::widgets::{ButtonStyle, Id, Input, Rect, Ui};

pub const WINDOW_SIZE: (f32, f32) = (980.0, 680.0);
pub const MIN_WINDOW_SIZE: (f32, f32) = (860.0, 580.0);
/// Dragging the part above this moves the window.
pub const HEADER_HEIGHT: f32 = 58.0;
const SIDEBAR_WIDTH: f32 = 212.0;
/// Room for the window's close, minimize and zoom buttons.
const WINDOW_BUTTONS_HEIGHT: f32 = 28.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PageId {
    Equalizer,
    Effects,
    Apps,
    Presets,
    Devices,
    Settings,
}

impl PageId {
    pub const ALL: [PageId; 6] =
        [Self::Equalizer, Self::Effects, Self::Apps, Self::Presets, Self::Devices, Self::Settings];

    pub fn title(self) -> &'static str {
        match self {
            Self::Equalizer => tr("Bộ chỉnh âm", "Equalizer"),
            Self::Effects => tr("Hiệu ứng", "Effects"),
            Self::Apps => tr("Ứng dụng", "Apps"),
            Self::Presets => tr("Preset", "Presets"),
            Self::Devices => tr("Thiết bị", "Devices"),
            Self::Settings => tr("Cài đặt", "Settings"),
        }
    }

    fn icon(self) -> Icon {
        match self {
            Self::Equalizer => Icon::Equalizer,
            Self::Effects => Icon::Effects,
            Self::Apps => Icon::Apps,
            Self::Presets => Icon::Presets,
            Self::Devices => Icon::Devices,
            Self::Settings => Icon::Settings,
        }
    }
}

pub fn draw_main_window(ui: &mut Ui, state: &mut AppState, page: &mut PageId) -> Option<UiAction> {
    let (opaque, input, w, h) = (ui.theme, ui.input, ui.width, ui.height);
    ui.clear(opaque.sidebar_bg);
    let cover = ui.sync_album_art(state.media_revision, state.cover());
    state.step_visuals(cover);

    let style = state.theme_style();
    if state.config.dynamic_background && style != ThemeStyle::Minimal {
        let strength = if state.has_playing_media() { 1.0 } else { 0.58 } * style.glow_multiplier();
        let (palette, bass) = (state.visuals.palette, state.visuals.bass);
        ui.draw_ambient_backdrop(0.0, 0.0, w, h, 0.0, palette, bass, opaque.dark, strength);
        ui.theme = opaque.see_through(style);
        let veil = ui.theme.sidebar_bg;
        ui.fill_rect(0.0, 0.0, SIDEBAR_WIDTH, h, veil);
    }
    let is_welcome_visible = state.is_welcome_visible();
    if is_welcome_visible {
        ui.input = Input::AWAY;
    }

    let mut action = draw_sidebar(ui, state, page);
    let content = Rect::new(SIDEBAR_WIDTH, 0.0, w - SIDEBAR_WIDTH, h);
    let theme = ui.theme;
    // The right and bottom borders and corners lie outside the window.
    let surface = Rect::new(content.x, -12.0, content.w + 12.0, h + 24.0);
    ui.panel(surface, 0.0, theme.content_bg, theme.border);
    action = draw_header(ui, state, *page, Rect::new(content.x, 0.0, content.w, HEADER_HEIGHT)).or(action);
    ui.separator(content.x + 20.0, w - 20.0, HEADER_HEIGHT);

    let view = Rect::new(content.x, HEADER_HEIGHT + 1.0, content.w, h - HEADER_HEIGHT - 1.0);
    action = draw_page(ui, state, page, view).or(action);

    if is_welcome_visible {
        (ui.input, ui.theme) = (input, opaque);
        welcome::draw(ui, state);
    }
    action
}

fn draw_page(ui: &mut Ui, state: &mut AppState, page: &mut PageId, view: Rect) -> Option<UiAction> {
    let id = Id::Page(*page);
    let offset = ui.mem.scroll.get(&id).copied().unwrap_or(0.0);
    let (x, width) = (view.x + 22.0, view.w - 50.0);
    let start = view.y + 14.0 - offset;
    let mut y = start;
    let mut action = None;

    ui.push_clip(view.x, view.y, view.w, view.h);
    // What scrolled out of view can't be clicked.
    let input = ui.input;
    if !ui.is_pointer_in(view) && ui.mem.drag.is_none() {
        ui.input = Input::AWAY;
    }
    if !matches!(page, PageId::Presets | PageId::Settings) && state.issue.is_some() {
        let (height, clicked) = draw_issue(ui, state, x, y, width);
        action = clicked;
        y += height + 12.0;
    }
    let (end, clicked) = match page {
        PageId::Equalizer => equalizer::draw(ui, state, page, x, y, width),
        PageId::Effects => (effects::draw(ui, state, x, y, width), None),
        PageId::Apps => (apps::draw(ui, state, x, y, width), None),
        PageId::Presets => presets::draw(ui, state, x, y, width),
        PageId::Devices => (devices::draw(ui, state, x, y, width), None),
        PageId::Settings => settings::draw(ui, state, x, y, width),
    };
    ui.input = input;
    ui.pop_clip();

    let length = end - start + 16.0;
    let max = (length - view.h).max(0.0);
    let offset = ui.scroll_vertically(id, view, max);
    if max > 0.5 {
        let track = view.h - 16.0;
        let thumb = (view.h / length * track).max(28.0);
        let thumb_y = view.y + 8.0 + offset / max * (track - thumb);
        let color = ui.theme.border_strong.with_alpha(0.55);
        ui.fill_rrect(view.right() - 8.0, thumb_y, 4.0, thumb, 2.0, color);
    }
    clicked.or(action)
}

fn draw_sidebar(ui: &mut Ui, state: &AppState, page: &mut PageId) -> Option<UiAction> {
    let theme = ui.theme;
    let mut y = WINDOW_BUTTONS_HEIGHT + 12.0;
    ui.draw_brand_icon(16.0, y, 32.0, true);
    ui.label("NavTune", Rect::new(56.0, y - 1.0, 140.0, 19.0), 15.0, 700, theme.text_primary);
    let version = format!("v{VERSION} · navtools.vn");
    ui.label(&version, Rect::new(56.0, y + 18.0, 140.0, 14.0), 10.5, 400, theme.text_muted);

    y += 50.0;
    for item in PageId::ALL {
        let r = Rect::new(10.0, y, SIDEBAR_WIDTH - 20.0, 38.0);
        y += 42.0;
        let is_current = *page == item;
        let hovered = ui.hover(r, true);
        if hovered && ui.input.pressed {
            *page = item;
        }
        let (icon_color, text_color, weight) = if is_current {
            ui.panel(r, 8.0, theme.card_bg, theme.border);
            ui.fill_brand_rrect(r.x + 2.0, r.y + 9.0, 3.2, r.h - 18.0, 1.6);
            (Color::BRAND_ACCENT, theme.text_primary, 600)
        } else {
            if hovered {
                ui.fill_rrect(r.x, r.y, r.w, r.h, 8.0, theme.control_bg);
            }
            (theme.text_secondary, theme.text_secondary, 400)
        };
        ui.icon(item.icon(), Rect::new(r.x + 12.0, r.y, 20.0, r.h), 14.5, icon_color);
        ui.label(item.title(), Rect::new(r.x + 40.0, r.y, r.w - 48.0, r.h), 13.0, weight, text_color);
    }

    // The current track, or the device when nothing is loaded in a player.
    let card = Rect::new(10.0, ui.height - 90.0, SIDEBAR_WIDTH - 20.0, 78.0);
    let hovered = state.media.is_some() && ui.hover(card, true);
    let fill = if hovered { theme.card_hover } else { theme.card_bg };
    let palette = state.visuals.palette;
    let border = if state.has_playing_media() { palette[0].with_alpha(0.48) } else { theme.border };
    ui.draw_glass_card(card.x, card.y, card.w, card.h, 11.0, fill, border, theme.dark);
    let device = state.active_device_name();
    let (title, detail, text_x) = match &state.media {
        Some(media) => {
            ui.draw_album_cover_tile(card.x + 10.0, card.y + 10.0, 38.0, 8.0, palette, Icon::Music);
            let detail = if media.artist.is_empty() { &media.source } else { &media.artist };
            (media.title.as_str(), detail.clone(), card.x + 56.0)
        }
        None => {
            let icon = Icon::for_device(state.active_device.as_ref());
            ui.icon(icon, Rect::new(card.x + 10.0, card.y + 10.0, 22.0, 36.0), 17.0, Color::BRAND_ACCENT);
            (device, state.current_preset_name(), card.x + 40.0)
        }
    };
    let text_width = card.right() - text_x - 10.0;
    ui.label(title, Rect::new(text_x, card.y + 10.0, text_width, 18.0), 12.0, 600, theme.text_primary);
    ui.label(&detail, Rect::new(text_x, card.y + 29.0, text_width, 16.0), 10.5, 400, theme.text_secondary);
    let meter = Rect::new(card.x + 10.0, card.bottom() - 14.0, card.w - 20.0, 4.5);
    ui.level_meter(meter, state.output_level());
    (hovered && ui.input.pressed).then_some(UiAction::ToggleMiniPlayer)
}

/// Page title on the left, main controls on the right.
fn draw_header(ui: &mut Ui, state: &mut AppState, page: PageId, r: Rect) -> Option<UiAction> {
    let theme = ui.theme;
    ui.label(page.title(), Rect::new(r.x + 22.0, r.y, 200.0, r.h), 20.0, 700, theme.text_primary);

    let is_on = state.is_on();
    let mut x = r.right() - 22.0 - 42.0;
    if ui.switch(x, r.y + 18.0, is_on, true) {
        state.set_is_on(!is_on);
    }
    let label = tr("Bật NavTune", "NavTune on");
    let width = ui.text_width(label, 12.5, 500, 120.0);
    x -= width + 8.0;
    ui.label(label, Rect::new(x, r.y, width + 2.0, r.h), 12.5, 500, theme.text_primary);

    let label = tr("Nghe bản gốc", "Original sound");
    let width = ui.text_width(label, 12.5, 500, 150.0) + 40.0;
    x -= width + 14.0;
    let style = if state.bypass { ButtonStyle::Active } else { ButtonStyle::Secondary };
    if ui.button(Rect::new(x, r.y + 13.0, width, 32.0), label, Icon::Compare, style, is_on) {
        state.set_bypass(!state.bypass);
    }

    let (status, color) = (state.status_text(), state.status_color());
    let width = ui.text_width(status, 12.0, 600, 150.0) + 36.0;
    x -= width + 10.0;
    let badge = Rect::new(x, r.y + 16.0, width, 26.0);
    ui.panel(badge, 13.0, color.with_alpha(if theme.dark { 0.18 } else { 0.14 }), color.with_alpha(0.32));
    ui.fill_circle(x + 13.0, badge.center().1, 3.8, color);
    let text_color = color.lerp(if theme.dark { Color::WHITE } else { Color::rgb(0, 0, 0) }, 0.22);
    ui.label(status, Rect::new(x + 22.0, badge.y, width, badge.h), 12.0, 600, text_color);

    let (label, width) = if r.w < 690.0 { ("", 32.0) } else { ("Mini", 66.0) };
    x -= width + 8.0;
    let mini = Rect::new(x, r.y + 14.0, width, 30.0);
    ui.button(mini, label, Icon::MiniPlayer, ButtonStyle::Secondary, true).then_some(UiAction::ToggleMiniPlayer)
}

/// Returns the height of the banner and what its buttons ask for.
fn draw_issue(ui: &mut Ui, state: &mut AppState, x: f32, y: f32, w: f32) -> (f32, Option<UiAction>) {
    let Some(text) = state.issue_text() else { return (0.0, None) };
    let theme = ui.theme;
    let spec = FontSpec::ui_wrap(12.5, 400);
    let text_height = ui.measure_text(&text, spec, w - 56.0).1;
    let r = Rect::new(x, y, w, text_height + 62.0);
    let fill = Color::BRAND_AMBER.with_alpha(if theme.dark { 0.14 } else { 0.11 });
    ui.panel(r, 10.0, fill, Color::BRAND_AMBER.with_alpha(0.45));
    ui.icon(Icon::Warning, Rect::new(x + 12.0, y + 10.0, 22.0, 22.0), 16.0, Color::BRAND_AMBER);
    let (left, color) = (x + 42.0, theme.text_primary);
    ui.draw_text(&text, left, y + 11.0, w - 56.0, text_height + 4.0, spec, color, TextAlign::Left, VAlign::Top);

    let mut button = Rect::new(left, y + text_height + 22.0, 96.0, 28.0);
    let mut action = None;
    if state.issue == Some(EngineIssue::NoSignal) {
        let label = tr("Mở cài đặt quyền", "Open privacy settings");
        let wide = Rect { w: 178.0, ..button };
        if ui.button(wide, label, Icon::Shield, ButtonStyle::Primary, true) {
            action = Some(UiAction::OpenPrivacySettings);
        }
        button.x += wide.w + 10.0;
    }
    if ui.button(button, tr("Thử lại", "Try again"), Icon::Reset, ButtonStyle::Secondary, true) {
        state.restart_engine(false);
    }
    (r.h, action)
}
