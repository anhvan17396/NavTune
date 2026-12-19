use navtune_core::model::{tr, Preset};

use crate::state::{format_db, AppState};
use crate::ui::d2d::{D2dCanvas, FontSpec, TextAlign, VAlign};
use crate::ui::graph::draw_frequency_graph;
use crate::ui::pages::UiAction;
use crate::ui::theme::{Color, Glyphs, Theme, ThemeStyle};
use crate::ui::widgets::{
    draw_button, draw_dropdown, draw_dropdown_overlay, draw_h_slider, draw_pill, draw_switch,
    ButtonStyle, DropdownOption, InputState, Rect, UiMemory,
};

pub const FLYOUT_WIDTH: f32 = 368.0;

pub fn flyout_height(state: &AppState) -> f32 {
    let mut h = 446.0;
    if state.media.is_some() {
        h += 50.0;
    }
    if state.issue_text().is_some() {
        h += 42.0;
    }
    if state.config.auto_preset {
        h += 14.0;
    }
    if !state.quick_mute_apps().is_empty() {
        h += 56.0;
    }
    h
}

/// Renders the redesigned compact Tray Flyout (fixes clipped presets strip + high-contrast Open button!).
pub fn draw_tray_flyout(
    c: &mut D2dCanvas<'_>,
    theme: &Theme,
    state: &mut AppState,
    input: &mut InputState,
    mem: &mut UiMemory,
    w: f32,
    h: f32,
) -> UiAction {
    mem.begin_frame(input, h);
    c.clear(theme.card_bg);

    let thumb_slice = state
        .media
        .as_ref()
        .and_then(|m| m.thumbnail.as_deref())
        .map(|v| v.as_slice());
    let cover_pal = c.sync_album_art(state.media_revision, thumb_slice);
    state.step_ambient_visuals(cover_pal);

    let style = ThemeStyle::parse(&state.config.theme_style);
    if state.config.dynamic_background && style != ThemeStyle::Minimal {
        c.draw_ambient_backdrop(
            0.0,
            0.0,
            w,
            h,
            10.0,
            state.smooth_palette,
            state.smooth_bass,
            theme.dark,
            (if state.has_playing_media() || state.preview_mode { 0.85 } else { 0.45 })
                * style.glow_multiplier(),
        );
        let scrim = if theme.dark {
            theme.card_bg.with_alpha(0.68)
        } else {
            Color::rgba(255, 255, 255, 190)
        };
        c.fill_rect(0.0, 0.0, w, h, scrim);
    }
    c.stroke_rrect(0.5, 0.5, w - 1.0, h - 1.0, 10.0, theme.border_strong, 1.0);

    let mut action = UiAction::None;
    let pad = 16.0;
    let iw = w - pad * 2.0;
    let mut y = 14.0;
    let enabled = state.is_on();

    // Header: Logo + Title/Device + Switch
    c.draw_brand_icon(pad, y, 30.0, enabled);
    c.draw_text(
        "NavTune",
        pad + 38.0,
        y - 1.0,
        150.0,
        18.0,
        FontSpec::ui(14.5, 700),
        theme.text_primary,
        TextAlign::Left,
        VAlign::Center,
    );
    let dev_g = Glyphs::for_device(state.active_device.as_ref());
    c.draw_glyph(dev_g, pad + 38.0, y + 17.0, 14.0, 15.0, 10.5, theme.text_secondary);
    c.draw_text(
        state.active_device_name(),
        pad + 54.0,
        y + 16.0,
        iw - 110.0,
        16.0,
        FontSpec::ui(11.5, 400),
        theme.text_secondary,
        TextAlign::Left,
        VAlign::Center,
    );
    if draw_switch(c, theme, input, mem, w - pad - 42.0, y + 4.0, enabled, true) {
        state.set_is_on(!enabled);
    }
    y += 42.0;

    // Compact Now Playing strip (if music/video is playing)
    if let Some(media) = state.media.clone() {
        let nr = Rect::new(pad, y, iw, 42.0);
        c.fill_rrect(
            nr.x,
            nr.y,
            nr.w,
            nr.h,
            9.0,
            if theme.dark { Color::rgba(255, 255, 255, 14) } else { Color::rgba(15, 23, 42, 10) },
        );
        c.stroke_rrect(
            nr.x,
            nr.y,
            nr.w,
            nr.h,
            9.0,
            if media.is_playing { state.smooth_palette[0].with_alpha(0.38) } else { theme.border },
            1.0,
        );
        c.draw_album_cover_tile(nr.x + 5.0, nr.y + 5.0, 32.0, 7.0, state.smooth_palette, Glyphs::MUSIC);

        let next_r = Rect::new(nr.right() - 28.0, nr.y + 8.0, 24.0, 26.0);
        let play_r = Rect::new(next_r.x - 28.0, nr.y + 7.0, 26.0, 28.0);
        let prev_r = Rect::new(play_r.x - 26.0, nr.y + 8.0, 24.0, 26.0);
        if draw_button(c, theme, input, mem, prev_r, "", Some(Glyphs::PREV), ButtonStyle::Ghost, true) {
            state.media_prev();
        }
        if draw_button(
            c,
            theme,
            input,
            mem,
            play_r,
            "",
            Some(if media.is_playing { Glyphs::PAUSE } else { Glyphs::PLAY }),
            ButtonStyle::PrimaryGradient,
            true,
        ) {
            state.media_toggle_play();
        }
        if draw_button(c, theme, input, mem, next_r, "", Some(Glyphs::NEXT), ButtonStyle::Ghost, true) {
            state.media_next();
        }

        let tx = nr.x + 44.0;
        let tw = (prev_r.x - tx - 6.0).max(50.0);
        c.draw_text(&media.title, tx, nr.y + 5.0, tw, 17.0, FontSpec::ui(12.0, 600), theme.text_primary, TextAlign::Left, VAlign::Center);
        let sub = if media.artist.is_empty() { media.source } else { format!("{} · {}", media.artist, media.source) };
        c.draw_text(&sub, tx, nr.y + 22.0, tw, 14.0, FontSpec::ui(10.5, 400), theme.text_secondary, TextAlign::Left, VAlign::Center);
        y += 50.0;
    }

    // Issue notice (if any)
    if let Some(issue) = state.issue_text() {
        c.fill_rrect(pad, y, iw, 34.0, 7.0, Color::BRAND_AMBER.with_alpha(0.15));
        c.draw_text(
            &issue,
            pad + 8.0,
            y + 4.0,
            iw - 16.0,
            26.0,
            FontSpec::ui_wrap(10.5, 500),
            Color::BRAND_AMBER,
            TextAlign::Left,
            VAlign::Center,
        );
        y += 42.0;
    }

    // Mini FrequencyGraph with preset pill overlay
    let graph_r = Rect::new(pad, y, iw, 74.0);
    draw_frequency_graph(c, theme, state, input, mem, graph_r, false, false, 9.0);
    let p_name = state.current_preset_name();
    let (ptw, _) = c.measure_text(&p_name, FontSpec::ui(11.0, 600), 160.0);
    let badge_w = ptw + 14.0;
    c.fill_rrect(graph_r.x + 8.0, graph_r.y + 7.0, badge_w, 20.0, 6.0, Color::rgba(12, 16, 32, 195));
    c.draw_text(&p_name, graph_r.x + 8.0, graph_r.y + 7.0, badge_w, 20.0, FontSpec::ui(11.0, 600), Color::WHITE, TextAlign::Center, VAlign::Center);
    // Live status dot top-right of graph
    let (sr, sg, sb) = state.status_rgb();
    c.fill_circle(graph_r.right() - 12.0, graph_r.y + 14.0, 4.0, Color::rgb(sr, sg, sb));
    y += 84.0;

    // Improved Horizontal Preset Strip with left/right arrows + mouse wheel!
    let presets = state.all_presets();
    let arr_w = 22.0;
    let strip_r = Rect::new(pad + arr_w + 4.0, y, iw - arr_w * 2.0 - 8.0, 28.0);
    let spec = FontSpec::ui(11.5, 500);
    let mut widths = Vec::with_capacity(presets.len());
    let mut total_w = 0.0f32;
    for p in &presets {
        let (tw, _) = c.measure_text(p.display_name(), spec, 130.0);
        let cw = (tw + 30.0).clamp(54.0, 136.0);
        widths.push(cw);
        total_w += cw + 5.0;
    }
    let max_scroll = (total_w - strip_r.w).max(0.0);
    if strip_r.contains(input.mx, input.my) && input.wheel_y.abs() > 0.0 {
        mem.flyout_preset_scroll = (mem.flyout_preset_scroll - input.wheel_y * 64.0).clamp(0.0, max_scroll);
        mem.want_repaint = true;
    }
    mem.flyout_preset_scroll = mem.flyout_preset_scroll.clamp(0.0, max_scroll);

    if draw_button(c, theme, input, mem, Rect::new(pad, y + 1.0, arr_w, 26.0), "", Some(Glyphs::CHEVRON_LEFT), ButtonStyle::Secondary, mem.flyout_preset_scroll > 1.0) {
        mem.flyout_preset_scroll = (mem.flyout_preset_scroll - 160.0).max(0.0);
        mem.want_repaint = true;
    }
    c.push_clip(strip_r.x, strip_r.y, strip_r.w, strip_r.h);
    let mut cx = strip_r.x - mem.flyout_preset_scroll;
    let mut chosen: Option<Preset> = None;
    for (p, &cw) in presets.iter().zip(widths.iter()) {
        if cx + cw >= strip_r.x - 4.0 && cx <= strip_r.right() + 4.0 {
            let cr = Rect::new(cx, y + 1.0, cw, 26.0);
            let is_sel = p.id == state.sound.preset_id;
            let hov = enabled && mem.active_drag.is_none() && strip_r.contains(input.mx, input.my) && cr.contains(input.mx, input.my);
            if hov {
                mem.cursor_hand = true;
                if input.left_pressed {
                    chosen = Some(p.clone());
                }
            }
            if is_sel {
                c.fill_brand_rrect(cr.x, cr.y, cr.w, cr.h, 13.0);
            } else {
                c.fill_rrect(cr.x, cr.y, cr.w, cr.h, 13.0, if hov { theme.control_hover } else { theme.control_bg });
            }
            let fg = if is_sel { Color::WHITE } else if enabled { theme.text_primary } else { theme.text_muted };
            c.draw_glyph(Glyphs::for_symbol(&p.icon), cr.x + 7.0, cr.y, 13.0, cr.h, 10.5, fg);
            c.draw_text(p.display_name(), cr.x + 22.0, cr.y, (cr.w - 28.0).max(4.0), cr.h, spec, fg, TextAlign::Left, VAlign::Center);
        }
        cx += cw + 5.0;
    }
    c.pop_clip();
    if mem.flyout_preset_scroll > 1.0 {
        c.fill_grad_rrect(
            strip_r.x,
            strip_r.y,
            16.0,
            strip_r.h,
            0.0,
            (strip_r.x, strip_r.y),
            (strip_r.x + 16.0, strip_r.y),
            &[(0.0, theme.card_bg), (1.0, theme.card_bg.with_alpha(0.0))],
        );
    }
    if mem.flyout_preset_scroll < max_scroll - 1.0 {
        c.fill_grad_rrect(
            strip_r.right() - 18.0,
            strip_r.y,
            18.0,
            strip_r.h,
            0.0,
            (strip_r.right() - 18.0, strip_r.y),
            (strip_r.right(), strip_r.y),
            &[(0.0, theme.card_bg.with_alpha(0.0)), (1.0, theme.card_bg)],
        );
    }
    if let Some(p) = chosen {
        state.apply_preset(&p, false);
    }
    if draw_button(c, theme, input, mem, Rect::new(strip_r.right() + 4.0, y + 1.0, arr_w, 26.0), "", Some(Glyphs::CHEVRON_RIGHT), ButtonStyle::Secondary, mem.flyout_preset_scroll < max_scroll - 1.0) {
        mem.flyout_preset_scroll = (mem.flyout_preset_scroll + 160.0).min(max_scroll);
        mem.want_repaint = true;
    }
    y += 38.0;

    // Auto preset row
    c.draw_text(
        tr("Tự chọn preset theo nội dung", "Auto preset by content"),
        pad, y, iw - 54.0, 22.0,
        FontSpec::ui(12.5, 500),
        if enabled { theme.text_primary } else { theme.text_muted },
        TextAlign::Left, VAlign::Center,
    );
    if draw_switch(c, theme, input, mem, w - pad - 42.0, y, state.config.auto_preset, enabled) {
        state.set_auto_preset(!state.config.auto_preset);
    }
    if state.config.auto_preset {
        c.draw_text(state.detected_content_text(), pad, y + 21.0, iw - 54.0, 14.0, FontSpec::ui(11.0, 500), Color::BRAND_ACCENT, TextAlign::Left, VAlign::Center);
        y += 42.0;
    } else {
        y += 30.0;
    }

    // Device selector
    c.draw_text(tr("Thiết bị", "Device"), pad, y, 56.0, 30.0, FontSpec::ui(12.5, 400), theme.text_secondary, TextAlign::Left, VAlign::Center);
    let real_devs: Vec<_> = state.real_devices().into_iter().cloned().collect();
    let mut dev_opts = vec![DropdownOption {
        id: String::new(),
        label: tr("Theo thiết bị mặc định của Windows", "Follow Windows default").to_string(),
        selected: state.config.preferred_device_id.is_none(),
    }];
    for d in &real_devs {
        dev_opts.push(DropdownOption {
            id: d.id.clone(),
            label: d.name.clone(),
            selected: state.config.preferred_device_id.as_deref() == Some(d.id.as_str()),
        });
    }
    let cur_dev_lbl = match state.config.preferred_device_id.as_deref() {
        None => tr("Theo thiết bị mặc định của Windows", "Follow Windows default").to_string(),
        Some(id) => real_devs
            .iter()
            .find(|d| d.id == id)
            .map(|d| d.name.clone())
            .unwrap_or_else(|| state.active_device_name().to_string()),
    };
    if let Some(picked) = draw_dropdown(
        c, theme, input, mem, 7001,
        Rect::new(pad + 58.0, y, iw - 58.0, 30.0),
        &cur_dev_lbl, dev_opts, enabled,
    ) {
        state.set_preferred_device(if picked.is_empty() { None } else { Some(picked) });
    }
    y += 40.0;

    // Bass slider
    c.draw_glyph(Glyphs::BASS, pad, y, 16.0, 20.0, 12.5, Color::BRAND_ACCENT);
    c.draw_text("Bass", pad + 22.0, y, 120.0, 20.0, FontSpec::ui(12.5, 500), if enabled { theme.text_primary } else { theme.text_muted }, TextAlign::Left, VAlign::Center);
    draw_pill(c, theme, Rect::new(w - pad - 60.0, y, 60.0, 20.0), &format_db(state.sound.bass));
    if let Some(v) = draw_h_slider(c, theme, input, mem, 7101, Rect::new(pad - 2.0, y + 22.0, iw + 4.0, 20.0), state.sound.bass, -12.0, 12.0, 0.5, 0.0, true, enabled) {
        state.set_bass(v);
    }
    y += 48.0;

    // Volume Boost slider
    c.draw_glyph(Glyphs::BOOST, pad, y, 16.0, 20.0, 12.5, Color::BRAND_ACCENT);
    c.draw_text(tr("Tăng âm lượng", "Volume boost"), pad + 22.0, y, 140.0, 20.0, FontSpec::ui(12.5, 500), if enabled { theme.text_primary } else { theme.text_muted }, TextAlign::Left, VAlign::Center);
    draw_pill(c, theme, Rect::new(w - pad - 60.0, y, 60.0, 20.0), &format_db(state.sound.boost));
    if let Some(v) = draw_h_slider(c, theme, input, mem, 7102, Rect::new(pad - 2.0, y + 22.0, iw + 4.0, 20.0), state.sound.boost, 0.0, 12.0, 0.5, 0.0, false, enabled) {
        state.set_boost(v);
    }
    y += 48.0;

    // Original sound compare toggle
    c.draw_text(tr("Nghe bản gốc (so sánh)", "Original sound (compare)"), pad, y, iw - 54.0, 22.0, FontSpec::ui(12.5, 400), if enabled { theme.text_primary } else { theme.text_muted }, TextAlign::Left, VAlign::Center);
    if draw_switch(c, theme, input, mem, w - pad - 42.0, y, state.bypass, enabled) {
        state.set_bypass(!state.bypass);
    }
    y += 32.0;

    // Quick mute apps
    let quick_apps: Vec<_> = state.quick_mute_apps().into_iter().cloned().collect();
    if !quick_apps.is_empty() {
        c.draw_text(
            tr("Tắt tiếng nhanh ở loa", "Quick mute on speakers"),
            pad, y, iw, 16.0, FontSpec::ui(11.0, 500), theme.text_muted, TextAlign::Left, VAlign::Center,
        );
        y += 20.0;
        let mut ax = pad;
        for app in &quick_apps {
            let (tw, _) = c.measure_text(&app.name, FontSpec::ui(11.5, 500), 100.0);
            let cw = (tw + 46.0).min(148.0);
            if ax + cw > w - pad + 2.0 {
                break;
            }
            let cr = Rect::new(ax, y, cw, 26.0);
            let hov = enabled && mem.active_drag.is_none() && cr.contains(input.mx, input.my);
            if hov {
                mem.cursor_hand = true;
                if input.left_pressed {
                    state.set_app_muted(&app.app_id, &app.name, !app.muted);
                }
            }
            let bg = if app.muted {
                Color::BRAND_RED.with_alpha(0.20)
            } else if hov {
                theme.control_hover
            } else {
                theme.control_bg
            };
            c.fill_rrect(cr.x, cr.y, cr.w, cr.h, 13.0, bg);
            if app.muted {
                c.stroke_rrect(cr.x, cr.y, cr.w, cr.h, 13.0, Color::BRAND_RED.with_alpha(0.55), 1.0);
            }
            if !c.draw_app_icon(app.exe_path.as_deref(), cr.x + 7.0, cr.y + 5.0, 16.0, if app.muted { 0.5 } else { 1.0 }) {
                c.draw_glyph(Glyphs::APPS, cr.x + 7.0, cr.y, 16.0, cr.h, 11.0, theme.text_secondary);
            }
            let fg = if app.muted { Color::BRAND_RED } else { theme.text_primary };
            c.draw_text(&app.name, cr.x + 26.0, cr.y, (cr.w - 46.0).max(10.0), cr.h, FontSpec::ui(11.5, 500), fg, TextAlign::Left, VAlign::Center);
            c.draw_glyph(if app.muted { Glyphs::MUTE } else { Glyphs::VOLUME }, cr.right() - 18.0, cr.y, 14.0, cr.h, 10.0, fg);
            ax += cw + 6.0;
        }
        y += 34.0;
    }

    // Separator + Footer (Open NavTune | Mini Player | Quit)
    c.draw_line(pad, y + 2.0, w - pad, y + 2.0, theme.separator, 1.0);
    let fy = y + 12.0;
    if draw_button(c, theme, input, mem, Rect::new(pad, fy, 126.0, 32.0), tr("Mở NavTune", "Open NavTune"), None, ButtonStyle::PrimaryGradient, true) {
        action = UiAction::OpenMainWindow;
    }
    if draw_button(c, theme, input, mem, Rect::new(pad + 134.0, fy, 92.0, 32.0), "Mini", Some(Glyphs::MINI_PLAYER), ButtonStyle::Secondary, true) {
        action = UiAction::ToggleMiniPlayer;
    }
    if draw_button(c, theme, input, mem, Rect::new(w - pad - 76.0, fy, 76.0, 32.0), tr("Thoát", "Quit"), None, ButtonStyle::Secondary, true) {
        action = UiAction::QuitApp;
    }

    draw_dropdown_overlay(c, theme, input, mem, h);
    action
}
