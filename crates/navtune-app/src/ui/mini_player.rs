//! The small floating player: a turning record or the cover, or live video of the window that plays.

use navtune_core::audio::MediaCommand;
use navtune_core::model::tr;

use crate::gfx::{FontSpec, TextAlign, VAlign};
use crate::state::{AppState, VideoIssue};
use crate::ui::UiAction;
use crate::ui::icons::Icon;
use crate::ui::theme::{Color, ThemeStyle};
use crate::ui::visualizers::draw_visualizer;
use crate::ui::widgets::{Choice, Id, Rect, Ui};

/// Id, Vietnamese and English name.
pub const VISUALIZERS: [(&str, &str, &str); 8] = [
    ("bars", "Sóng màu", "Gradient bars"),
    ("wmp_green", "Thanh xanh WMP", "WMP green"),
    ("vu_meter", "Đồng hồ VU", "VU meters"),
    ("oscilloscope", "Dao động ký (Winamp)", "Oscilloscope"),
    ("mirror", "Gương đối xứng (NCS)", "Mirrored bars"),
    ("radial", "Vòng tròn (Trap Nation)", "Radial ring"),
    ("ribbons", "Dải sóng (Apple Music)", "Flowing ribbons"),
    ("soundcloud", "Sóng SoundCloud", "SoundCloud"),
];

const MARGIN: f32 = 15.0;
pub const MAX_MINI_SIZE: (f32, f32) = (820.0, 720.0);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Layout {
    Landscape,
    Portrait,
    Video,
}

impl Layout {
    fn of(state: &AppState) -> Self {
        match (state.mini_video_mode, state.config.mini_portrait) {
            (true, _) => Self::Video,
            (false, true) => Self::Portrait,
            (false, false) => Self::Landscape,
        }
    }
}

pub fn mini_size(state: &AppState) -> (f32, f32) {
    match Layout::of(state) {
        Layout::Landscape => (368.0, 186.0),
        Layout::Portrait => (284.0, 356.0),
        Layout::Video => (382.0, 328.0),
    }
}

pub fn min_mini_size(state: &AppState) -> (f32, f32) {
    match Layout::of(state) {
        Layout::Landscape => (330.0, 176.0),
        Layout::Portrait => (248.0, 260.0),
        Layout::Video => (330.0, 260.0),
    }
}

/// What the player says about the current track.
struct Track {
    /// With a shorter version for when there is little room.
    source: (String, String),
    title: String,
    artist: String,
    is_playing: bool,
}

impl Track {
    fn of(state: &AppState) -> Self {
        let device = state.active_device_name().to_string();
        let Some(media) = &state.media else {
            return Self {
                source: (format!("NavTune · {}", state.status_text()), state.status_text().into()),
                title: tr("Sẵn sàng phát nhạc", "Ready for music").into(),
                artist: device,
                is_playing: false,
            };
        };
        let status = if media.is_playing { tr("Đang phát", "Playing") } else { tr("Tạm dừng", "Paused") };
        Self {
            source: match media.source.as_str() {
                "" => (status.into(), status.into()),
                source => (format!("{source} · {status}"), source.into()),
            },
            title: media.title.clone(),
            artist: if media.artist.is_empty() { device } else { media.artist.clone() },
            is_playing: media.is_playing,
        }
    }
}

pub fn draw_mini_player(ui: &mut Ui, state: &mut AppState) -> Option<UiAction> {
    let cover = ui.sync_album_art(state.media_revision, state.cover());
    state.step_visuals(cover);
    draw_background(ui, state);

    let (layout, track) = (Layout::of(state), Track::of(state));
    let (mut action, buttons_left) = draw_top_buttons(ui, state, layout);
    let (stage, bottom) = match layout {
        Layout::Landscape => draw_landscape(ui, state, &track, buttons_left),
        Layout::Portrait => draw_portrait(ui, state, &track, buttons_left),
        Layout::Video => {
            let (stage, bottom, clicked) = draw_video(ui, state, &track, buttons_left);
            action = action.or(clicked);
            (stage, bottom)
        }
    };
    draw_visualizer(ui, state, stage);
    draw_bottom_row(ui, state, layout, bottom);
    action
}

