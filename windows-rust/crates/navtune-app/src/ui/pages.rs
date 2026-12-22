use navtune_core::audio::{LatencyMode, FREQUENCIES};
use navtune_core::model::{tr, AppLanguage, EQMode, FilterKind, L10n, Preset};

use crate::autostart::AutoStart;
use crate::state::{
    device_kind_label, format_db, format_freq_short, format_hertz, format_percent, format_signed,
    snap, AppState, APP_VERSION,
};
use crate::ui::d2d::{D2dCanvas, FontSpec, TextAlign, VAlign};
use crate::ui::graph::draw_frequency_graph;
use crate::ui::theme::{Color, Glyphs, Theme, ThemeStyle};
use crate::ui::widgets::{
    draw_button, draw_dropdown, draw_dropdown_overlay, draw_h_slider, draw_icon_badge,
    draw_level_meter, draw_mini_curve, draw_pill, draw_segmented, draw_status_badge, draw_switch,
    draw_v_slider, ButtonStyle, DropdownOption, InputState, Rect, UiMemory,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageId {
    Equalizer = 0,
    Effects = 1,
    Apps = 2,
    Presets = 3,
    Devices = 4,
    Settings = 5,
}

impl PageId {
    pub const ALL: [PageId; 6] = [
        PageId::Equalizer,
        PageId::Effects,
        PageId::Apps,
        PageId::Presets,
        PageId::Devices,
        PageId::Settings,
    ];

    pub fn title(self) -> &'static str {
        match self {
            PageId::Equalizer => tr("Bộ chỉnh âm", "Equalizer"),
            PageId::Effects => tr("Hiệu ứng", "Effects"),
            PageId::Apps => tr("Ứng dụng", "Apps"),
            PageId::Presets => tr("Preset", "Presets"),
            PageId::Devices => tr("Thiết bị", "Devices"),
            PageId::Settings => tr("Cài đặt", "Settings"),
        }
    }

    pub fn glyph(self) -> &'static str {
        match self {
            PageId::Equalizer => Glyphs::EQUALIZER,
            PageId::Effects => Glyphs::EFFECTS,
            PageId::Apps => Glyphs::APPS,
            PageId::Presets => Glyphs::PRESETS,
            PageId::Devices => Glyphs::DEVICES,
            PageId::Settings => Glyphs::SETTINGS,
        }
    }
}

/// Actions returned from rendering that need Win32 dialogs / shell calls outside borrow scopes.
#[derive(Debug, Clone)]
pub enum UiAction {
    None,
    SavePresetPrompt,
    RenamePresetPrompt(String, String),
    ImportPresets,
    ExportPresets,
    ResetAllSoundConfirm,
    OpenCableUrl,
    OpenWebsite,
    OpenSoundSettings,
    OpenLogFolder,
    OpenMainWindow,
    ToggleMiniPlayer,
    ToggleMiniVideo,
    ToggleMiniVideoCrop,
    CycleThemeStyle,
    SyncThemeChrome,
    SyncMiniMode,
    OpenMiniPresetMenu,
    CloseMiniPlayer,
    QuitApp,
}

/// Renders the entire redesigned MainWindow (sidebar + header + active page + onboarding + overlays).
pub fn draw_main_window(
    c: &mut D2dCanvas<'_>,
    theme: &Theme,
    state: &mut AppState,
    page: &mut PageId,
    input: &mut InputState,
    mem: &mut UiMemory,
    win_w: f32,
    win_h: f32,
) -> UiAction {
    mem.begin_frame(input, win_h);
    c.clear(theme.sidebar_bg);

    // Sync active album art & smooth ambient color / bass pulse
    let thumb_slice = state
        .media
        .as_ref()
        .and_then(|m| m.thumbnail.as_deref())
        .map(|v| v.as_slice());
    let cover_pal = c.sync_album_art(state.media_revision, thumb_slice);
    state.step_ambient_visuals(cover_pal);

    // Dynamic Ambient Glow + Blurred Album Cover behind translucent frosted surfaces
    let style = ThemeStyle::parse(&state.config.theme_style);
    let dyn_bg = state.config.dynamic_background && style != ThemeStyle::Minimal;
    if dyn_bg {
        let base_int = if state.has_playing_media() || state.is_processing() || state.preview_mode {
            1.0
        } else {
            0.58
        };
        c.draw_ambient_backdrop(
            0.0,
            0.0,
            win_w,
            win_h,
            0.0,
            state.smooth_palette,
            state.smooth_bass,
            theme.dark,
            base_int * style.glow_multiplier(),
        );
    }

    let eff_theme = if dyn_bg {
        let mut t = *theme;
        if theme.dark {
            t.sidebar_bg = theme.sidebar_bg.with_alpha(if style == ThemeStyle::Neon { 0.44 } else { 0.48 });
            t.content_bg = theme.content_bg.with_alpha(if style == ThemeStyle::Neon { 0.58 } else { 0.62 });
            t.card_bg = theme.card_bg.with_alpha(0.75);
            t.inset_bg = theme.inset_bg.with_alpha(0.74);
            t.border = if style == ThemeStyle::Neon {
                theme.border
            } else {
                Color::rgba(255, 255, 255, 32)
            };
            t.border_strong = if style == ThemeStyle::Neon {
                theme.border_strong
            } else {
                Color::rgba(255, 255, 255, 52)
            };
        } else {
            t.sidebar_bg = Color::rgba(235, 240, 250, 162);
            t.content_bg = Color::rgba(248, 250, 254, 194);
            t.card_bg = Color::rgba(255, 255, 255, 216);
            t.inset_bg = Color::rgba(241, 244, 252, 206);
            t.border = Color::rgba(15, 23, 42, 24);
        }
        t
    } else {
        *theme
    };

    let mut action = UiAction::None;
    let sidebar_w = 212.0;

    // If onboarding overlay is visible, dim/block background clicks
    let bg_input = if state.is_welcome_visible() {
        InputState {
            mx: -9999.0,
            my: -9999.0,
            ..Default::default()
        }
    } else {
        *input
    };

    // --- Sidebar ---
    if dyn_bg {
        c.fill_rect(0.0, 0.0, sidebar_w, win_h, eff_theme.sidebar_bg);
    }
    draw_sidebar(c, &eff_theme, state, page, &bg_input, mem, sidebar_w, win_h, &mut action);

    // --- Main content surface ---
    let content_x = sidebar_w;
    let content_w = (win_w - sidebar_w).max(200.0);
    c.fill_rrect(content_x, 0.0, content_w + 12.0, win_h + 12.0, 12.0, eff_theme.content_bg);
    c.stroke_rrect(content_x, 0.0, content_w + 12.0, win_h + 12.0, 12.0, eff_theme.border, 1.0);

    // --- Top Header Bar ---
    let header_h = 58.0;
    draw_header(
        c,
        &eff_theme,
        state,
        *page,
        &bg_input,
        mem,
        Rect::new(content_x, 0.0, content_w, header_h),
        &mut action,
    );
    c.draw_line(
        content_x + 20.0,
        header_h,
        win_w - 20.0,
        header_h,
        eff_theme.separator,
        1.0,
    );

    // --- Active Page Area (scrollable when content exceeds viewport) ---
    let view_rect = Rect::new(content_x, header_h + 1.0, content_w, (win_h - header_h - 1.0).max(100.0));
    let scroll_key = 100 + *page as u64;
    let scroll_y = *mem.scroll_offsets.get(&scroll_key).unwrap_or(&0.0);

    c.push_clip(view_rect.x, view_rect.y, view_rect.w, view_rect.h);
    let pad_x = 22.0;
    let inner_x = view_rect.x + pad_x;
    let inner_w = (view_rect.w - pad_x * 2.0 - 6.0).max(200.0);
    let start_y = view_rect.y + 14.0 - scroll_y;

    let mut cur_y = start_y;

    // Issue Banner (if any) on audio pages
    if !matches!(*page, PageId::Presets | PageId::Settings) {
        if let Some(banner_h) = draw_issue_banner(
            c,
            &eff_theme,
            state,
            &bg_input,
            mem,
            Rect::new(inner_x, cur_y, inner_w, 0.0),
            &mut action,
        ) {
            cur_y += banner_h + 12.0;
        }
    }

    let end_y = match *page {
        PageId::Equalizer => draw_equalizer_page(c, &eff_theme, state, page, &bg_input, mem, inner_x, cur_y, inner_w, &mut action),
        PageId::Effects => draw_effects_page(c, &eff_theme, state, &bg_input, mem, inner_x, cur_y, inner_w),
        PageId::Apps => draw_apps_page(c, &eff_theme, state, &bg_input, mem, inner_x, cur_y, inner_w),
        PageId::Presets => draw_presets_page(c, &eff_theme, state, &bg_input, mem, inner_x, cur_y, inner_w, &mut action),
        PageId::Devices => draw_devices_page(c, &eff_theme, state, &bg_input, mem, inner_x, cur_y, inner_w, &mut action),
        PageId::Settings => draw_settings_page(c, &eff_theme, state, &bg_input, mem, inner_x, cur_y, inner_w, &mut action),
    };
    c.pop_clip();

    // Update scroll clamping + draw subtle scrollbar if content overflows
    let content_h = (end_y - start_y) + 28.0;
    let max_scroll = (content_h - view_rect.h).max(0.0);
    let mut new_scroll = scroll_y.clamp(0.0, max_scroll);
    if max_scroll > 0.5
        && view_rect.contains(bg_input.mx, bg_input.my)
        && bg_input.wheel_y.abs() > 0.0
        && !mem.is_blocked_by_popup(bg_input.mx, bg_input.my, win_h)
    {
        // Only scroll page if pointer isn't over a slider/preset horizontal strip that consumed wheel
        new_scroll = (new_scroll - bg_input.wheel_y * 44.0).clamp(0.0, max_scroll);
        mem.want_repaint = true;
    }
    mem.scroll_offsets.insert(scroll_key, new_scroll);

    if max_scroll > 0.5 {
        let track_h = view_rect.h - 16.0;
        let thumb_h = ((view_rect.h / content_h) * track_h).clamp(28.0, track_h);
        let thumb_y = view_rect.y + 8.0 + (new_scroll / max_scroll) * (track_h - thumb_h);
        c.fill_rrect(
            win_w - 8.0,
            thumb_y,
            4.0,
            thumb_h,
            2.0,
            theme.border_strong.with_alpha(0.55),
        );
    }

    // Floating dropdown overlay
    draw_dropdown_overlay(c, theme, &bg_input, mem, win_h);

    // Onboarding modal overlay
    if state.is_welcome_visible() {
        draw_onboarding(c, theme, state, input, mem, win_w, win_h, &mut action);
    }

    action
}

fn draw_sidebar(
    c: &mut D2dCanvas<'_>,
    theme: &Theme,
    state: &AppState,
    active_page: &mut PageId,
    input: &InputState,
    mem: &mut UiMemory,
    w: f32,
    h: f32,
    action: &mut UiAction,
) {
    // Brand header
    c.draw_brand_icon(16.0, 14.0, 32.0, true);
    c.draw_text(
        "NavTune",
        56.0,
        13.0,
        w - 64.0,
        19.0,
        FontSpec::ui(15.0, 700),
        theme.text_primary,
        TextAlign::Left,
        VAlign::Center,
    );
    c.draw_text(
        &format!("v{APP_VERSION} · navtools.vn"),
        56.0,
        32.0,
        w - 64.0,
        14.0,
        FontSpec::ui(10.5, 400),
        theme.text_muted,
        TextAlign::Left,
        VAlign::Center,
    );

    // Navigation items
    let mut y = 66.0;
    for &p in &PageId::ALL {
        let r = Rect::new(10.0, y, w - 20.0, 38.0);
        let is_sel = *active_page == p;
        let hov = mem.active_drag.is_none() && r.contains(input.mx, input.my);
        if hov {
            mem.cursor_hand = true;
            if input.left_pressed {
                *active_page = p;
                mem.open_dropdown = None;
                mem.want_repaint = true;
            }
        }
        if is_sel {
            c.fill_rrect(r.x, r.y, r.w, r.h, 8.0, theme.card_bg);
            c.stroke_rrect(r.x, r.y, r.w, r.h, 8.0, theme.border, 1.0);
            c.fill_brand_rrect(r.x + 2.0, r.y + 9.0, 3.2, r.h - 18.0, 1.6);
        } else if hov {
            c.fill_rrect(r.x, r.y, r.w, r.h, 8.0, theme.control_bg);
        }
        let icon_col = if is_sel {
            Color::BRAND_ACCENT
        } else {
            theme.text_secondary
        };
        let txt_col = if is_sel {
            theme.text_primary
        } else {
            theme.text_secondary
        };
        c.draw_glyph(p.glyph(), r.x + 12.0, r.y, 20.0, r.h, 14.5, icon_col);
        c.draw_text(
            p.title(),
            r.x + 40.0,
            r.y,
            r.w - 48.0,
            r.h,
            FontSpec::ui(13.0, if is_sel { 600 } else { 400 }),
            txt_col,
            TextAlign::Left,
            VAlign::Center,
        );
        y += 42.0;
    }

    // Bottom Now Playing / Active Device card (click opens Floating Mini-Player when music is active)
    let card_h = 78.0;
    let card = Rect::new(10.0, h - card_h - 12.0, w - 20.0, card_h);
    let card_hov = state.media.is_some() && mem.active_drag.is_none() && card.contains(input.mx, input.my);
    if card_hov {
        mem.cursor_hand = true;
        if input.left_pressed {
            *action = UiAction::ToggleMiniPlayer;
        }
    }
    c.draw_glass_card(
        card.x,
        card.y,
        card.w,
        card.h,
        11.0,
        if card_hov { theme.card_hover } else { theme.card_bg },
        if state.has_playing_media() {
            state.smooth_palette[0].with_alpha(0.48)
        } else {
            theme.border
        },
        theme.dark,
    );

    if let Some(ref media) = state.media {
        c.draw_album_cover_tile(card.x + 10.0, card.y + 10.0, 38.0, 8.0, state.smooth_palette, Glyphs::MUSIC);
        c.draw_text(
            &media.title,
            card.x + 56.0,
            card.y + 10.0,
            card.w - 66.0,
            18.0,
            FontSpec::ui(12.0, 600),
            theme.text_primary,
            TextAlign::Left,
            VAlign::Center,
        );
        let sub = if media.artist.is_empty() {
            media.source.as_str()
        } else {
            media.artist.as_str()
        };
        c.draw_text(
            sub,
            card.x + 56.0,
            card.y + 29.0,
            card.w - 66.0,
            16.0,
            FontSpec::ui(10.5, 400),
            theme.text_secondary,
            TextAlign::Left,
            VAlign::Center,
        );
        let lvl = if state.preview_mode { 0.62 } else { state.output_level().max(if media.is_playing { state.smooth_bass * 0.7 } else { 0.0 }) };
        draw_level_meter(
            c,
            theme,
            Rect::new(card.x + 10.0, card.bottom() - 14.0, card.w - 20.0, 4.5),
            lvl,
        );
    } else {
        let dev_glyph = Glyphs::for_device(state.active_device.as_ref());
        c.draw_glyph(dev_glyph, card.x + 10.0, card.y + 10.0, 22.0, 24.0, 15.0, Color::BRAND_ACCENT);
        c.draw_text(
            state.active_device_name(),
            card.x + 36.0,
            card.y + 9.0,
            card.w - 46.0,
            18.0,
            FontSpec::ui(12.0, 600),
            theme.text_primary,
            TextAlign::Left,
            VAlign::Center,
        );
        c.draw_text(
            &state.current_preset_name(),
            card.x + 36.0,
            card.y + 27.0,
            card.w - 46.0,
            16.0,
            FontSpec::ui(11.0, 400),
            theme.text_secondary,
            TextAlign::Left,
            VAlign::Center,
        );
        draw_level_meter(
            c,
            theme,
            Rect::new(card.x + 12.0, card.bottom() - 14.0, card.w - 24.0, 4.5),
            state.output_level(),
        );
    }
}