fn draw_background(ui: &mut Ui, state: &AppState) {
    let (theme, w, h) = (ui.theme, ui.width, ui.height);
    let (palette, style) = (state.visuals.palette, state.theme_style());
    ui.clear(theme.sidebar_bg);
    let strength = match (state.config.dynamic_background, state.has_playing_media()) {
        (true, true) => 1.28,
        (true, false) => 0.72,
        (false, _) => 0.30,
    };
    let strength = strength * style.glow_multiplier();
    ui.draw_ambient_backdrop(0.0, 0.0, w, h, 0.0, palette, state.visuals.bass, theme.dark, strength);
    let veil = match (style, theme.dark) {
        (ThemeStyle::Minimal, _) => Color::rgba(9, 10, 14, 210),
        (ThemeStyle::Neon, _) => Color::rgba(11, 13, 22, 94),
        (_, true) => Color::rgba(11, 13, 22, 112),
        (_, false) => Color::rgba(255, 255, 255, 134),
    };
    ui.fill_rect(0.0, 0.0, w, h, veil);

    // A gleam along the top edge.
    let shine = |i: usize, opacity: f32| palette[i].lerp(Color::WHITE, 0.55).with_alpha(opacity);
    let strength = if theme.dark { 0.50 } else { 0.62 };
    let stops = [(0.0, shine(0, 0.0)), (0.25, shine(0, strength)), (0.75, shine(2, strength)), (1.0, shine(2, 0.0))];
    ui.draw_grad_line(22.0, 1.2, w - 22.0, 1.2, &stops, 1.2);
}

/// Returns what was clicked and where the row of buttons begins.
fn draw_top_buttons(ui: &mut Ui, state: &mut AppState, layout: Layout) -> (Option<UiAction>, f32) {
    let palette = state.visuals.palette;
    let mut action = None;
    let mut r = Rect::new(ui.width - 37.0, 10.0, 25.0, 25.0);
    let mut button = |ui: &mut Ui, icon: Icon, look: Look| {
        let clicked = circle_button(ui, r, icon, 10.5, look, true, palette);
        r.x -= 30.0;
        clicked
    };
    let lit = |is_on: bool| if is_on { Look::Lit } else { Look::Glass };
    if button(ui, Icon::Close, Look::Close) {
        action = Some(UiAction::CloseMiniPlayer);
    }
    if button(ui, Icon::Expand, Look::Glass) {
        action = Some(UiAction::OpenMainWindow);
    }
    let is_video = layout == Layout::Video;
    if button(ui, if is_video { Icon::Vinyl } else { Icon::Video }, lit(is_video)) {
        state.toggle_mini_video();
    }
    if is_video {
        if button(ui, Icon::Crop, lit(state.mini_video_crop)) {
            state.mini_video_crop = !state.mini_video_crop;
        }
    } else {
        let style = state.theme_style();
        if button(ui, Icon::Effects, lit(style != ThemeStyle::Auto)) {
            state.set_theme_style(style.next());
        }
        if button(ui, Icon::Rotate, lit(state.config.mini_portrait)) {
            state.set_mini_portrait(!state.config.mini_portrait);
        }
    }
    (action, r.x + 30.0)
}

/// Where the track comes from, with a light that is green while it plays.
fn draw_source(ui: &mut Ui, state: &AppState, track: &Track, x: f32, y: f32, room: f32) {
    let (theme, palette) = (ui.theme, state.visuals.palette);
    let (long, short) = (&track.source.0, &track.source.1);
    let text = if ui.text_width(long, 10.5, 600, 400.0) + 24.0 <= room { long } else { short };
    let width = (ui.text_width(text, 10.5, 600, 400.0) + 24.0).min(room);
    let badge = Rect::new(x, y, width, 18.0);
    let fill = palette[0].with_alpha(if theme.dark { 0.22 } else { 0.14 });
    ui.fill_rrect(badge.x, badge.y, badge.w, badge.h, 9.0, fill);
    draw_light(ui, state, track, x + 9.0, y + 9.0);
    let color = match theme.dark {
        true => palette[0].lerp(Color::WHITE, 0.62),
        false => palette[1].lerp(Color::rgb(15, 23, 42), 0.35),
    };
    ui.label(text, Rect::new(x + 16.0, y, width - 20.0, 18.0), 10.5, 600, color);
}

fn draw_light(ui: &mut Ui, state: &AppState, track: &Track, x: f32, y: f32) {
    let color = match (track.is_playing, state.is_on()) {
        (true, _) => Color::BRAND_GREEN,
        (false, true) => state.visuals.palette[0],
        (false, false) => ui.theme.text_muted,
    };
    if track.is_playing {
        ui.fill_circle(x, y, 5.2, color.with_alpha(0.28));
    }
    ui.fill_circle(x, y, 3.0, color);
}