fn draw_header(
    c: &mut D2dCanvas<'_>,
    theme: &Theme,
    state: &mut AppState,
    page: PageId,
    input: &InputState,
    mem: &mut UiMemory,
    rect: Rect,
    action: &mut UiAction,
) {
    c.draw_text(
        page.title(),
        rect.x + 22.0,
        rect.y,
        240.0,
        rect.h,
        FontSpec::ui(20.0, 700),
        theme.text_primary,
        TextAlign::Left,
        VAlign::Center,
    );

    // Right controls: Status badge | Original sound compare button | NavTune On switch
    let mut rx = rect.right() - 22.0;

    // Master switch
    let sw_x = rx - 42.0;
    let sw_y = rect.y + (rect.h - 22.0) * 0.5;
    if draw_switch(c, theme, input, mem, sw_x, sw_y, state.is_on(), true) {
        let next = !state.is_on();
        state.set_is_on(next);
    }
    let on_lbl = tr("Bật NavTune", "NavTune on");
    let (on_w, _) = c.measure_text(on_lbl, FontSpec::ui(12.5, 500), 120.0);
    rx = sw_x - 8.0 - on_w;
    c.draw_text(
        on_lbl,
        rx,
        rect.y,
        on_w + 2.0,
        rect.h,
        FontSpec::ui(12.5, 500),
        theme.text_primary,
        TextAlign::Left,
        VAlign::Center,
    );

    // Original sound toggle (Ctrl+B)
    let cmp_lbl = tr("Nghe bản gốc", "Original sound");
    let (cmp_tw, _) = c.measure_text(cmp_lbl, FontSpec::ui(12.5, 500), 150.0);
    let cmp_w = cmp_tw + 38.0;
    let cmp_rect = Rect::new(rx - 14.0 - cmp_w, rect.y + (rect.h - 32.0) * 0.5, cmp_w, 32.0);
    let cmp_style = if state.bypass {
        ButtonStyle::ToggleActive
    } else {
        ButtonStyle::Secondary
    };
    if draw_button(c, theme, input, mem, cmp_rect, cmp_lbl, Some(Glyphs::COMPARE), cmp_style, state.is_on()) {
        state.set_bypass(!state.bypass);
    }

    // Status badge
    let status_txt = state.status_text();
    let (st_tw, _) = c.measure_text(status_txt, FontSpec::ui(12.0, 600), 150.0);
    let st_w = 26.0 + st_tw + 12.0;
    let st_x = cmp_rect.x - 10.0 - st_w;
    draw_status_badge(
        c,
        theme,
        st_x,
        rect.y + (rect.h - 26.0) * 0.5,
        26.0,
        status_txt,
        state.status_rgb(),
    );

    // Floating Mini-Player toggle button
    let compact = rect.w < 690.0;
    let mini_w = if compact { 32.0 } else { 66.0 };
    let mini_r = Rect::new(st_x - 8.0 - mini_w, rect.y + (rect.h - 30.0) * 0.5, mini_w, 30.0);
    if draw_button(
        c,
        theme,
        input,
        mem,
        mini_r,
        if compact { "" } else { "Mini" },
        Some(Glyphs::MINI_PLAYER),
        ButtonStyle::Secondary,
        true,
    ) {
        *action = UiAction::ToggleMiniPlayer;
    }
}

fn draw_issue_banner(
    c: &mut D2dCanvas<'_>,
    theme: &Theme,
    state: &mut AppState,
    input: &InputState,
    mem: &mut UiMemory,
    rect: Rect,
    action: &mut UiAction,
) -> Option<f32> {
    let text = state.issue_text()?;
    let spec = FontSpec::ui_wrap(12.5, 400);
    let has_actions = matches!(
        state.issue,
        crate::state::EngineIssue::NoVirtualDevice
            | crate::state::EngineIssue::VirtualDeviceBusy
            | crate::state::EngineIssue::StartFailed
            | crate::state::EngineIssue::ConnectionLost
            | crate::state::EngineIssue::DefaultContested
    );
    let (_, th) = c.measure_text(&text, spec, (rect.w - 58.0).max(100.0));
    let h = (th + 24.0 + if has_actions { 38.0 } else { 0.0 }).max(52.0);

    c.fill_rrect(rect.x, rect.y, rect.w, h, 10.0, Color::BRAND_AMBER.with_alpha(if theme.dark { 0.14 } else { 0.11 }));
    c.stroke_rrect(rect.x, rect.y, rect.w, h, 10.0, Color::BRAND_AMBER.with_alpha(0.45), 1.0);
    c.draw_glyph(Glyphs::WARNING, rect.x + 12.0, rect.y + 12.0, 22.0, 22.0, 16.0, Color::BRAND_AMBER);
    c.draw_text(
        &text,
        rect.x + 42.0,
        rect.y + 11.0,
        rect.w - 56.0,
        th + 4.0,
        spec,
        theme.text_primary,
        TextAlign::Left,
        VAlign::Top,
    );

    if has_actions {
        let mut bx = rect.x + 42.0;
        let by = rect.y + th + 20.0;
        if state.issue == crate::state::EngineIssue::NoVirtualDevice {
            let lbl = tr("Tải VB-CABLE (miễn phí)", "Get VB-CABLE (free)");
            let bw = 175.0;
            if draw_button(c, theme, input, mem, Rect::new(bx, by, bw, 28.0), lbl, Some(Glyphs::IMPORT), ButtonStyle::PrimaryGradient, true) {
                *action = UiAction::OpenCableUrl;
            }
            bx += bw + 10.0;
        }
        let retry_lbl = tr("Thử lại", "Try again");
        if draw_button(c, theme, input, mem, Rect::new(bx, by, 92.0, 28.0), retry_lbl, Some(Glyphs::RESET), ButtonStyle::Secondary, true) {
            state.restart_engine(false);
        }
    }
    Some(h)
}

// ============================================================================
// PAGE 0: EQUALIZER (Redesigned with Quick Preset Strip right above the graph!)
// ============================================================================
fn draw_equalizer_page(
    c: &mut D2dCanvas<'_>,
    theme: &Theme,
    state: &mut AppState,
    page: &mut PageId,
    input: &InputState,
    mem: &mut UiMemory,
    x: f32,
    mut y: f32,
    w: f32,
    action: &mut UiAction,
) -> f32 {
    let enabled = state.is_on();

    // Row 1: Mode Segmented Control | Auto Preset by content toggle + live detected genre
    let seg_w = 276.0;
    let mode_idx = if state.sound.mode == EQMode::Parametric { 1 } else { 0 };
    if let Some(sel) = draw_segmented(
        c,
        theme,
        input,
        mem,
        Rect::new(x, y, seg_w, 34.0),
        &[tr("Đồ hoạ 10 băng", "Graphic (10-band)"), tr("Tham số (nâng cao)", "Parametric")],
        mode_idx,
        enabled,
    ) {
        state.set_eq_mode(if sel == 1 { EQMode::Parametric } else { EQMode::Graphic });
    }

    // Right side: Auto preset toggle + detected badge
    let sw_x = x + w - 42.0;
    let sw_y = y + 6.0;
    if draw_switch(c, theme, input, mem, sw_x, sw_y, state.config.auto_preset, enabled) {
        state.set_auto_preset(!state.config.auto_preset);
    }
    let auto_lbl = tr("Tự chọn preset theo nội dung", "Auto preset by content");
    let (auto_tw, _) = c.measure_text(auto_lbl, FontSpec::ui(12.5, 500), 220.0);
    let auto_x = sw_x - 8.0 - auto_tw;
    c.draw_text(
        auto_lbl,
        auto_x,
        y,
        auto_tw + 2.0,
        34.0,
        FontSpec::ui(12.5, 500),
        if enabled { theme.text_primary } else { theme.text_muted },
        TextAlign::Left,
        VAlign::Center,
    );
    if state.config.auto_preset && auto_x - (x + seg_w) > 100.0 {
        let det = state.detected_content_text();
        let det_spec = FontSpec::ui(11.5, 600);
        let (dtw, _) = c.measure_text(det, det_spec, 160.0);
        let bw = (dtw + 30.0).min(auto_x - (x + seg_w) - 18.0);
        let bx = auto_x - 10.0 - bw;
        let by = y + 5.0;
        c.fill_rrect(bx, by, bw, 24.0, 12.0, theme.pill_bg);
        c.draw_glyph(Glyphs::WAVE, bx + 7.0, by, 14.0, 24.0, 11.5, Color::BRAND_ACCENT);
        c.draw_text(
            det,
            bx + 23.0,
            by,
            (bw - 30.0).max(4.0),
            24.0,
            det_spec,
            theme.pill_text,
            TextAlign::Left,
            VAlign::Center,
        );
    }
    y += 44.0;

    // Row 2: Quick Preset Strip (NEW UX Upgrade — one-click preset switching right above EQ!)
    draw_quick_preset_strip(c, theme, state, page, input, mem, Rect::new(x, y, w, 34.0), enabled);
    y += 42.0;

    // Row 2.5: Live Now Playing bar when media is active (Spotify / YouTube / Apple Music...)
    let has_media = state.media.is_some();
    if has_media {
        draw_now_playing_strip(c, theme, state, input, mem, Rect::new(x, y, w, 52.0), action);
        y += 62.0;
    }

    if state.sound.mode == EQMode::Graphic {
        // Frequency Graph Card
        let graph_h = if has_media { 150.0 } else { 176.0 };
        draw_frequency_graph(
            c,
            theme,
            state,
            input,
            mem,
            Rect::new(x, y, w, graph_h),
            true,
            false,
            11.0,
        );
        y += graph_h + 10.0;

        // 10-band Graphic Equalizer Card
        let card_h = if has_media { 266.0 } else { 282.0 };
        let card = Rect::new(x, y, w, card_h);
        c.draw_glass_card(card.x, card.y, card.w, card.h, 12.0, theme.card_bg, theme.border, theme.dark);

        // Card header
        draw_icon_badge(c, card.x + 14.0, card.y + 12.0, 26.0, Glyphs::EQUALIZER);
        c.draw_text(
            tr("Bộ chỉnh âm 10 băng", "10-band equalizer"),
            card.x + 48.0,
            card.y + 12.0,
            240.0,
            26.0,
            FontSpec::ui(14.0, 600),
            theme.text_primary,
            TextAlign::Left,
            VAlign::Center,
        );
        c.draw_text(
            tr("Nhấp đúp thanh trượt để đưa về 0 dB", "Double-click slider to reset to 0 dB"),
            card.x + 215.0,
            card.y + 12.0,
            260.0,
            26.0,
            FontSpec::ui(11.0, 400),
            theme.text_muted,
            TextAlign::Left,
            VAlign::Center,
        );
        let cur_preset = state.current_preset_name();
        let (ptw, _) = c.measure_text(&cur_preset, FontSpec::ui(11.5, 600), 160.0);
        let pw = (ptw + 20.0).max(56.0);
        draw_pill(c, theme, Rect::new(card.right() - 14.0 - pw, card.y + 13.0, pw, 24.0), &cur_preset);

        // Scale + 10 vertical faders
        let slider_top = card.y + 44.0;
        let slider_area_h = if has_media { 164.0 } else { 178.0 };
        let scale_w = 28.0;
        let lbl_col = theme.text_muted;
        c.draw_text("+12", card.x + 12.0, slider_top + 20.0, scale_w, 14.0, FontSpec::ui(10.0, 500), lbl_col, TextAlign::Left, VAlign::Center);
        c.draw_text("0", card.x + 12.0, slider_top + 20.0 + (slider_area_h - 46.0) * 0.5, scale_w, 14.0, FontSpec::ui(10.0, 500), lbl_col, TextAlign::Left, VAlign::Center);
        c.draw_text("-12", card.x + 12.0, slider_top + slider_area_h - 32.0, scale_w, 14.0, FontSpec::ui(10.0, 500), lbl_col, TextAlign::Left, VAlign::Center);

        let cols_x = card.x + 12.0 + scale_w;
        let cols_w = card.w - 26.0 - scale_w;
        let col_w = cols_w / 10.0;
        for i in 0..10 {
            let cx = cols_x + i as f32 * col_w;
            let gain = state.sound.gains[i];
            let gain_txt = format_signed(gain);
            let is_zero = gain.abs() < 0.05;
            c.draw_text(
                &gain_txt,
                cx,
                slider_top,
                col_w,
                16.0,
                FontSpec::ui(11.0, if is_zero { 400 } else { 600 }),
                if !enabled || is_zero {
                    theme.text_secondary
                } else {
                    Color::BRAND_ACCENT
                },
                TextAlign::Center,
                VAlign::Center,
            );
            let vrect = Rect::new(cx + (col_w - 30.0) * 0.5, slider_top + 18.0, 30.0, slider_area_h - 40.0);
            if let Some(val) = draw_v_slider(c, theme, input, mem, 1000 + i as u64, vrect, gain, -12.0, 12.0, enabled) {
                state.set_gain(i, val);
            }
            let freq_txt = format_freq_short(FREQUENCIES[i]);
            c.draw_text(
                &freq_txt,
                cx,
                slider_top + slider_area_h - 20.0,
                col_w,
                18.0,
                FontSpec::ui(11.5, 600),
                if enabled { theme.text_primary } else { theme.text_muted },
                TextAlign::Center,
                VAlign::Center,
            );
        }

        // Divider + Footer (Preamp + Reset + Save Preset)
        let foot_y = card.bottom() - 48.0;
        c.draw_line(card.x + 14.0, foot_y - 6.0, card.right() - 14.0, foot_y - 6.0, theme.separator, 1.0);
        draw_eq_footer(c, theme, state, input, mem, Rect::new(card.x + 14.0, foot_y, card.w - 28.0, 36.0), enabled, action);

        y += card_h + 12.0;
    } else {
        // Parametric EQ Card
        let card_h = if has_media { 424.0 } else { 468.0 };
        let card = Rect::new(x, y, w, card_h);
        c.draw_glass_card(card.x, card.y, card.w, card.h, 12.0, theme.card_bg, theme.border, theme.dark);

        draw_icon_badge(c, card.x + 14.0, card.y + 12.0, 26.0, Glyphs::DIAL);
        c.draw_text(
            tr("EQ tham số", "Parametric EQ"),
            card.x + 48.0,
            card.y + 12.0,
            200.0,
            26.0,
            FontSpec::ui(14.0, 600),
            theme.text_primary,
            TextAlign::Left,
            VAlign::Center,
        );
        c.draw_text(
            tr("Kéo điểm trên biểu đồ · Nhấp đúp để về 0 dB", "Drag points on graph · Double-click to zero"),
            card.x + 165.0,
            card.y + 12.0,
            320.0,
            26.0,
            FontSpec::ui(11.0, 400),
            theme.text_muted,
            TextAlign::Left,
            VAlign::Center,
        );
        let cur_preset = state.current_preset_name();
        let (ptw, _) = c.measure_text(&cur_preset, FontSpec::ui(11.5, 600), 160.0);
        let pw = (ptw + 20.0).max(56.0);
        draw_pill(c, theme, Rect::new(card.right() - 14.0 - pw, card.y + 13.0, pw, 24.0), &cur_preset);

        // Graph with interactive nodes
        let gx = card.x + 14.0;
        let gy = card.y + 46.0;
        let gw = card.w - 28.0;
        let gh = if has_media { 164.0 } else { 204.0 };
        draw_frequency_graph(c, theme, state, input, mem, Rect::new(gx, gy, gw, gh), true, true, 10.0);

        // Band chips + Add band
        let chips_y = gy + gh + 10.0;
        let mut bx = gx;
        let bands_snap = state.sound.bands.clone();
        let sel_id = state.selected_band_id.or_else(|| bands_snap.first().map(|b| b.id));
        for (i, b) in bands_snap.iter().enumerate() {
            let cr = Rect::new(bx, chips_y, 44.0, 36.0);
            let is_sel = Some(b.id) == sel_id;
            let hov = enabled && mem.active_drag.is_none() && cr.contains(input.mx, input.my);
            if hov {
                mem.cursor_hand = true;
                if input.left_pressed {
                    state.selected_band_id = Some(b.id);
                    state.dirty_ui = true;
                }
            }
            let op = if !enabled { 0.4 } else if b.enabled { 1.0 } else { 0.55 };
            if is_sel {
                c.fill_brand_rrect(cr.x, cr.y, cr.w, cr.h, 8.0);
            } else {
                c.fill_rrect(cr.x, cr.y, cr.w, cr.h, 8.0, if hov { theme.control_hover } else { theme.control_bg });
            }
            c.draw_text(
                &(i + 1).to_string(),
                cr.x,
                cr.y + 3.0,
                cr.w,
                16.0,
                FontSpec::ui(11.5, 700),
                if is_sel { Color::WHITE } else { theme.text_primary.with_alpha(op) },
                TextAlign::Center,
                VAlign::Center,
            );
            c.draw_text(
                &format_freq_short(b.frequency),
                cr.x,
                cr.y + 18.0,
                cr.w,
                15.0,
                FontSpec::ui(10.0, 400),
                if is_sel { Color::WHITE.with_alpha(0.9) } else { theme.text_secondary.with_alpha(op) },
                TextAlign::Center,
                VAlign::Center,
            );
            bx += 50.0;
        }
        if bands_snap.len() < 10 {
            let add_lbl = tr("Thêm băng", "Add band");
            let add_r = Rect::new(bx + 2.0, chips_y + 3.0, 102.0, 30.0);
            if draw_button(c, theme, input, mem, add_r, add_lbl, Some(Glyphs::ADD), ButtonStyle::Secondary, enabled) {
                state.add_band();
            }
        }

        // Selected band inspector inset
        let insp_y = chips_y + 44.0;
        let insp_h = 104.0;
        let insp = Rect::new(gx, insp_y, gw, insp_h);
        c.fill_rrect(insp.x, insp.y, insp.w, insp.h, 9.0, theme.inset_bg);
        c.stroke_rrect(insp.x, insp.y, insp.w, insp.h, 9.0, theme.border, 1.0);

        if let Some(band) = state.selected_band().cloned() {
            let row1_y = insp.y + 10.0;
            c.draw_text(
                tr("Kiểu lọc", "Filter type"),
                insp.x + 12.0,
                row1_y,
                68.0,
                30.0,
                FontSpec::ui(12.5, 400),
                theme.text_secondary,
                TextAlign::Left,
                VAlign::Center,
            );
            let dd_opts: Vec<DropdownOption> = FilterKind::ALL
                .iter()
                .map(|&k| DropdownOption {
                    id: format!("{k:?}"),
                    label: k.title().to_string(),
                    selected: k == band.kind,
                })
                .collect();
            if let Some(picked) = draw_dropdown(
                c,
                theme,
                input,
                mem,
                2001,
                Rect::new(insp.x + 80.0, row1_y, 196.0, 30.0),
                band.kind.title(),
                dd_opts,
                enabled,
            ) {
                if let Some(&k) = FilterKind::ALL.iter().find(|k| format!("{k:?}") == picked) {
                    state.update_band(band.id, |b| b.kind = k);
                }
            }

            // Enable band switch
            c.draw_text(
                tr("Bật", "On"),
                insp.x + 292.0,
                row1_y,
                32.0,
                30.0,
                FontSpec::ui(12.5, 400),
                theme.text_primary,
                TextAlign::Left,
                VAlign::Center,
            );
            if draw_switch(c, theme, input, mem, insp.x + 324.0, row1_y + 4.0, band.enabled, enabled) {
                state.update_band(band.id, |b| b.enabled = !b.enabled);
            }

            // Remove band button
            let rm_lbl = tr("Xoá băng", "Remove");
            let rm_r = Rect::new(insp.right() - 104.0, row1_y, 92.0, 30.0);
            if draw_button(
                c,
                theme,
                input,
                mem,
                rm_r,
                rm_lbl,
                Some(Glyphs::DELETE),
                ButtonStyle::Secondary,
                enabled && state.sound.bands.len() > 1,
            ) {
                state.remove_band(band.id);
            }

            // 3 sliders: Frequency | Gain | Q
            let s_y = insp.y + 48.0;
            let col_gap = 18.0;
            let col_w = (insp.w - 24.0 - col_gap * 2.0) / 3.0;

            // Freq (log 20..20k)
            let fx = insp.x + 12.0;
            c.draw_text(tr("Tần số", "Frequency"), fx, s_y, 90.0, 20.0, FontSpec::ui(12.0, 500), theme.text_primary, TextAlign::Left, VAlign::Center);
            draw_pill(c, theme, Rect::new(fx + col_w - 66.0, s_y, 66.0, 20.0), &format_hertz(band.frequency));
            let f_pos = ((band.frequency.clamp(20.0, 20000.0) / 20.0).log10() / 3.0) as f32;
            if let Some(np) = draw_h_slider(c, theme, input, mem, 2101, Rect::new(fx, s_y + 24.0, col_w, 22.0), f_pos, 0.0, 1.0, 0.01, 0.566, false, enabled) {
                let nf = (20.0 * 10.0_f64.powf(np as f64 * 3.0)).round().clamp(20.0, 20000.0);
                state.update_band(band.id, |b| b.frequency = nf);
            }

            // Gain (-12..12)
            let gx2 = fx + col_w + col_gap;
            c.draw_text(tr("Mức", "Gain"), gx2, s_y, 70.0, 20.0, FontSpec::ui(12.0, 500), theme.text_primary, TextAlign::Left, VAlign::Center);
            draw_pill(c, theme, Rect::new(gx2 + col_w - 64.0, s_y, 64.0, 20.0), &format_db(band.gain));
            if let Some(ng) = draw_h_slider(c, theme, input, mem, 2102, Rect::new(gx2, s_y + 24.0, col_w, 22.0), band.gain, -12.0, 12.0, 0.5, 0.0, true, enabled && band.kind.has_gain()) {
                let snapped = snap(ng, 0.5, -12.0, 12.0);
                state.update_band(band.id, |b| b.gain = snapped);
            }

            // Q (log 0.2..12)
            let qx = gx2 + col_w + col_gap;
            c.draw_text(tr("Độ rộng (Q)", "Width (Q)"), qx, s_y, 90.0, 20.0, FontSpec::ui(12.0, 500), theme.text_primary, TextAlign::Left, VAlign::Center);
            draw_pill(c, theme, Rect::new(qx + col_w - 50.0, s_y, 50.0, 20.0), &format!("{:.2}", band.q));
            let q_pos = ((band.q.clamp(0.2, 12.0) / 0.2).log10() / (12.0_f64 / 0.2).log10()) as f32;
            if let Some(nqp) = draw_h_slider(c, theme, input, mem, 2103, Rect::new(qx, s_y + 24.0, col_w, 22.0), q_pos, 0.0, 1.0, 0.02, 0.393, false, enabled) {
                let nq = (0.2 * (12.0_f64 / 0.2).powf(nqp as f64) * 100.0).round() / 100.0;
                state.update_band(band.id, |b| b.q = nq.clamp(0.2, 12.0));
            }
        }

        // Footer inside Parametric card
        let foot_y = card.bottom() - 46.0;
        c.draw_line(card.x + 14.0, foot_y - 6.0, card.right() - 14.0, foot_y - 6.0, theme.separator, 1.0);
        draw_eq_footer(c, theme, state, input, mem, Rect::new(card.x + 14.0, foot_y, card.w - 28.0, 36.0), enabled, action);

        y += card_h + 12.0;
    }

    y
}