fn draw_title(ui: &mut Ui, track: &Track, r: Rect) {
    let theme = ui.theme;
    ui.label(&track.title, Rect { h: 21.0, ..r }, 14.5, 700, theme.text_primary);
    ui.label(&track.artist, Rect { y: r.y + 22.0, h: 17.0, ..r }, 12.0, 400, theme.text_secondary);
}

/// These return the visualizer's place and where the bottom row begins.
fn draw_landscape(ui: &mut Ui, state: &mut AppState, track: &Track, buttons_left: f32) -> (Rect, f32) {
    let (theme, palette) = (ui.theme, state.visuals.palette);
    let bass = state.visuals.bass;
    let is_card = state.config.mini_art_style == "card";
    let art = Rect::new(MARGIN, MARGIN, 64.0, 64.0);
    if state.media.is_some() && ui.hover(art, true) && ui.input.pressed {
        state.media_command(MediaCommand::TogglePlayPause);
    }
    if is_card {
        let (x, y) = art.center();
        let glow = palette[0].with_alpha(if theme.dark { 0.42 } else { 0.25 });
        ui.fill_radial_glow(x, y + 5.0, 48.0 + bass * 10.0, 44.0 + bass * 10.0, glow, palette[0].with_alpha(0.0));
        let shadow = Color::rgba(0, 0, 0, if theme.dark { 96 } else { 42 });
        ui.fill_rrect(art.x + 1.0, art.y + 4.0, 62.0, 62.0, 13.0, shadow);
        ui.draw_album_cover_tile(art.x, art.y, 64.0, 13.0, palette, Icon::Music);
        let rim = Color::rgba(255, 255, 255, if theme.dark { 62 } else { 140 });
        ui.stroke_rrect(art.x, art.y, 64.0, 64.0, 13.0, rim, 1.0);
    } else {
        let (angle, arm) = (state.visuals.record_angle, state.visuals.tonearm);
        ui.draw_spinning_vinyl_disc(47.0, 48.0, 31.0, angle, arm, bass, palette, theme.dark);
    }
    let x = 92.0;
    draw_source(ui, state, track, x, 15.0, (buttons_left - x - 8.0).max(50.0));
    draw_title(ui, track, Rect::new(x, 39.0, ui.width - x - MARGIN, 0.0));
    let bottom = ui.height - 50.0;
    (Rect::new(MARGIN, 89.0, ui.width - MARGIN * 2.0, bottom - 98.0), bottom)
}

fn draw_portrait(ui: &mut Ui, state: &mut AppState, track: &Track, buttons_left: f32) -> (Rect, f32) {
    draw_source(ui, state, track, MARGIN, 13.5, (buttons_left - MARGIN - 8.0).max(60.0));
    draw_title(ui, track, Rect::new(MARGIN, 43.0, ui.width - 82.0, 0.0));
    let bottom = ui.height - 50.0;
    (Rect::new(MARGIN, 92.0, ui.width - MARGIN * 2.0, bottom - 102.0), bottom)
}

fn draw_video(
    ui: &mut Ui,
    state: &mut AppState,
    track: &Track,
    buttons_left: f32,
) -> (Rect, f32, Option<UiAction>) {
    let (theme, mut action) = (ui.theme, None);
    draw_light(ui, state, track, 21.0, 22.5);
    let title = Rect::new(31.0, 12.0, buttons_left - 39.0, 21.0);
    ui.label(&track.title, title, 13.0, 700, theme.text_primary);

    let view = Rect::new(14.0, 44.0, ui.width - 28.0, ui.height - 130.0);
    ui.panel(view, 10.0, Color::rgba(6, 8, 15, 220), state.visuals.palette[0].with_alpha(0.42));
    let picture = view.inset(1.0);
    if state.preview {
        ui.draw_cover(picture.x, picture.y, picture.w, picture.h, 9.0, 1.0);
    } else if let (Some((width, height)), None) = (ui.video_size(), state.mini_video_issue) {
        // Fit the interesting part of the window into the frame.
        let [x0, y0, x1, y1] = state.mini_video_area;
        let (width, height) = (width * (x1 - x0), height * (y1 - y0));
        let scale = (picture.w / width).min(picture.h / height);
        let (w, h) = (width * scale, height * scale);
        let (x, y) = picture.center();
        ui.draw_video(x - w * 0.5, y - h * 0.5, w, h, 9.0, state.mini_video_area);
    } else {
        let message = video_message(state.mini_video_issue);
        if state.mini_video_issue == Some(VideoIssue::NoPermission) && ui.hover(view, true) && ui.input.pressed {
            action = Some(UiAction::OpenPrivacySettings);
        }
        let spec = FontSpec::ui_wrap(12.0, 500);
        let height = ui.measure_text(message, spec, view.w - 48.0).1;
        let y = view.center().1 - (height + 44.0) * 0.5;
        ui.icon(Icon::Video, Rect::new(view.x, y, view.w, 34.0), 26.0, theme.text_muted);
        let (x, width) = (view.x + 24.0, view.w - 48.0);
        let color = Color::rgb(170, 178, 200);
        ui.draw_text(message, x, y + 44.0, width, height + 4.0, spec, color, TextAlign::Center, VAlign::Top);
    }
    let bottom = ui.height - 47.0;
    (Rect::new(14.0, view.bottom() + 8.0, view.w, 24.0), bottom, action)
}