fn draw_quick_preset_strip(
    c: &mut D2dCanvas<'_>,
    theme: &Theme,
    state: &mut AppState,
    page: &mut PageId,
    input: &InputState,
    mem: &mut UiMemory,
    rect: Rect,
    enabled: bool,
) {
    let presets = state.all_presets();
    let arrow_w = 26.0;
    let all_btn_w = 94.0;
    let strip_x = rect.x + arrow_w + 4.0;
    let strip_w = (rect.w - arrow_w * 2.0 - all_btn_w - 16.0).max(100.0);
    let strip = Rect::new(strip_x, rect.y, strip_w, rect.h);

    // Measure total width of preset chips
    let spec = FontSpec::ui(12.0, 500);
    let mut widths = Vec::with_capacity(presets.len());
    let mut total_w = 0.0f32;
    for p in &presets {
        let (tw, _) = c.measure_text(p.display_name(), spec, 160.0);
        let cw = (tw + 36.0).clamp(62.0, 152.0);
        widths.push(cw);
        total_w += cw + 6.0;
    }
    let max_scroll = (total_w - strip_w).max(0.0);

    // Horizontal wheel scrolling when hovering strip
    if strip.contains(input.mx, input.my) && input.wheel_y.abs() > 0.0 {
        mem.quick_preset_scroll = (mem.quick_preset_scroll - input.wheel_y * 72.0).clamp(0.0, max_scroll);
        mem.want_repaint = true;
    }
    mem.quick_preset_scroll = mem.quick_preset_scroll.clamp(0.0, max_scroll);

    // Left arrow
    let left_r = Rect::new(rect.x, rect.y + 3.0, arrow_w, 28.0);
    if draw_button(c, theme, input, mem, left_r, "", Some(Glyphs::CHEVRON_LEFT), ButtonStyle::Secondary, mem.quick_preset_scroll > 1.0) {
        mem.quick_preset_scroll = (mem.quick_preset_scroll - 220.0).max(0.0);
        mem.want_repaint = true;
    }

    // Chips inside clip
    c.push_clip(strip.x, strip.y, strip.w, strip.h);
    let mut cx = strip.x - mem.quick_preset_scroll;
    let mut chosen: Option<Preset> = None;
    for (p, &cw) in presets.iter().zip(widths.iter()) {
        if cx + cw >= strip.x - 4.0 && cx <= strip.right() + 4.0 {
            let cr = Rect::new(cx, rect.y + 2.0, cw, 30.0);
            let is_sel = p.id == state.sound.preset_id;
            let hov = enabled && mem.active_drag.is_none() && strip.contains(input.mx, input.my) && cr.contains(input.mx, input.my);
            if hov {
                mem.cursor_hand = true;
                if input.left_pressed {
                    chosen = Some(p.clone());
                }
            }
            if is_sel {
                c.fill_brand_rrect(cr.x, cr.y, cr.w, cr.h, 15.0);
            } else {
                c.fill_rrect(cr.x, cr.y, cr.w, cr.h, 15.0, if hov { theme.control_hover } else { theme.card_bg });
                c.stroke_rrect(cr.x, cr.y, cr.w, cr.h, 15.0, theme.border, 1.0);
            }
            let fg = if is_sel {
                Color::WHITE
            } else if enabled {
                theme.text_primary
            } else {
                theme.text_muted
            };
            c.draw_glyph(Glyphs::for_symbol(&p.icon), cr.x + 9.0, cr.y, 14.0, cr.h, 11.5, fg);
            c.draw_text(
                p.display_name(),
                cr.x + 26.0,
                cr.y,
                (cr.w - 34.0).max(4.0),
                cr.h,
                FontSpec::ui(12.0, if is_sel { 600 } else { 400 }),
                fg,
                TextAlign::Left,
                VAlign::Center,
            );
        }
        cx += cw + 6.0;
    }
    c.pop_clip();

    // Subtle edge fade masks so partially visible chips blend smoothly into the scroll arrows
    if mem.quick_preset_scroll > 1.0 {
        c.fill_grad_rrect(
            strip.x,
            strip.y,
            18.0,
            strip.h,
            0.0,
            (strip.x, strip.y),
            (strip.x + 18.0, strip.y),
            &[(0.0, theme.content_bg), (1.0, theme.content_bg.with_alpha(0.0))],
        );
    }
    if mem.quick_preset_scroll < max_scroll - 1.0 {
        c.fill_grad_rrect(
            strip.right() - 20.0,
            strip.y,
            20.0,
            strip.h,
            0.0,
            (strip.right() - 20.0, strip.y),
            (strip.right(), strip.y),
            &[(0.0, theme.content_bg.with_alpha(0.0)), (1.0, theme.content_bg)],
        );
    }

    if let Some(p) = chosen {
        state.apply_preset(&p, false);
    }

    // Right arrow
    let right_r = Rect::new(strip.right() + 4.0, rect.y + 3.0, arrow_w, 28.0);
    if draw_button(c, theme, input, mem, right_r, "", Some(Glyphs::CHEVRON_RIGHT), ButtonStyle::Secondary, mem.quick_preset_scroll < max_scroll - 1.0) {
        mem.quick_preset_scroll = (mem.quick_preset_scroll + 220.0).min(max_scroll);
        mem.want_repaint = true;
    }

    // "Tất cả..." button -> opens Presets page
    let all_r = Rect::new(rect.right() - all_btn_w, rect.y + 3.0, all_btn_w, 28.0);
    if draw_button(c, theme, input, mem, all_r, tr("Tất cả…", "All…"), Some(Glyphs::PRESETS), ButtonStyle::Ghost, true) {
        *page = PageId::Presets;
        mem.want_repaint = true;
    }
}

fn draw_now_playing_strip(
    c: &mut D2dCanvas<'_>,
    theme: &Theme,
    state: &mut AppState,
    input: &InputState,
    mem: &mut UiMemory,
    rect: Rect,
    action: &mut UiAction,
) {
    let Some(media) = state.media.clone() else {
        return;
    };
    let pal = state.smooth_palette;
    c.draw_glass_card(
        rect.x,
        rect.y,
        rect.w,
        rect.h,
        12.0,
        theme.card_bg,
        if media.is_playing { pal[0].with_alpha(0.46) } else { theme.border },
        theme.dark,
    );
    // Dual luminous ambient aurora inside Now Playing bar
    c.push_clip(rect.x + 1.0, rect.y + 1.0, rect.w - 2.0, rect.h - 2.0);
    c.fill_radial_glow(
        rect.x + 64.0,
        rect.y + rect.h * 0.5,
        170.0 + state.smooth_bass * 42.0,
        rect.h * 1.5,
        pal[0].with_alpha(if theme.dark { 0.28 } else { 0.17 }),
        pal[0].with_alpha(0.0),
    );
    c.fill_radial_glow(
        rect.right() - 80.0,
        rect.y + rect.h * 0.5,
        150.0,
        rect.h * 1.4,
        pal[2].with_alpha(if theme.dark { 0.22 } else { 0.13 }),
        pal[2].with_alpha(0.0),
    );
    c.pop_clip();

    // Album cover tile
    let art_sz = 38.0;
    c.draw_album_cover_tile(rect.x + 8.0, rect.y + 7.0, art_sz, 8.0, pal, Glyphs::MUSIC);

    // Right transport buttons: [Prev] [Play/Pause] [Next] [Mini popout]
    let pop_r = Rect::new(rect.right() - 38.0, rect.y + 11.0, 30.0, 30.0);
    let next_r = Rect::new(pop_r.x - 36.0, rect.y + 11.0, 28.0, 30.0);
    let play_r = Rect::new(next_r.x - 36.0, rect.y + 10.0, 32.0, 32.0);
    let prev_r = Rect::new(play_r.x - 32.0, rect.y + 11.0, 28.0, 30.0);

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
    if draw_button(c, theme, input, mem, pop_r, "", Some(Glyphs::MINI_PLAYER), ButtonStyle::Secondary, true) {
        *action = UiAction::ToggleMiniPlayer;
    }

    // Track title + source pill + artist
    let tx = rect.x + 56.0;
    let avail_w = (prev_r.x - tx - 14.0).max(80.0);
    let badge_txt = if media.source.is_empty() {
        if media.is_playing { tr("Đang phát", "Playing") } else { tr("Tạm dừng", "Paused") }.to_string()
    } else if media.is_playing {
        format!("{} · {}", media.source, tr("Đang phát", "Playing"))
    } else {
        format!("{} · {}", media.source, tr("Tạm dừng", "Paused"))
    };
    let (btw, _) = c.measure_text(&badge_txt, FontSpec::ui(10.5, 600), 180.0);
    let badge_w = (btw + 22.0).min(165.0);
    let title_w = (avail_w - badge_w - 10.0).max(60.0);
    let (ttw, _) = c.measure_text(&media.title, FontSpec::ui(13.0, 700), title_w);
    let actual_tw = ttw.min(title_w);

    c.draw_text(
        &media.title,
        tx,
        rect.y + 7.0,
        title_w,
        19.0,
        FontSpec::ui(13.0, 700),
        theme.text_primary,
        TextAlign::Left,
        VAlign::Center,
    );

    // Source live pill right next to the title
    let bx = tx + actual_tw + 8.0;
    let by = rect.y + 8.0;
    c.fill_rrect(bx, by, badge_w, 18.0, 9.0, pal[0].with_alpha(if theme.dark { 0.22 } else { 0.16 }));
    c.fill_circle(
        bx + 8.0,
        by + 9.0,
        3.0,
        if media.is_playing { Color::BRAND_GREEN } else { theme.text_muted },
    );
    let bcol = if theme.dark {
        pal[0].lerp(Color::WHITE, 0.55)
    } else {
        pal[1].lerp(Color::rgb(15, 23, 42), 0.35)
    };
    c.draw_text(
        &badge_txt,
        bx + 15.0,
        by,
        (badge_w - 20.0).max(10.0),
        18.0,
        FontSpec::ui(10.5, 600),
        bcol,
        TextAlign::Left,
        VAlign::Center,
    );

    let sub = if media.artist.is_empty() {
        state.active_device_name()
    } else {
        media.artist.as_str()
    };
    c.draw_text(
        sub,
        tx,
        rect.y + 28.0,
        avail_w,
        16.0,
        FontSpec::ui(11.5, 400),
        theme.text_secondary,
        TextAlign::Left,
        VAlign::Center,
    );
}

fn draw_eq_footer(
    c: &mut D2dCanvas<'_>,
    theme: &Theme,
    state: &mut AppState,
    input: &InputState,
    mem: &mut UiMemory,
    rect: Rect,
    enabled: bool,
    action: &mut UiAction,
) {
    let save_w = 148.0;
    let reset_w = 94.0;
    let save_r = Rect::new(rect.right() - save_w, rect.y + 3.0, save_w, 30.0);
    let reset_r = Rect::new(save_r.x - 8.0 - reset_w, rect.y + 3.0, reset_w, 30.0);

    if draw_button(c, theme, input, mem, save_r, tr("Lưu preset…", "Save preset…"), Some(Glyphs::SAVE), ButtonStyle::Secondary, enabled) {
        *action = UiAction::SavePresetPrompt;
    }
    if draw_button(c, theme, input, mem, reset_r, tr("Đặt lại", "Reset"), Some(Glyphs::RESET), ButtonStyle::Secondary, enabled) {
        state.reset_eq();
    }

    let lbl = tr("Âm lượng đầu vào", "Preamp");
    let (ltw, _) = c.measure_text(lbl, FontSpec::ui(12.5, 500), 140.0);
    c.draw_text(
        lbl,
        rect.x,
        rect.y,
        ltw + 4.0,
        rect.h,
        FontSpec::ui(12.5, 500),
        if enabled { theme.text_primary } else { theme.text_muted },
        TextAlign::Left,
        VAlign::Center,
    );
    let pill_w = 64.0;
    let slider_x = rect.x + ltw + 12.0;
    let slider_w = (reset_r.x - 16.0 - pill_w - 10.0 - slider_x).clamp(80.0, 260.0);
    if let Some(v) = draw_h_slider(
        c,
        theme,
        input,
        mem,
        1100,
        Rect::new(slider_x, rect.y + 7.0, slider_w, 22.0),
        state.sound.preamp,
        -12.0,
        6.0,
        0.5,
        0.0,
        true,
        enabled,
    ) {
        state.set_preamp(v);
    }
    draw_pill(
        c,
        theme,
        Rect::new(slider_x + slider_w + 10.0, rect.y + 6.0, pill_w, 24.0),
        &format_db(state.sound.preamp),
    );
}

// ============================================================================
// PAGE 1: EFFECTS (Crisp 2x4 Audiophile Studio Grid + 1-click Studio Enhance!)
// ============================================================================
fn draw_effects_page(
    c: &mut D2dCanvas<'_>,
    theme: &Theme,
    state: &mut AppState,
    input: &InputState,
    mem: &mut UiMemory,
    x: f32,
    y: f32,
    w: f32,
) -> f32 {
    let enabled = state.is_on();
    let gap = 12.0;
    let col_w = (w - gap) * 0.5;
    let card_h = 126.0;

    let draw_fx_card = |c: &mut D2dCanvas<'_>,
                        mem: &mut UiMemory,
                        rect: Rect,
                        id: u64,
                        glyph: &str,
                        title: &str,
                        desc: &str,
                        val_text: &str,
                        val: f32,
                        min: f32,
                        max: f32,
                        step: f32,
                        def: f32,
                        bipolar: bool|
     -> Option<f32> {
        c.draw_glass_card(rect.x, rect.y, rect.w, rect.h, 12.0, theme.card_bg, theme.border, theme.dark);
        draw_icon_badge(c, rect.x + 14.0, rect.y + 12.0, 26.0, glyph);
        c.draw_text(
            title,
            rect.x + 48.0,
            rect.y + 12.0,
            rect.w - 128.0,
            26.0,
            FontSpec::ui(13.5, 600),
            if enabled { theme.text_primary } else { theme.text_muted },
            TextAlign::Left,
            VAlign::Center,
        );
        draw_pill(c, theme, Rect::new(rect.right() - 76.0, rect.y + 14.0, 62.0, 22.0), val_text);
        let res = draw_h_slider(
            c,
            theme,
            input,
            mem,
            id,
            Rect::new(rect.x + 12.0, rect.y + 49.0, rect.w - 24.0, 22.0),
            val,
            min,
            max,
            step,
            def,
            bipolar,
            enabled,
        );
        c.draw_text(
            desc,
            rect.x + 14.0,
            rect.y + 79.0,
            rect.w - 28.0,
            38.0,
            FontSpec::ui_wrap(11.5, 400),
            theme.text_secondary,
            TextAlign::Left,
            VAlign::Top,
        );
        res
    };

    // Row 1: Bass | Clarity
    if let Some(v) = draw_fx_card(
        c, mem,
        Rect::new(x, y, col_w, card_h),
        3001, Glyphs::BASS, "Bass",
        tr("Tăng hoặc giảm âm trầm chắc lực, dưới khoảng 90 Hz.", "Boost or cut deep punchy lows, below about 90 Hz."),
        &format_db(state.sound.bass), state.sound.bass, -12.0, 12.0, 0.5, 0.0, true,
    ) {
        state.set_bass(v);
    }
    if let Some(v) = draw_fx_card(
        c, mem,
        Rect::new(x + col_w + gap, y, col_w, card_h),
        3002, Glyphs::CLARITY, tr("Độ trong", "Clarity"),
        tr("Làm tiếng sáng, thoáng và tách bạch chi tiết (trên 9 kHz).", "Brighter, airier, more detailed highs (above 9 kHz)."),
        &format_db(state.sound.clarity), state.sound.clarity, -12.0, 12.0, 0.5, 0.0, true,
    ) {
        state.set_clarity(v);
    }

    // Row 2: Vocal Presence | Analog Warmth (NEW Studio DSP v1.6!)
    let y2 = y + card_h + gap;
    if let Some(v) = draw_fx_card(
        c, mem,
        Rect::new(x, y2, col_w, card_h),
        3006, Glyphs::VOCAL, tr("Giọng hát nổi bật", "Vocal presence"),
        tr("Đưa giọng ca sĩ & lời thoại lên rõ nét, giảm ù đục dải trung trầm.", "Brings vocals and speech forward cleanly while reducing low-mid mud."),
        &format_percent(state.sound.vocal), state.sound.vocal, 0.0, 1.0, 0.05, 0.0, false,
    ) {
        state.set_vocal(v);
    }
    if let Some(v) = draw_fx_card(
        c, mem,
        Rect::new(x + col_w + gap, y2, col_w, card_h),
        3007, Glyphs::WARMTH, tr("Độ ấm Analog", "Analog warmth"),
        tr("Thêm hài âm đèn mượt mà và chiều sâu bass cho loa/tai nghe.", "Adds silky tube harmonics and perceived sub-bass depth."),
        &format_percent(state.sound.warmth), state.sound.warmth, 0.0, 1.0, 0.05, 0.0, false,
    ) {
        state.set_warmth(v);
    }

    // Row 3: Bass-Mono 3D Space | RMS Loudness Leveler
    let y3 = y2 + card_h + gap;
    if let Some(v) = draw_fx_card(
        c, mem,
        Rect::new(x, y3, col_w, card_h),
        3003, Glyphs::SPACE, tr("Không gian 3D", "3D Space"),
        tr("Mở rộng âm trường stereo nhưng vẫn giữ bass tập trung chắc gọn.", "Widens the stereo stage while keeping sub-bass tight and centered."),
        &format_percent(state.sound.width), state.sound.width, 0.0, 2.0, 0.05, 1.0, false,
    ) {
        state.set_width(v);
    }
    if let Some(v) = draw_fx_card(
        c, mem,
        Rect::new(x + col_w + gap, y3, col_w, card_h),
        3004, Glyphs::DIAL, tr("Cân bằng âm lượng", "Volume leveler"),
        tr("Cân bằng độ to theo cảm nhận tai người giữa các bài hát & video.", "Perceptual RMS leveling evens out quiet and loud tracks smoothly."),
        &format_percent(state.sound.loudness), state.sound.loudness, 0.0, 1.0, 0.05, 0.0, false,
    ) {
        state.set_loudness(v);
    }

    // Row 4: Mastering Boost | 1-Click Studio Enhance + Reset
    let y4 = y3 + card_h + gap;
    if let Some(v) = draw_fx_card(
        c, mem,
        Rect::new(x, y4, col_w, card_h),
        3005, Glyphs::BOOST, tr("Tăng âm lượng", "Volume boost"),
        tr("Khuếch đại to hơn mức máy với bộ giới hạn mềm chuẩn mastering.", "Louder than system max with a transparent soft-knee mastering limiter."),
        &format_db(state.sound.boost), state.sound.boost, 0.0, 12.0, 0.5, 0.0, false,
    ) {
        state.set_boost(v);
    }

    let tip = Rect::new(x + col_w + gap, y4, col_w, card_h);
    c.draw_glass_card(tip.x, tip.y, tip.w, tip.h, 12.0, theme.card_bg, theme.border, theme.dark);
    draw_icon_badge(c, tip.x + 14.0, tip.y + 12.0, 26.0, Glyphs::TIPS);
    c.draw_text(tr("Tối ưu nhanh 1 chạm", "1-click studio tuning"), tip.x + 48.0, tip.y + 12.0, tip.w - 64.0, 26.0, FontSpec::ui(13.5, 600), theme.text_primary, TextAlign::Left, VAlign::Center);
    c.draw_text(
        tr(
            "Áp dụng nhanh combo nghe nhạc giàu chi tiết (Bass +2.5, Trong +2, Giọng hát 40%, Độ ấm 35%, 3D 120%).",
            "Instantly apply a balanced studio profile (Bass +2.5, Clarity +2, Vocal 40%, Warmth 35%, 3D 120%).",
        ),
        tip.x + 14.0,
        tip.y + 44.0,
        tip.w - 28.0,
        36.0,
        FontSpec::ui_wrap(11.2, 400),
        theme.text_secondary,
        TextAlign::Left,
        VAlign::Top,
    );
    let btn_y = tip.bottom() - 36.0;
    let studio_w = (tip.w - 126.0).max(140.0);
    if draw_button(
        c,
        theme,
        input,
        mem,
        Rect::new(tip.x + 14.0, btn_y, studio_w, 28.0),
        tr("Âm thanh Studio", "Studio Enhance"),
        Some(Glyphs::EFFECTS),
        ButtonStyle::PrimaryGradient,
        enabled,
    ) {
        state.apply_studio_enhance();
    }
    if draw_button(
        c,
        theme,
        input,
        mem,
        Rect::new(tip.right() - 102.0, btn_y, 88.0, 28.0),
        tr("Đặt lại", "Reset"),
        Some(Glyphs::RESET),
        ButtonStyle::Secondary,
        enabled,
    ) {
        state.reset_effects();
    }

    y4 + card_h + 12.0
}

// ============================================================================
// PAGE 2: APPS
// ============================================================================
fn draw_apps_page(
    c: &mut D2dCanvas<'_>,
    theme: &Theme,
    state: &mut AppState,
    input: &InputState,
    mem: &mut UiMemory,
    x: f32,
    mut y: f32,
    w: f32,
) -> f32 {
    let enabled = state.is_on();
    // Info card
    let info_h = 98.0;
    c.fill_rrect(x, y, w, info_h, 11.0, theme.card_bg);
    c.stroke_rrect(x, y, w, info_h, 11.0, theme.border, 1.0);
    draw_icon_badge(c, x + 14.0, y + 12.0, 26.0, Glyphs::APPS);
    c.draw_text(
        tr("Âm thanh riêng cho từng ứng dụng", "Per-app sound"),
        x + 48.0,
        y + 12.0,
        w - 64.0,
        26.0,
        FontSpec::ui(14.0, 600),
        theme.text_primary,
        TextAlign::Left,
        VAlign::Center,
    );
    c.draw_text(
        tr(
            "Mọi ứng dụng đều phát qua NavTune với EQ chung. Ở đây anh có thể tắt tiếng hoặc giảm âm lượng riêng cho từng ứng dụng; NavTune tự áp dụng lại mỗi khi ứng dụng phát.",
            "Every app plays through NavTune with the main EQ. Mute or adjust any app's volume below; NavTune remembers your choice automatically.",
        ),
        x + 14.0,
        y + 44.0,
        w - 28.0,
        46.0,
        FontSpec::ui_wrap(12.0, 400),
        theme.text_secondary,
        TextAlign::Left,
        VAlign::Top,
    );
    y += info_h + 12.0;

    let apps_snap = state.apps.clone();
    if apps_snap.is_empty() {
        let eh = 110.0;
        c.fill_rrect(x, y, w, eh, 11.0, theme.card_bg);
        c.stroke_rrect(x, y, w, eh, 11.0, theme.border, 1.0);
        c.draw_glyph(Glyphs::MUSIC, x, y + 18.0, w, 34.0, 28.0, theme.text_muted);
        c.draw_text(
            tr("Chưa có ứng dụng nào dùng âm thanh. Mở YouTube, Spotify… rồi quay lại đây.", "No apps are using audio yet. Open YouTube, Spotify… and come back here."),
            x + 24.0,
            y + 58.0,
            w - 48.0,
            36.0,
            FontSpec::ui_wrap(12.5, 400),
            theme.text_secondary,
            TextAlign::Center,
            VAlign::Top,
        );
        y += eh + 12.0;
    } else {
        for (i, app) in apps_snap.iter().enumerate() {
            let rh = 60.0;
            let r = Rect::new(x, y, w, rh);
            c.fill_rrect(r.x, r.y, r.w, r.h, 10.0, theme.card_bg);
            let border = if app.muted { Color::BRAND_RED.with_alpha(0.7) } else { theme.border };
            c.stroke_rrect(r.x, r.y, r.w, r.h, 10.0, border, 1.0);

            // Native icon or fallback badge
            let icon_alpha = if app.muted { 0.45 } else { 1.0 };
            if !c.draw_app_icon(app.exe_path.as_deref(), r.x + 14.0, r.y + 14.0, 32.0, icon_alpha) {
                c.fill_rrect(r.x + 14.0, r.y + 14.0, 32.0, 32.0, 8.0, theme.control_bg);
                c.draw_glyph(Glyphs::APPS, r.x + 14.0, r.y + 14.0, 32.0, 32.0, 16.0, theme.text_secondary.with_alpha(icon_alpha));
            }

            // App name + status
            c.draw_text(
                &app.name,
                r.x + 58.0,
                r.y + 11.0,
                (r.w - 390.0).max(80.0),
                20.0,
                FontSpec::ui(13.5, 600),
                theme.text_primary,
                TextAlign::Left,
                VAlign::Center,
            );
            let (st_txt, st_col) = if app.muted {
                (tr("Đang tắt tiếng", "Muted"), Color::BRAND_RED)
            } else if app.is_playing {
                (tr("Đang phát", "Playing"), Color::BRAND_GREEN)
            } else if app.is_running {
                (tr("Đang mở", "Open"), theme.text_secondary)
            } else {
                (tr("Không chạy", "Not running"), theme.text_muted)
            };
            c.draw_text(
                st_txt,
                r.x + 58.0,
                r.y + 32.0,
                160.0,
                16.0,
                FontSpec::ui(11.5, 500),
                st_col,
                TextAlign::Left,
                VAlign::Center,
            );

            // Right controls: Mute button + volume slider + percentage pill
            let pill_r = Rect::new(r.right() - 68.0, r.y + 18.0, 54.0, 24.0);
            let vol_pct = format!("{:.0}%", (app.volume * 100.0).round());
            draw_pill(c, theme, pill_r, &vol_pct);

            let slider_r = Rect::new(pill_r.x - 168.0, r.y + 19.0, 158.0, 22.0);
            if let Some(nv) = draw_h_slider(
                c,
                theme,
                input,
                mem,
                4000 + i as u64,
                slider_r,
                app.volume * 100.0,
                0.0,
                100.0,
                5.0,
                100.0,
                false,
                enabled && !app.muted,
            ) {
                state.set_app_volume(&app.app_id, &app.name, nv / 100.0);
            }

            let mute_r = Rect::new(slider_r.x - 48.0, r.y + 15.0, 36.0, 30.0);
            if draw_button(
                c,
                theme,
                input,
                mem,
                mute_r,
                "",
                Some(if app.muted { Glyphs::MUTE } else { Glyphs::VOLUME }),
                if app.muted { ButtonStyle::Danger } else { ButtonStyle::Secondary },
                enabled,
            ) {
                state.set_app_muted(&app.app_id, &app.name, !app.muted);
            }

            y += rh + 8.0;
        }
    }

    c.draw_text(
        tr(
            "Lưu ý: Trên Windows, phần mềm thu âm thanh hệ thống (OBS, ghi màn hình…) cũng không thu được tiếng của ứng dụng đã tắt tiếng.",
            "Note: On Windows, screen recorders and OBS will not capture audio from muted apps either.",
        ),
        x + 2.0,
        y + 2.0,
        w - 4.0,
        24.0,
        FontSpec::ui_wrap(11.5, 400),
        theme.text_muted,
        TextAlign::Left,
        VAlign::Top,
    );
    y + 30.0
}