fn video_message(issue: Option<VideoIssue>) -> &'static str {
    match issue {
        None => tr("Đang kết nối với cửa sổ đang phát…", "Connecting to the playing window…"),
        Some(VideoIssue::NoPermission) => tr(
            "Cần quyền Ghi màn hình để chiếu video.\nBấm vào đây, bật NavTune rồi mở lại app.",
            "Video needs the Screen Recording permission.\nClick here, allow NavTune, then reopen it.",
        ),
        Some(VideoIssue::NoWindow) => tr(
            "Chưa tìm thấy cửa sổ đang phát video.\nMở YouTube, Spotify hoặc trình phát video.",
            "No playing window found yet.\nOpen YouTube, Spotify or a video player.",
        ),
        Some(VideoIssue::Hidden) => tr(
            "Cửa sổ đang phát bị thu nhỏ hoặc ở màn hình khác.\nMở lại cửa sổ đó để xem video ở đây.",
            "The playing window is out of sight.\nBring it back to see the video here.",
        ),
        Some(VideoIssue::Failed) => tr("Không thể chiếu cửa sổ này.", "This window can't be shown."),
    }
}

/// Preset, EQ switch and playback buttons.
fn draw_bottom_row(ui: &mut Ui, state: &mut AppState, layout: Layout, y: f32) {
    let (theme, palette) = (ui.theme, state.visuals.palette);
    let preset = Rect::new(MARGIN, y + 4.0, (ui.width - 208.0).clamp(96.0, 168.0), 31.0);
    let hovered = ui.hover(preset, true);
    if hovered && ui.input.pressed {
        let current = &state.sound.preset_id;
        let choices = state.all_presets().map(|p| Choice::new(&p.id, p.display_name(), p.id == *current));
        ui.open_menu(Id::MiniPreset, preset, choices.collect());
    }
    if hovered && ui.input.is_wheel && ui.input.scroll.1 != 0.0 {
        state.apply_next_preset();
    }
    if let Some(id) = ui.picked(Id::MiniPreset) {
        state.apply_preset_by_id(&id);
    }
    let fill = match (theme.dark, hovered) {
        (true, true) => Color::rgba(255, 255, 255, 36),
        (true, false) => Color::rgba(255, 255, 255, 20),
        (false, true) => Color::rgba(15, 23, 42, 24),
        (false, false) => Color::rgba(255, 255, 255, 175),
    };
    ui.panel(preset, 15.5, fill, palette[0].with_alpha(if hovered { 0.68 } else { 0.34 }));
    let icon_color = palette[0].lerp(Color::WHITE, if theme.dark { 0.35 } else { 0.0 });
    ui.icon(Icon::Equalizer, Rect::new(preset.x + 9.0, preset.y, 15.0, preset.h), 11.5, icon_color);
    let name = Rect::new(preset.x + 29.0, preset.y, preset.w - 50.0, preset.h);
    ui.label(&state.current_preset_name(), name, 12.0, 600, theme.text_primary);
    ui.icon(Icon::ChevronDown, Rect::new(preset.right() - 19.0, preset.y, 12.0, preset.h), 9.5, theme.text_muted);

    let switch = match layout {
        Layout::Portrait => Rect::new(ui.width - 59.0, 48.0, 44.0, 28.0),
        _ => Rect::new(preset.right() + 8.0, preset.y, 44.0, 31.0),
    };
    draw_eq_switch(ui, state, switch);

    let has_media = state.media.is_some();
    let next = Rect::new(ui.width - 46.0, y + 4.0, 31.0, 31.0);
    let play = Rect::new(next.x - 45.0, y, 38.0, 38.0);
    let previous = Rect::new(play.x - 38.0, y + 4.0, 31.0, 31.0);
    let play_icon = if state.has_playing_media() { Icon::Pause } else { Icon::Play };
    for (r, icon, size, look, command) in [
        (previous, Icon::Previous, 12.0, Look::Glass, MediaCommand::Previous),
        (play, play_icon, 14.0, Look::Orb, MediaCommand::TogglePlayPause),
        (next, Icon::Next, 12.0, Look::Glass, MediaCommand::Next),
    ] {
        if circle_button(ui, r, icon, size, look, has_media, palette) {
            state.media_command(command);
        }
    }
}