// ============================================================================
// PAGE 3: PRESETS
// ============================================================================
fn draw_presets_page(
    c: &mut D2dCanvas<'_>,
    theme: &Theme,
    state: &mut AppState,
    input: &InputState,
    mem: &mut UiMemory,
    x: f32,
    mut y: f32,
    w: f32,
    action: &mut UiAction,
) -> f32 {
    // Toolbar
    if draw_button(
        c,
        theme,
        input,
        mem,
        Rect::new(x, y, 168.0, 32.0),
        tr("Lưu EQ hiện tại…", "Save current EQ…"),
        Some(Glyphs::ADD),
        ButtonStyle::PrimaryGradient,
        state.is_on(),
    ) {
        *action = UiAction::SavePresetPrompt;
    }

    let exp_r = Rect::new(x + w - 92.0, y, 92.0, 32.0);
    if draw_button(
        c,
        theme,
        input,
        mem,
        exp_r,
        tr("Xuất…", "Export…"),
        Some(Glyphs::EXPORT),
        ButtonStyle::Secondary,
        !state.config.user_presets.is_empty(),
    ) {
        *action = UiAction::ExportPresets;
    }
    let imp_r = Rect::new(exp_r.x - 8.0 - 94.0, y, 94.0, 32.0);
    if draw_button(
        c,
        theme,
        input,
        mem,
        imp_r,
        tr("Nhập…", "Import…"),
        Some(Glyphs::IMPORT),
        ButtonStyle::Secondary,
        true,
    ) {
        *action = UiAction::ImportPresets;
    }
    if let Some(ref msg) = state.preset_message {
        c.draw_text(
            msg,
            x + 178.0,
            y,
            (imp_r.x - x - 188.0).max(40.0),
            32.0,
            FontSpec::ui(12.0, 500),
            theme.text_secondary,
            TextAlign::Right,
            VAlign::Center,
        );
    }
    y += 44.0;

    // My Presets
    c.draw_text(tr("Preset của tôi", "My presets"), x + 2.0, y, 220.0, 22.0, FontSpec::ui(13.0, 600), theme.text_secondary, TextAlign::Left, VAlign::Center);
    y += 26.0;

    let user_presets = state.config.user_presets.clone();
    if user_presets.is_empty() {
        let eh = 54.0;
        c.fill_rrect(x, y, w, eh, 10.0, theme.card_bg);
        c.stroke_rrect(x, y, w, eh, 10.0, theme.border, 1.0);
        c.draw_text(
            tr(
                "Chưa có preset nào. Chỉnh EQ theo ý anh rồi bấm “Lưu EQ hiện tại…”. Có thể nhập file preset xuất từ NavTune trên Mac.",
                "No presets yet. Shape the EQ the way you like, then click “Save current EQ…”. Preset files exported from NavTune on Mac work too.",
            ),
            x + 14.0,
            y + 8.0,
            w - 28.0,
            eh - 16.0,
            FontSpec::ui_wrap(12.0, 400),
            theme.text_secondary,
            TextAlign::Left,
            VAlign::Center,
        );
        y += eh + 16.0;
    } else {
        let row_h = 46.0;
        let card_h = user_presets.len() as f32 * row_h + 10.0;
        c.fill_rrect(x, y, w, card_h, 10.0, theme.card_bg);
        c.stroke_rrect(x, y, w, card_h, 10.0, theme.border, 1.0);
        for (i, p) in user_presets.iter().enumerate() {
            let rr = Rect::new(x + 6.0, y + 5.0 + i as f32 * row_h, w - 12.0, row_h);
            draw_preset_row(c, theme, state, input, mem, rr, p, true, action);
        }
        y += card_h + 16.0;
    }

    // Built-in Presets
    c.draw_text(tr("Preset có sẵn", "Built-in presets"), x + 2.0, y, 220.0, 22.0, FontSpec::ui(13.0, 600), theme.text_secondary, TextAlign::Left, VAlign::Center);
    y += 26.0;

    let built_ins = Preset::built_ins();
    let row_h = 44.0;
    let card_h = built_ins.len() as f32 * row_h + 10.0;
    c.fill_rrect(x, y, w, card_h, 10.0, theme.card_bg);
    c.stroke_rrect(x, y, w, card_h, 10.0, theme.border, 1.0);
    for (i, p) in built_ins.iter().enumerate() {
        let rr = Rect::new(x + 6.0, y + 5.0 + i as f32 * row_h, w - 12.0, row_h);
        draw_preset_row(c, theme, state, input, mem, rr, p, false, action);
    }

    y + card_h + 14.0
}

fn draw_preset_row(
    c: &mut D2dCanvas<'_>,
    theme: &Theme,
    state: &mut AppState,
    input: &InputState,
    mem: &mut UiMemory,
    rect: Rect,
    preset: &Preset,
    is_user: bool,
    action: &mut UiAction,
) {
    let is_sel = state.sound.preset_id == preset.id;
    let hov = mem.active_drag.is_none() && rect.contains(input.mx, input.my);
    if hov {
        c.fill_rrect(rect.x, rect.y, rect.w, rect.h, 7.0, theme.control_bg);
    }

    draw_icon_badge(c, rect.x + 8.0, rect.y + (rect.h - 26.0) * 0.5, 26.0, Glyphs::for_symbol(&preset.icon));
    c.draw_text(
        preset.display_name(),
        rect.x + 44.0,
        rect.y,
        (rect.w - 310.0).max(80.0),
        rect.h,
        FontSpec::ui(13.0, if is_sel { 600 } else { 400 }),
        theme.text_primary,
        TextAlign::Left,
        VAlign::Center,
    );

    let mut rx = rect.right() - 8.0;
    if is_user {
        let del_r = Rect::new(rx - 30.0, rect.y + (rect.h - 28.0) * 0.5, 30.0, 28.0);
        if draw_button(c, theme, input, mem, del_r, "", Some(Glyphs::DELETE), ButtonStyle::Ghost, true) {
            state.delete_preset(&preset.id);
            return;
        }
        rx = del_r.x - 4.0;
        let ren_r = Rect::new(rx - 30.0, rect.y + (rect.h - 28.0) * 0.5, 30.0, 28.0);
        if draw_button(c, theme, input, mem, ren_r, "", Some(Glyphs::EDIT), ButtonStyle::Ghost, true) {
            *action = UiAction::RenamePresetPrompt(preset.id.clone(), preset.name.clone());
        }
        rx = ren_r.x - 6.0;
    }

    let use_r = Rect::new(rx - 86.0, rect.y + (rect.h - 28.0) * 0.5, 86.0, 28.0);
    if draw_button(
        c,
        theme,
        input,
        mem,
        use_r,
        if is_sel { tr("Đang dùng", "Active") } else { tr("Dùng", "Use") },
        None,
        if is_sel { ButtonStyle::ToggleActive } else { ButtonStyle::Secondary },
        !is_sel && state.is_on(),
    ) {
        state.apply_preset(preset, false);
    }

    if is_sel {
        c.draw_glyph(Glyphs::CHECK, use_r.x - 26.0, rect.y, 18.0, rect.h, 13.0, Color::BRAND_GREEN);
    }

    let curve_r = Rect::new(use_r.x - 130.0, rect.y + (rect.h - 24.0) * 0.5, 92.0, 24.0);
    draw_mini_curve(c, curve_r, &preset.gains);
}

// ============================================================================
// PAGE 4: DEVICES (Redesigned compact 2-column top section + segmented latency)
// ============================================================================
fn draw_devices_page(
    c: &mut D2dCanvas<'_>,
    theme: &Theme,
    state: &mut AppState,
    input: &InputState,
    mem: &mut UiMemory,
    x: f32,
    mut y: f32,
    w: f32,
    action: &mut UiAction,
) -> f32 {
    let gap = 14.0;
    let left_w = (w - gap) * 0.56;
    let right_w = w - gap - left_w;

    // Top 2-column layout: Left = Output device picker | Right = Now Playing telemetry
    let real_devs: Vec<_> = state.real_devices().into_iter().cloned().collect();
    let left_h = ((real_devs.len() + 1) as f32 * 34.0 + 46.0).max(182.0);
    let right_h = left_h;

    // Left Card: Output devices
    let lcard = Rect::new(x, y, left_w, left_h);
    c.fill_rrect(lcard.x, lcard.y, lcard.w, lcard.h, 11.0, theme.card_bg);
    c.stroke_rrect(lcard.x, lcard.y, lcard.w, lcard.h, 11.0, theme.border, 1.0);
    c.draw_text(
        tr("Phát âm thanh qua", "Play sound through"),
        lcard.x + 14.0,
        lcard.y + 10.0,
        lcard.w - 28.0,
        24.0,
        FontSpec::ui(13.5, 600),
        theme.text_primary,
        TextAlign::Left,
        VAlign::Center,
    );

    let mut ry = lcard.y + 38.0;
    // Entry 0: Follow Windows default
    let follow_sel = state.config.preferred_device_id.is_none();
    if draw_device_radio_row(
        c, theme, input, mem,
        Rect::new(lcard.x + 8.0, ry, lcard.w - 16.0, 32.0),
        follow_sel, Glyphs::SETTINGS,
        tr("Theo thiết bị mặc định của Windows", "Follow Windows default device"),
        "", false,
    ) {
        state.set_preferred_device(None);
    }
    ry += 34.0;
    for dev in &real_devs {
        let is_sel = state.config.preferred_device_id.as_deref() == Some(dev.id.as_str());
        let saved = state.has_saved_settings(&dev.id);
        if draw_device_radio_row(
            c, theme, input, mem,
            Rect::new(lcard.x + 8.0, ry, lcard.w - 16.0, 32.0),
            is_sel, Glyphs::for_device(Some(dev)),
            &dev.name, device_kind_label(Some(dev)), saved,
        ) {
            state.set_preferred_device(Some(dev.id.clone()));
        }
        ry += 34.0;
    }

    // Right Card: Now playing info
    let rcard = Rect::new(x + left_w + gap, y, right_w, right_h);
    c.fill_rrect(rcard.x, rcard.y, rcard.w, rcard.h, 11.0, theme.card_bg);
    c.stroke_rrect(rcard.x, rcard.y, rcard.w, rcard.h, 11.0, theme.border, 1.0);
    c.draw_text(
        tr("Đang phát", "Now playing"),
        rcard.x + 14.0,
        rcard.y + 10.0,
        rcard.w - 28.0,
        24.0,
        FontSpec::ui(13.5, 600),
        theme.text_primary,
        TextAlign::Left,
        VAlign::Center,
    );
    let rows = [
        (tr("Thiết bị", "Device"), state.active_device_name().to_string()),
        (tr("Kết nối", "Connection"), device_kind_label(state.active_device.as_ref()).to_string()),
        (tr("Thiết bị ảo", "Virtual"), state.virtual_device_name().to_string()),
        (tr("Tần số", "Sample rate"), state.sample_rate_text()),
        (tr("Độ trễ thêm", "Latency"), state.latency_text()),
    ];
    let mut ty = rcard.y + 40.0;
    for (k, v) in rows {
        c.draw_text(k, rcard.x + 14.0, ty, 84.0, 22.0, FontSpec::ui(12.0, 400), theme.text_secondary, TextAlign::Left, VAlign::Center);
        c.draw_text(&v, rcard.x + 100.0, ty, rcard.w - 114.0, 22.0, FontSpec::ui(12.0, 500), theme.text_primary, TextAlign::Left, VAlign::Center);
        ty += 25.0;
    }
    y += left_h + 12.0;

    // Per-device profiles card
    let prof_h = 66.0;
    c.fill_rrect(x, y, w, prof_h, 11.0, theme.card_bg);
    c.stroke_rrect(x, y, w, prof_h, 11.0, theme.border, 1.0);
    c.draw_text(
        tr("Nhớ cài đặt riêng cho từng thiết bị", "Remember settings per device"),
        x + 14.0,
        y + 12.0,
        w - 80.0,
        20.0,
        FontSpec::ui(13.0, 600),
        theme.text_primary,
        TextAlign::Left,
        VAlign::Center,
    );
    c.draw_text(
        tr("Tai nghe và loa tự chuyển preset đã lưu khi kết nối.", "Headphones and speakers restore their own EQ automatically."),
        x + 14.0,
        y + 34.0,
        w - 80.0,
        20.0,
        FontSpec::ui(11.5, 400),
        theme.text_secondary,
        TextAlign::Left,
        VAlign::Center,
    );
    if draw_switch(c, theme, input, mem, x + w - 56.0, y + 22.0, state.config.per_device_profiles, true) {
        state.set_per_device_profiles(!state.config.per_device_profiles);
    }
    y += prof_h + 12.0;

    // Virtual device + Latency row (2 cards side by side!)
    let bot_h = 114.0;
    let vcard = Rect::new(x, y, left_w, bot_h);
    c.fill_rrect(vcard.x, vcard.y, vcard.w, vcard.h, 11.0, theme.card_bg);
    c.stroke_rrect(vcard.x, vcard.y, vcard.w, vcard.h, 11.0, theme.border, 1.0);
    c.draw_text(tr("Thiết bị âm thanh ảo", "Virtual audio device"), vcard.x + 14.0, vcard.y + 12.0, 200.0, 22.0, FontSpec::ui(13.5, 600), theme.text_primary, TextAlign::Left, VAlign::Center);
    let vb_r = Rect::new(vcard.right() - 134.0, vcard.y + 10.0, 120.0, 26.0);
    if draw_button(c, theme, input, mem, vb_r, "VB-CABLE", Some(Glyphs::IMPORT), ButtonStyle::Ghost, true) {
        *action = UiAction::OpenCableUrl;
    }
    let vdevs: Vec<_> = state.virtual_devices().into_iter().cloned().collect();
    let vopts: Vec<DropdownOption> = vdevs
        .iter()
        .map(|d| DropdownOption {
            id: d.id.clone(),
            label: d.name.clone(),
            selected: state.virtual_device.as_ref().map(|v| v.id.as_str()) == Some(d.id.as_str()),
        })
        .collect();
    if let Some(picked) = draw_dropdown(
        c,
        theme,
        input,
        mem,
        5001,
        Rect::new(vcard.x + 14.0, vcard.y + 44.0, vcard.w - 28.0, 32.0),
        state.virtual_device_name(),
        vopts,
        !vdevs.is_empty(),
    ) {
        state.set_virtual_device(picked);
    }
    c.draw_text(
        tr("Phím âm lượng Windows vẫn điều khiển loa thật bình thường.", "Windows volume keys still control your real speakers."),
        vcard.x + 14.0,
        vcard.y + 84.0,
        vcard.w - 28.0,
        18.0,
        FontSpec::ui(11.0, 400),
        theme.text_muted,
        TextAlign::Left,
        VAlign::Center,
    );

    // Latency card (Segmented 3-choice — super clean!)
    let lat_card = Rect::new(x + left_w + gap, y, right_w, bot_h);
    c.fill_rrect(lat_card.x, lat_card.y, lat_card.w, lat_card.h, 11.0, theme.card_bg);
    c.stroke_rrect(lat_card.x, lat_card.y, lat_card.w, lat_card.h, 11.0, theme.border, 1.0);
    c.draw_text(tr("Độ trễ xử lý", "Processing latency"), lat_card.x + 14.0, lat_card.y + 12.0, lat_card.w - 28.0, 22.0, FontSpec::ui(13.5, 600), theme.text_primary, TextAlign::Left, VAlign::Center);
    let lat_idx = match state.config.latency {
        LatencyMode::Low => 0,
        LatencyMode::Balanced => 1,
        LatencyMode::Safe => 2,
    };
    if let Some(sel) = draw_segmented(
        c,
        theme,
        input,
        mem,
        Rect::new(lat_card.x + 14.0, lat_card.y + 44.0, lat_card.w - 28.0, 32.0),
        &[tr("Thấp", "Low"), tr("Cân bằng", "Balanced"), tr("An toàn", "Safe")],
        lat_idx,
        true,
    ) {
        let mode = match sel {
            0 => LatencyMode::Low,
            2 => LatencyMode::Safe,
            _ => LatencyMode::Balanced,
        };
        state.set_latency(mode);
    }
    let lat_hint = match state.config.latency {
        LatencyMode::Low => tr("≈ 45 ms: chơi game, xem phim; cần máy ổn định.", "≈ 45 ms: gaming & video; needs steady PC."),
        LatencyMode::Balanced => tr("≈ 65 ms: khuyên dùng cho hầu hết thiết bị.", "≈ 65 ms: recommended for most devices."),
        LatencyMode::Safe => tr("≈ 120 ms: chống lụp bụp trên loa Bluetooth/driver yếu.", "≈ 120 ms: prevents crackles on tricky drivers."),
    };
    c.draw_text(lat_hint, lat_card.x + 14.0, lat_card.y + 84.0, lat_card.w - 28.0, 20.0, FontSpec::ui(11.0, 400), theme.text_muted, TextAlign::Left, VAlign::Center);
    y += bot_h + 12.0;

    // Bluetooth note (when active)
    if state.active_device.as_ref().map(|d| d.is_bluetooth()).unwrap_or(false) {
        let bh = 66.0;
        c.fill_rrect(x, y, w, bh, 11.0, theme.card_bg);
        c.stroke_rrect(x, y, w, bh, 11.0, theme.border, 1.0);
        c.draw_text(
            tr(
                "Bluetooth: Windows nén âm thanh bằng SBC / AAC / aptX. NavTune chỉnh âm trước khi nén nên nghe rõ và chắc hơn, nhưng không khôi phục chi tiết đã mất do nén.",
                "Bluetooth: Windows compresses audio with SBC / AAC / aptX. NavTune shapes audio before compression for fuller clarity, but cannot restore details lost to the codec.",
            ),
            x + 14.0,
            y + 12.0,
            w - 28.0,
            bh - 24.0,
            FontSpec::ui_wrap(11.5, 400),
            theme.text_secondary,
            TextAlign::Left,
            VAlign::Center,
        );
        y += bh + 12.0;
    }

    y
}

fn draw_device_radio_row(
    c: &mut D2dCanvas<'_>,
    theme: &Theme,
    input: &InputState,
    mem: &mut UiMemory,
    rect: Rect,
    selected: bool,
    glyph: &str,
    name: &str,
    kind: &str,
    has_saved: bool,
) -> bool {
    let hov = mem.active_drag.is_none() && rect.contains(input.mx, input.my);
    if hov {
        mem.cursor_hand = true;
        c.fill_rrect(rect.x, rect.y, rect.w, rect.h, 7.0, theme.control_bg);
    }
    let clicked = hov && input.left_pressed;

    let cy = rect.y + rect.h * 0.5;
    let rx = rect.x + 14.0;
    if selected {
        c.fill_brand_circle(rx, cy, 7.5);
        c.fill_circle(rx, cy, 3.0, Color::WHITE);
    } else {
        c.stroke_circle(rx, cy, 7.0, theme.border_strong, 1.5);
    }
    c.draw_glyph(glyph, rect.x + 28.0, rect.y, 20.0, rect.h, 13.5, Color::BRAND_ACCENT);

    let kind_w = if kind.is_empty() { 0.0 } else { 92.0 };
    let star_w = if has_saved { 18.0 } else { 0.0 };
    c.draw_text(
        name,
        rect.x + 52.0,
        rect.y,
        (rect.w - 60.0 - kind_w - star_w).max(60.0),
        rect.h,
        FontSpec::ui(12.5, if selected { 600 } else { 400 }),
        theme.text_primary,
        TextAlign::Left,
        VAlign::Center,
    );
    if !kind.is_empty() {
        c.draw_text(
            kind,
            rect.right() - kind_w - star_w - 6.0,
            rect.y,
            kind_w,
            rect.h,
            FontSpec::ui(11.0, 400),
            theme.text_muted,
            TextAlign::Right,
            VAlign::Center,
        );
    }
    if has_saved {
        c.draw_glyph(Glyphs::STAR_FILL, rect.right() - 20.0, rect.y, 16.0, rect.h, 10.5, Color::BRAND_ACCENT);
    }
    clicked
}