/// Lit while NavTune shapes the sound; click to compare with the original.
fn draw_eq_switch(ui: &mut Ui, state: &mut AppState, r: Rect) {
    let (theme, palette) = (ui.theme, state.visuals.palette);
    let hovered = ui.hover(r, true);
    if hovered && ui.input.pressed {
        if state.is_on() { state.set_bypass(!state.bypass) } else { state.set_is_on(true) }
    }
    let is_lit = state.is_on() && !state.bypass;
    let radius = r.h * 0.5;
    if is_lit {
        let ((x, y), glow) = (r.center(), palette[1]);
        ui.fill_radial_glow(x, y, r.w * 0.65, r.h * 0.8, glow.with_alpha(0.32), glow.with_alpha(0.0));
        let stops = [(0.0, palette[0]), (0.5, palette[1]), (1.0, palette[2])];
        ui.fill_grad_rrect(r.x, r.y, r.w, r.h, radius, (r.x, r.y), (r.right(), r.bottom()), &stops);
        ui.stroke_rrect(r.x, r.y, r.w, r.h, radius, Color::rgba(255, 255, 255, 68), 1.0);
    } else {
        ui.panel(r, radius, if hovered { theme.control_hover } else { theme.control_bg }, theme.border);
    }
    let color = if is_lit { Color::WHITE } else { theme.text_secondary };
    ui.text("EQ", r, FontSpec::ui(11.5, 700), color, TextAlign::Center);
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Look {
    Glass,
    /// A switch that is on.
    Lit,
    /// Turns red under the pointer.
    Close,
    /// The big play button.
    Orb,
}

fn circle_button(
    ui: &mut Ui,
    r: Rect,
    icon: Icon,
    size: f32,
    look: Look,
    enabled: bool,
    palette: [Color; 3],
) -> bool {
    let theme = ui.theme;
    let hovered = ui.hover(r, enabled);
    let ((x, y), radius) = (r.center(), r.w * 0.5);
    let white = |alpha: u8| Color::rgba(255, 255, 255, alpha);
    let color = match look {
        Look::Orb | Look::Lit if enabled => {
            if look == Look::Orb {
                let reach = radius + if hovered { 10.0 } else { 7.0 };
                let glow = palette[1].with_alpha(if hovered { 0.48 } else { 0.34 });
                ui.fill_radial_glow(x, y + 2.0, reach, reach, glow, palette[1].with_alpha(0.0));
            }
            let stops = [(0.0, palette[0]), (0.5, palette[1]), (1.0, palette[2])];
            ui.fill_grad_rrect(r.x, r.y, r.w, r.h, radius, (r.x, r.y), (r.right(), r.bottom()), &stops);
            if look == Look::Orb {
                let shine = white(if hovered { 95 } else { 64 });
                ui.fill_radial_glow(x - radius * 0.25, y - radius * 0.38, radius * 0.85, radius * 0.65, shine, white(0));
            }
            ui.stroke_circle(x, y, radius - 0.5, white(85), 1.0);
            Color::WHITE
        }
        _ => {
            let is_red = look == Look::Close && hovered;
            let (fill, rim) = match (is_red, theme.dark) {
                (true, _) => (Color::BRAND_RED.with_alpha(0.85), white(90)),
                (_, true) => (white(if hovered { 42 } else { 20 }), white(38)),
                (_, false) if hovered => (Color::rgba(15, 23, 42, 26), Color::rgba(15, 23, 42, 24)),
                (_, false) => (white(175), Color::rgba(15, 23, 42, 24)),
            };
            ui.fill_circle(x, y, radius, fill);
            ui.stroke_circle(x, y, radius - 0.5, rim, 1.0);
            match (is_red, enabled) {
                (true, _) => Color::WHITE,
                (false, true) => theme.text_primary,
                (false, false) => theme.text_muted,
            }
        }
    };
    ui.icon(icon, r, size, color);
    hovered && ui.input.pressed
}