// ============================================================================
// PAGE 5: SETTINGS (Clean 2x2 data actions, zero lonely wrapped buttons!)
// ============================================================================
fn draw_settings_page(
    c: &mut D2dCanvas<'_>,
    theme: &Theme,
    state: &mut AppState,
    input: &InputState,
    mem: &mut UiMemory,
    x: f32,
    mut y: f32,
    w: f32,
    action: &mut UiAction,
) -> f32 {
    // General
    c.draw_text(tr("Chung", "General"), x + 2.0, y, 200.0, 20.0, FontSpec::ui(12.5, 600), theme.text_secondary, TextAlign::Left, VAlign::Center);
    y += 23.0;
    let gen_h = 136.0;
    c.draw_glass_card(x, y, w, gen_h, 12.0, theme.card_bg, theme.border, theme.dark);

    // Language
    c.draw_text(tr("Ngôn ngữ", "Language"), x + 16.0, y + 8.0, 200.0, 30.0, FontSpec::ui(13.0, 500), theme.text_primary, TextAlign::Left, VAlign::Center);
    let cur_lang = AppLanguage::parse(&state.config.language);
    let lang_opts: Vec<DropdownOption> = AppLanguage::ALL
        .iter()
        .map(|&l| DropdownOption {
            id: l.code().to_string(),
            label: l.title().to_string(),
            selected: l == cur_lang,
        })
        .collect();
    if let Some(picked) = draw_dropdown(
        c, theme, input, mem, 6001,
        Rect::new(x + w - 204.0, y + 8.0, 188.0, 30.0),
        cur_lang.title(), lang_opts, true,
    ) {
        state.set_language(AppLanguage::parse(&picked));
    }
    c.draw_line(x + 16.0, y + 46.0, x + w - 16.0, y + 46.0, theme.separator, 1.0);

    // Launch at login
    c.draw_text(tr("Khởi động cùng Windows", "Launch at sign-in"), x + 16.0, y + 50.0, w - 90.0, 36.0, FontSpec::ui(13.0, 400), theme.text_primary, TextAlign::Left, VAlign::Center);
    let autostart = AutoStart::is_enabled();
    if draw_switch(c, theme, input, mem, x + w - 58.0, y + 57.0, autostart, true) {
        AutoStart::set(!autostart);
        state.dirty_ui = true;
    }
    c.draw_line(x + 16.0, y + 90.0, x + w - 16.0, y + 90.0, theme.separator, 1.0);

    // Close to tray
    c.draw_text(tr("Đóng cửa sổ thì NavTune vẫn chạy ở khay hệ thống (giải phóng RAM giao diện)", "Keep NavTune running in the tray when closed (frees UI memory)"), x + 16.0, y + 94.0, w - 90.0, 36.0, FontSpec::ui(13.0, 400), theme.text_primary, TextAlign::Left, VAlign::Center);
    if draw_switch(c, theme, input, mem, x + w - 58.0, y + 101.0, state.config.close_to_tray, true) {
        state.set_close_to_tray(!state.config.close_to_tray);
    }
    y += gen_h + 10.0;

    // Appearance & Now Playing (Style + Mini Art Mode + Dynamic Background + Auto Mini-Player)
    c.draw_text(tr("Giao diện & Phát nhạc", "Appearance & Now Playing"), x + 2.0, y, 260.0, 20.0, FontSpec::ui(12.5, 600), theme.text_secondary, TextAlign::Left, VAlign::Center);
    let open_mini_w = 152.0;
    if draw_button(
        c,
        theme,
        input,
        mem,
        Rect::new(x + w - open_mini_w, y - 4.0, open_mini_w, 26.0),
        tr("Mở màn hình nhỏ", "Open mini player"),
        Some(Glyphs::MINI_PLAYER),
        ButtonStyle::Ghost,
        true,
    ) {
        *action = UiAction::ToggleMiniPlayer;
    }
    y += 24.0;
    let music_h = 268.0;
    c.draw_glass_card(x, y, w, music_h, 12.0, theme.card_bg, theme.border, theme.dark);

    // Row 1: Theme Style Picker (5 curated styles!)
    c.draw_text(
        tr("Phong cách giao diện (Style)", "Interface style"),
        x + 16.0, y + 8.0, 240.0, 30.0, FontSpec::ui(13.0, 500), theme.text_primary, TextAlign::Left, VAlign::Center,
    );
    let cur_style = ThemeStyle::parse(&state.config.theme_style);
    let style_opts: Vec<DropdownOption> = ThemeStyle::ALL
        .iter()
        .map(|&s| DropdownOption {
            id: s.code().to_string(),
            label: s.title().to_string(),
            selected: s == cur_style,
        })
        .collect();
    if let Some(picked) = draw_dropdown(
        c, theme, input, mem, 6002,
        Rect::new(x + w - 216.0, y + 8.0, 200.0, 30.0),
        cur_style.title(), style_opts, true,
    ) {
        state.set_theme_style(&picked);
        *action = UiAction::SyncThemeChrome;
    }
    c.draw_line(x + 16.0, y + 46.0, x + w - 16.0, y + 46.0, theme.separator, 1.0);

    // Row 2: Mini-Player Visual Mode (Spinning Vinyl | Rounded Card | Live 60 FPS Video)
    c.draw_text(
        tr("Kiểu thẻ nổi phát nhạc", "Mini player display style"),
        x + 16.0, y + 54.0, 220.0, 30.0, FontSpec::ui(13.0, 500), theme.text_primary, TextAlign::Left, VAlign::Center,
    );
    let art_idx = match state.config.mini_art_style.as_str() {
        "card" => 1,
        "video" => 2,
        _ => 0,
    };
    if let Some(sel) = draw_segmented(
        c,
        theme,
        input,
        mem,
        Rect::new(x + w - 318.0, y + 54.0, 302.0, 30.0),
        &[
            tr("Đĩa than xoay", "Spinning vinyl"),
            tr("Ảnh bo góc", "Cover card"),
            tr("Video 60fps", "Live 60fps"),
        ],
        art_idx,
        true,
    ) {
        let code = match sel {
            1 => "card",
            2 => "video",
            _ => "vinyl",
        };
        state.set_mini_art_style(code);
        *action = UiAction::SyncMiniMode;
    }
    c.draw_line(x + 16.0, y + 92.0, x + w - 16.0, y + 92.0, theme.separator, 1.0);

    // Row 3: Mini-Player Visualizer Style (8 styles)
    c.draw_text(
        tr("Kiểu sóng nhạc thẻ nổi", "Mini player visualizer"),
        x + 16.0, y + 100.0, 220.0, 30.0, FontSpec::ui(13.0, 500), theme.text_primary, TextAlign::Left, VAlign::Center,
    );
    let viz_choices: [(&str, &str); 8] = [
        ("bars", tr("Sóng màu", "Gradient bars")),
        ("wmp_green", tr("Thanh xanh WMP", "WMP Green")),
        ("vu_meter", tr("Đồng hồ VU", "VU Meter")),
        ("oscilloscope", tr("Dao động ký (Winamp)", "Oscilloscope")),
        ("mirror", tr("Gương đối xứng (NCS)", "Mirror Spectrum")),
        ("radial", tr("Vòng tròn (Trap Nation)", "Radial Ring")),
        ("ribbons", tr("Dải sóng (Apple Music)", "Flowing Ribbons")),
        ("soundcloud", tr("Sóng SoundCloud", "SoundCloud")),
    ];
    let cur_viz = state.config.mini_visualizer_style.as_str();
    let cur_viz_label = viz_choices
        .iter()
        .find(|(id, _)| *id == cur_viz)
        .map(|(_, l)| *l)
        .unwrap_or(viz_choices[0].1);
    let viz_opts: Vec<DropdownOption> = viz_choices
        .iter()
        .map(|&(id, label)| DropdownOption {
            id: id.to_string(),
            label: label.to_string(),
            selected: id == cur_viz,
        })
        .collect();
    if let Some(picked) = draw_dropdown(
        c,
        theme,
        input,
        mem,
        6003,
        Rect::new(x + w - 236.0, y + 100.0, 220.0, 30.0),
        cur_viz_label,
        viz_opts,
        true,
    ) {
        state.set_mini_visualizer_style(&picked);
    }
    c.draw_line(x + 16.0, y + 138.0, x + w - 16.0, y + 138.0, theme.separator, 1.0);

    // Row 4: Portrait layout switch for mini player
    c.draw_text(
        tr("Thẻ nổi phát nhạc dạng dọc (Portrait — sóng nhạc lớn hơn)", "Portrait floating mini player (larger visualizer stage)"),
        x + 16.0, y + 142.0, w - 90.0, 36.0, FontSpec::ui(13.0, 400), theme.text_primary, TextAlign::Left, VAlign::Center,
    );
    if draw_switch(c, theme, input, mem, x + w - 58.0, y + 149.0, state.config.mini_portrait, true) {
        state.toggle_mini_portrait();
        *action = UiAction::SyncMiniMode;
    }
    c.draw_line(x + 16.0, y + 182.0, x + w - 16.0, y + 182.0, theme.separator, 1.0);

    // Row 5: Dynamic background switch
    c.draw_text(
        tr("Nền phát nhạc động (Ambient Glow + ảnh bìa mờ đổi màu theo bài hát)", "Dynamic music background (Ambient Glow + blurred album cover)"),
        x + 16.0, y + 186.0, w - 90.0, 36.0, FontSpec::ui(13.0, 400), theme.text_primary, TextAlign::Left, VAlign::Center,
    );
    if draw_switch(c, theme, input, mem, x + w - 58.0, y + 193.0, state.config.dynamic_background, true) {
        state.set_dynamic_background(!state.config.dynamic_background);
    }
    c.draw_line(x + 16.0, y + 226.0, x + w - 16.0, y + 226.0, theme.separator, 1.0);

    // Row 6: Auto mini player switch
    c.draw_text(
        tr("Tự hiện màn hình nhỏ nổi khi Spotify, YouTube… đang phát nhạc", "Auto-show floating mini player when Spotify, YouTube… starts playing"),
        x + 16.0, y + 230.0, w - 90.0, 36.0, FontSpec::ui(13.0, 400), theme.text_primary, TextAlign::Left, VAlign::Center,
    );
    if draw_switch(c, theme, input, mem, x + w - 58.0, y + 237.0, state.config.auto_mini_player, true) {
        state.set_auto_mini_player(!state.config.auto_mini_player);
    }
    y += music_h + 10.0;

    // Privacy
    let priv_h = 50.0;
    c.fill_rrect(x, y, w, priv_h, 11.0, theme.card_bg);
    c.stroke_rrect(x, y, w, priv_h, 11.0, theme.border, 1.0);
    c.draw_glyph(Glyphs::SHIELD, x + 14.0, y, 22.0, priv_h, 16.5, Color::BRAND_ACCENT);
    c.draw_text(
        tr(
            "Âm thanh chỉ được xử lý ngay trên máy, không ghi lại và không gửi đi đâu. NavTune không cần quyền quản trị và không cài driver.",
            "Audio is processed only on this PC: never recorded or sent anywhere. NavTune needs no administrator rights and installs no driver.",
        ),
        x + 44.0,
        y + 8.0,
        w - 60.0,
        priv_h - 16.0,
        FontSpec::ui_wrap(11.5, 400),
        theme.text_secondary,
        TextAlign::Left,
        VAlign::Center,
    );
    y += priv_h + 10.0;

    // Data (neat 2x2 grid!)
    c.draw_text(tr("Dữ liệu & Công cụ", "Data & Tools"), x + 2.0, y, 200.0, 20.0, FontSpec::ui(12.5, 600), theme.text_secondary, TextAlign::Left, VAlign::Center);
    y += 23.0;
    let data_h = 88.0;
    c.draw_glass_card(x, y, w, data_h, 12.0, theme.card_bg, theme.border, theme.dark);
    let bw = (w - 38.0) * 0.5;
    let r1 = y + 10.0;
    let r2 = y + 48.0;
    if draw_button(c, theme, input, mem, Rect::new(x + 14.0, r1, bw, 30.0), tr("Xem lại hướng dẫn ban đầu", "Show welcome guide again"), None, ButtonStyle::Secondary, true) {
        state.welcome_requested = true;
        state.dirty_ui = true;
    }
    if draw_button(c, theme, input, mem, Rect::new(x + 24.0 + bw, r1, bw, 30.0), tr("Mở cài đặt âm thanh Windows", "Open Windows sound settings"), None, ButtonStyle::Secondary, true) {
        *action = UiAction::OpenSoundSettings;
    }
    if draw_button(c, theme, input, mem, Rect::new(x + 14.0, r2, bw, 30.0), tr("Mở thư mục nhật ký", "Open log folder"), None, ButtonStyle::Secondary, true) {
        *action = UiAction::OpenLogFolder;
    }
    if draw_button(c, theme, input, mem, Rect::new(x + 24.0 + bw, r2, bw, 30.0), tr("Khôi phục âm thanh mặc định…", "Reset sound settings…"), Some(Glyphs::RESET), ButtonStyle::Secondary, true) {
        *action = UiAction::ResetAllSoundConfirm;
    }
    y += data_h + 10.0;

    // About
    let about_h = 74.0;
    c.draw_glass_card(x, y, w, about_h, 12.0, theme.card_bg, theme.border, theme.dark);
    c.draw_brand_icon(x + 16.0, y + 12.0, 48.0, true);
    c.draw_text("NavTune", x + 78.0, y + 10.0, 200.0, 22.0, FontSpec::ui(16.5, 700), theme.text_primary, TextAlign::Left, VAlign::Center);
    let ver = if L10n::is_vietnamese() {
        format!("Phiên bản {APP_VERSION} cho Windows (Rust Native)")
    } else {
        format!("Version {APP_VERSION} for Windows (Rust Native)")
    };
    c.draw_text(&ver, x + 78.0, y + 32.0, 320.0, 17.0, FontSpec::ui(12.0, 500), theme.text_secondary, TextAlign::Left, VAlign::Center);
    c.draw_text(
        tr("Ứng dụng miễn phí thuộc hệ sinh thái navtools.vn.", "A free app from the navtools.vn family."),
        x + 78.0,
        y + 49.0,
        360.0,
        15.0,
        FontSpec::ui(11.0, 400),
        theme.text_muted,
        TextAlign::Left,
        VAlign::Center,
    );
    if draw_button(c, theme, input, mem, Rect::new(x + w - 128.0, y + 21.0, 112.0, 32.0), "navtools.vn", Some(Glyphs::GLOBE), ButtonStyle::Secondary, true) {
        *action = UiAction::OpenWebsite;
    }

    y + about_h + 10.0
}

// ============================================================================
// ONBOARDING MODAL OVERLAY
// ============================================================================
fn draw_onboarding(
    c: &mut D2dCanvas<'_>,
    theme: &Theme,
    state: &mut AppState,
    input: &InputState,
    mem: &mut UiMemory,
    win_w: f32,
    win_h: f32,
    action: &mut UiAction,
) {
    c.fill_rect(0.0, 0.0, win_w, win_h, theme.smoke_bg);
    let cw = 560.0f32.min(win_w - 40.0);
    let ch = 528.0f32.min(win_h - 36.0);
    let cx = (win_w - cw) * 0.5;
    let cy = (win_h - ch) * 0.5;

    c.fill_rrect(cx - 4.0, cy + 8.0, cw + 8.0, ch + 6.0, 16.0, Color::rgba(0, 0, 0, 96));
    c.fill_rrect(cx, cy, cw, ch, 14.0, theme.card_bg);
    c.stroke_rrect(cx, cy, cw, ch, 14.0, theme.border_strong, 1.0);

    // Language switch top right
    let lang_idx = if L10n::is_vietnamese() { 0 } else { 1 };
    if let Some(sel) = draw_segmented(
        c, theme, input, mem,
        Rect::new(cx + cw - 196.0, cy + 16.0, 176.0, 30.0),
        &["Tiếng Việt", "English"],
        lang_idx, true,
    ) {
        state.set_language(if sel == 0 { AppLanguage::Vietnamese } else { AppLanguage::English });
    }

    // Center brand logo with soft halo
    let logo_x = cx + (cw - 76.0) * 0.5;
    let logo_y = cy + 36.0;
    c.fill_circle(logo_x + 38.0, logo_y + 42.0, 44.0, Color::BRAND_ACCENT.with_alpha(0.24));
    c.draw_brand_icon(logo_x, logo_y, 76.0, true);

    c.draw_text(
        tr("Chào mừng đến với NavTune", "Welcome to NavTune"),
        cx + 24.0, logo_y + 88.0, cw - 48.0, 32.0,
        FontSpec::ui(24.0, 700), theme.text_primary, TextAlign::Center, VAlign::Center,
    );
    c.draw_text(
        tr("Âm thanh hay hơn, siêu nhẹ cho mọi thứ anh nghe trên máy tính.", "Better, ultra-lightweight sound for everything you hear on your PC."),
        cx + 24.0, logo_y + 122.0, cw - 48.0, 22.0,
        FontSpec::ui(13.0, 400), theme.text_secondary, TextAlign::Center, VAlign::Center,
    );

    let features = [
        (
            Glyphs::EQUALIZER,
            tr("EQ đồ hoạ, EQ tham số và 24 preset", "Graphic & parametric EQ, 24 presets"),
            tr("Bolero, V-Pop, Rock, EDM, Jazz… và tự chọn preset theo nội dung.", "Bolero, V-Pop, Rock, EDM, Jazz… plus smart auto-preset by content."),
        ),
        (
            Glyphs::EFFECTS,
            tr("Hiệu ứng nâng cao thời gian thực", "Real-time audio effects"),
            tr("Bass, độ trong, không gian 3D, cân bằng và tăng âm lượng chống vỡ tiếng.", "Bass, clarity, 3D space, volume leveler and clipping-safe boost."),
        ),
        (
            Glyphs::APPS,
            tr("Riêng cho từng thiết bị và ứng dụng", "Per device and per app"),
            tr("Tai nghe và loa nhớ cài đặt riêng; tắt tiếng hoặc chỉnh âm từng ứng dụng.", "Headphones and speakers remember profiles; mute or scale any app."),
        ),
    ];

    let mut fy = logo_y + 162.0;
    for (g, title, desc) in features {
        draw_icon_badge(c, cx + 44.0, fy, 34.0, g);
        c.draw_text(title, cx + 90.0, fy - 1.0, cw - 134.0, 19.0, FontSpec::ui(13.5, 600), theme.text_primary, TextAlign::Left, VAlign::Center);
        c.draw_text(desc, cx + 90.0, fy + 18.0, cw - 134.0, 18.0, FontSpec::ui(12.0, 400), theme.text_secondary, TextAlign::Left, VAlign::Center);
        fy += 48.0;
    }

    // Virtual device inset note
    let note_h = if state.virtual_device.is_none() { 94.0 } else { 72.0 };
    let note_r = Rect::new(cx + 28.0, fy + 6.0, cw - 56.0, note_h);
    c.fill_rrect(note_r.x, note_r.y, note_r.w, note_r.h, 10.0, theme.inset_bg);
    c.stroke_rrect(note_r.x, note_r.y, note_r.w, note_r.h, 10.0, theme.border, 1.0);
    c.draw_glyph(Glyphs::SHIELD, note_r.x + 12.0, note_r.y + 12.0, 20.0, 20.0, 16.0, Color::BRAND_ACCENT);
    c.draw_text(
        &state.onboarding_note(),
        note_r.x + 40.0,
        note_r.y + 10.0,
        note_r.w - 52.0,
        52.0,
        FontSpec::ui_wrap(11.5, 400),
        theme.text_secondary,
        TextAlign::Left,
        VAlign::Top,
    );
    if state.virtual_device.is_none() {
        if draw_button(
            c, theme, input, mem,
            Rect::new(note_r.x + 40.0, note_r.bottom() - 34.0, 168.0, 26.0),
            tr("Tải VB-CABLE (miễn phí)", "Get VB-CABLE (free)"),
            Some(Glyphs::IMPORT), ButtonStyle::Secondary, true,
        ) {
            *action = UiAction::OpenCableUrl;
        }
    }

    // CTA gradient button
    let cta_w = 210.0;
    let cta_r = Rect::new(cx + (cw - cta_w) * 0.5, cy + ch - 54.0, cta_w, 38.0);
    if draw_button(
        c, theme, input, mem, cta_r,
        tr("Bắt đầu sử dụng", "Get started"),
        None, ButtonStyle::PrimaryGradient, true,
    ) {
        state.complete_onboarding();
    }
}
