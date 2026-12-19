use navtune_core::model::tr;

use crate::state::AppState;
use crate::ui::d2d::{D2dCanvas, FontSpec, TextAlign, VAlign};
use crate::ui::pages::UiAction;
use crate::ui::theme::{Color, Glyphs, Theme, ThemeStyle};
use crate::ui::widgets::{InputState, Rect, UiMemory};

pub const MINI_WIDTH: f32 = 368.0;
pub const MINI_HEIGHT: f32 = 186.0;
pub const MINI_VIDEO_WIDTH: f32 = 382.0;
pub const MINI_VIDEO_HEIGHT: f32 = 328.0;

pub fn mini_size(state: &AppState) -> (f32, f32) {
    if state.mini_video_mode {
        (MINI_VIDEO_WIDTH, MINI_VIDEO_HEIGHT)
    } else {
        (MINI_WIDTH, MINI_HEIGHT)
    }
}

/// Logical rectangle where DWM composites the live 60 FPS GPU video mirror in Video Mode.
pub fn mini_video_rect(w: f32) -> Rect {
    Rect::new(14.0, 44.0, (w - 28.0).max(120.0), 198.0)
}

/// Renders the Dual-Mode Floating Corner Mini-Player:
/// - Default: Animated Spinning Vinyl Disc + articulated tonearm + bass-reactive aurora + 36-bar visualizer.
/// - Live Video Mode: 16:9 hardware-composited 60 FPS DWM Live Mirror + slim visualizer + full media/EQ controls.
pub fn draw_mini_player(
    c: &mut D2dCanvas<'_>,
    theme: &Theme,
    state: &mut AppState,
    input: &mut InputState,
    mem: &mut UiMemory,
    w: f32,
    h: f32,
) -> (UiAction, bool) {
    mem.begin_frame(input, h);

    // Sync album art & advance smooth color morph, bass energy, spinning vinyl & tonearm physics
    let thumb_slice = state
        .media
        .as_ref()
        .and_then(|m| m.thumbnail.as_deref())
        .map(|v| v.as_slice());
    let cover_pal = c.sync_album_art(state.media_revision, thumb_slice);
    state.step_ambient_visuals(cover_pal);

    let pal = state.smooth_palette;
    let bass = state.smooth_bass;

    // 1. Style-aware base surface + rich blurred album art + bass-reactive aurora
    let style = ThemeStyle::parse(&state.config.theme_style);
    let base_bg = theme.sidebar_bg;
    c.clear(base_bg);

    let glow_strength = if state.config.dynamic_background {
        let raw = if state.has_playing_media() || state.is_processing() || state.preview_mode {
            1.28
        } else {
            0.72
        };
        raw * style.glow_multiplier()
    } else {
        0.30 * style.glow_multiplier()
    };
    if glow_strength > 0.05 {
        c.draw_ambient_backdrop(0.0, 0.0, w, h, 14.0, pal, bass, theme.dark, glow_strength);
    }

    let veil = if style == ThemeStyle::Minimal {
        Color::rgba(9, 10, 14, 210)
    } else if theme.dark {
        Color::rgba(11, 13, 22, if style == ThemeStyle::Neon { 94 } else { 112 })
    } else {
        Color::rgba(255, 255, 255, 134)
    };
    c.fill_rect(0.0, 0.0, w, h, veil);

    // Outer glass rim + luminous top gradient specular highlight
    let rim = if style == ThemeStyle::Neon {
        theme.border_strong
    } else if theme.dark {
        Color::rgba(255, 255, 255, 50)
    } else {
        Color::rgba(15, 23, 42, 28)
    };
    c.stroke_rrect(0.5, 0.5, w - 1.0, h - 1.0, 14.0, rim, 1.0);
    c.draw_grad_line(
        22.0,
        1.2,
        w - 22.0,
        1.2,
        &[
            (0.0, pal[0].with_alpha(0.0)),
            (
                0.25,
                pal[0]
                    .lerp(Color::WHITE, 0.55)
                    .with_alpha(if theme.dark { 0.52 } else { 0.65 }),
            ),
            (
                0.75,
                pal[2]
                    .lerp(Color::WHITE, 0.55)
                    .with_alpha(if theme.dark { 0.48 } else { 0.60 }),
            ),
            (1.0, pal[2].with_alpha(0.0)),
        ],
        1.2,
    );

    let mut action = UiAction::None;
    let mut hit_any = false;

    let (source_txt, title_txt, artist_txt, is_playing) = if let Some(ref m) = state.media {
        let st = if m.is_playing {
            tr("Đang phát", "Playing")
        } else {
            tr("Tạm dừng", "Paused")
        };
        let src = if m.source.is_empty() {
            st.to_string()
        } else {
            format!("{} · {}", m.source, st)
        };
        let art = if m.artist.is_empty() {
            state.active_device_name().to_string()
        } else {
            m.artist.clone()
        };
        (src, m.title.clone(), art, m.is_playing)
    } else {
        (
            format!("NavTune · {}", state.status_text()),
            tr("Sẵn sàng phát nhạc", "Ready for music").to_string(),
            state.active_device_name().to_string(),
            false,
        )
    };

    // Shared top-right action buttons
    let close_r = Rect::new(w - 37.0, 10.0, 25.0, 25.0);
    let expand_r = Rect::new(close_r.x - 30.0, 10.0, 25.0, 25.0);
    let mode_r = Rect::new(expand_r.x - 30.0, 10.0, 25.0, 25.0);
    let crop_r = Rect::new(mode_r.x - 30.0, 10.0, 25.0, 25.0);

    // Video/Vinyl mode toggle button
    let (mode_hov, mode_click) = draw_circle_icon_btn(
        c,
        theme,
        input,
        mem,
        mode_r,
        if state.mini_video_mode { Glyphs::VINYL } else { Glyphs::VIDEO },
        10.8,
        if state.mini_video_mode {
            CircleStyle::AccentGlass
        } else {
            CircleStyle::Glass
        },
        true,
        pal,
    );
    if mode_hov {
        hit_any = true;
    }
    if mode_click {
        action = UiAction::ToggleMiniVideo;
    }

    // In Video mode: Smart Crop / Full Fit button; in Vinyl/Card mode: 1-click Theme Style cycler!
    if state.mini_video_mode {
        let (crop_hov, crop_click) = draw_circle_icon_btn(
            c,
            theme,
            input,
            mem,
            crop_r,
            Glyphs::CROP,
            10.5,
            if state.mini_video_crop {
                CircleStyle::AccentGlass
            } else {
                CircleStyle::Glass
            },
            true,
            pal,
        );
        if crop_hov {
            hit_any = true;
        }
        if crop_click {
            action = UiAction::ToggleMiniVideoCrop;
        }
    } else {
        let (sty_hov, sty_click) = draw_circle_icon_btn(
            c,
            theme,
            input,
            mem,
            crop_r,
            Glyphs::EFFECTS,
            10.5,
            if style != ThemeStyle::Auto {
                CircleStyle::AccentGlass
            } else {
                CircleStyle::Glass
            },
            true,
            pal,
        );
        if sty_hov {
            hit_any = true;
        }
        if sty_click {
            action = UiAction::CycleThemeStyle;
        }
    }

    let (exp_hov, exp_click) = draw_circle_icon_btn(
        c,
        theme,
        input,
        mem,
        expand_r,
        Glyphs::EXPAND,
        10.2,
        CircleStyle::Glass,
        true,
        pal,
    );
    if exp_hov {
        hit_any = true;
    }
    if exp_click {
        action = UiAction::OpenMainWindow;
    }

    let (cls_hov, cls_click) = draw_circle_icon_btn(
        c,
        theme,
        input,
        mem,
        close_r,
        Glyphs::CLOSE,
        9.8,
        CircleStyle::CloseGlass,
        true,
        pal,
    );
    if cls_hov {
        hit_any = true;
    }
    if cls_click {
        action = UiAction::CloseMiniPlayer;
    }

    let (viz_r, row_y) = if state.mini_video_mode {
        // --- MODE B: LIVE 60 FPS VIDEO MIRROR LAYOUT ---
        let dot_col = if is_playing { Color::BRAND_GREEN } else { pal[0] };
        if is_playing {
            c.fill_circle(21.0, 22.5, 5.2, Color::BRAND_GREEN.with_alpha(0.28));
        }
        c.fill_circle(21.0, 22.5, 3.0, dot_col);
        let title_w = (crop_r.x - 36.0).max(80.0);
        c.draw_text(
            &title_txt,
            30.0,
            12.0,
            title_w,
            21.0,
            FontSpec::ui(13.0, 700),
            theme.text_primary,
            TextAlign::Left,
            VAlign::Center,
        );

        // 16:9 Live Video Viewport frame (DWM GPU thumbnail composites cleanly right inside!)
        let vr = mini_video_rect(w);
        c.fill_rrect(
            vr.x - 1.0,
            vr.y - 1.0,
            vr.w + 2.0,
            vr.h + 2.0,
            11.0,
            Color::rgba(6, 8, 15, 220),
        );
        c.stroke_rrect(
            vr.x - 1.0,
            vr.y - 1.0,
            vr.w + 2.0,
            vr.h + 2.0,
            11.0,
            pal[0].with_alpha(0.42),
            1.2,
        );

        if state.preview_mode {
            // Render rich preview mockup inside viewport during screenshot generation
            if let Some(bmp) = c.art_cache.cover.clone() {
                c.draw_rounded_bitmap(&bmp, vr.x, vr.y, vr.w, vr.h, 10.0, 0.96);
            }
            c.fill_rrect(vr.x + 10.0, vr.y + 10.0, 88.0, 22.0, 11.0, Color::rgba(10, 12, 20, 190));
            c.fill_circle(vr.x + 21.0, vr.y + 21.0, 3.5, Color::BRAND_RED);
            c.draw_text(
                "LIVE 60 FPS",
                vr.x + 28.0,
                vr.y + 10.0,
                66.0,
                22.0,
                FontSpec::ui(10.0, 700),
                Color::WHITE,
                TextAlign::Left,
                VAlign::Center,
            );
        } else {
            // Helpful fallback notice (automatically covered by GPU video when source window is visible)
            let msg = state.mini_video_status.as_deref().unwrap_or_else(|| {
                tr(
                    "Đang kết nối khung hình trực tiếp…\nHãy mở cửa sổ trình duyệt / trình phát (không thu nhỏ).",
                    "Connecting to live video window…\nKeep the browser or player window restored (not minimized).",
                )
            });
            c.draw_glyph(Glyphs::VIDEO, vr.x, vr.y + 52.0, vr.w, 34.0, 26.0, theme.text_muted);
            c.draw_text(
                msg,
                vr.x + 24.0,
                vr.y + 94.0,
                vr.w - 48.0,
                64.0,
                FontSpec::ui_wrap(12.0, 500),
                theme.text_secondary,
                TextAlign::Center,
                VAlign::Top,
            );
        }

        (Rect::new(14.0, 250.0, w - 28.0, 24.0), 281.0)
    } else {
        // --- MODE A: SPINNING VINYL DISC (or ROUNDED COVER CARD) LAYOUT ---
        let is_card_art = state.config.mini_art_style == "card";
        if is_card_art {
            let art_x = 15.0;
            let art_y = 15.0;
            let art_sz = 64.0;
            let art_r = Rect::new(art_x, art_y, art_sz, art_sz);
            if art_r.contains(input.mx, input.my) && state.media.is_some() && mem.active_drag.is_none() {
                hit_any = true;
                mem.cursor_hand = true;
                if input.left_pressed {
                    state.media_toggle_play();
                }
            }
            c.fill_radial_glow(
                art_x + art_sz * 0.5,
                art_y + art_sz * 0.58,
                48.0 + bass * 10.0,
                44.0 + bass * 10.0,
                pal[0].with_alpha(if theme.dark { 0.42 } else { 0.25 }),
                pal[0].with_alpha(0.0),
            );
            c.fill_rrect(
                art_x + 1.0,
                art_y + 4.0,
                art_sz - 2.0,
                art_sz - 2.0,
                13.0,
                Color::rgba(0, 0, 0, if theme.dark { 96 } else { 42 }),
            );
            c.draw_album_cover_tile(art_x, art_y, art_sz, 13.0, pal, Glyphs::MUSIC);
            c.stroke_rrect(
                art_x + 0.5,
                art_y + 0.5,
                art_sz - 1.0,
                art_sz - 1.0,
                12.5,
                Color::rgba(255, 255, 255, if theme.dark { 62 } else { 140 }),
                1.0,
            );
        } else {
            let disc_cx = 47.0;
            let disc_cy = 48.0;
            let disc_r = 31.0;
            let disc_hit = (input.mx - disc_cx).hypot(input.my - disc_cy) <= disc_r + 3.0;
            if disc_hit && state.media.is_some() && mem.active_drag.is_none() {
                hit_any = true;
                mem.cursor_hand = true;
                if input.left_pressed {
                    state.media_toggle_play();
                }
            }
            c.draw_spinning_vinyl_disc(
                disc_cx,
                disc_cy,
                disc_r,
                state.vinyl_angle,
                state.tonearm_pos,
                bass,
                pal,
                theme.dark,
            );
        }

        let info_x = 92.0;
        let top_info_w = (crop_r.x - info_x - 8.0).max(70.0);
        let full_info_w = (w - info_x - 15.0).max(80.0);

        let dot_col = if is_playing {
            Color::BRAND_GREEN
        } else if state.is_on() {
            pal[0]
        } else {
            theme.text_muted
        };
        let (stw, _) = c.measure_text(&source_txt, FontSpec::ui(10.5, 600), top_info_w - 20.0);
        let badge_w = (stw + 22.0).min(top_info_w);
        c.fill_rrect(
            info_x,
            15.0,
            badge_w,
            18.0,
            9.0,
            pal[0].with_alpha(if theme.dark { 0.22 } else { 0.14 }),
        );
        if is_playing {
            c.fill_circle(info_x + 9.0, 24.0, 5.2, Color::BRAND_GREEN.with_alpha(0.28));
        }
        c.fill_circle(info_x + 9.0, 24.0, 3.0, dot_col);
        let src_col = if theme.dark {
            pal[0].lerp(Color::WHITE, 0.62)
        } else {
            pal[1].lerp(Color::rgb(15, 23, 42), 0.35)
        };
        c.draw_text(
            &source_txt,
            info_x + 16.0,
            15.0,
            (badge_w - 22.0).max(10.0),
            18.0,
            FontSpec::ui(10.5, 600),
            src_col,
            TextAlign::Left,
            VAlign::Center,
        );

        c.draw_text(
            &title_txt,
            info_x,
            39.0,
            full_info_w,
            21.0,
            FontSpec::ui(14.5, 700),
            theme.text_primary,
            TextAlign::Left,
            VAlign::Center,
        );
        c.draw_text(
            &artist_txt,
            info_x,
            61.0,
            full_info_w,
            16.0,
            FontSpec::ui(12.0, 400),
            theme.text_secondary,
            TextAlign::Left,
            VAlign::Center,
        );

        (Rect::new(15.0, 89.0, w - 30.0, 38.0), 136.0)
    };

    // Live Spectrum Visualizer Strip
    let viz_bg = if theme.dark {
        Color::rgba(7, 9, 17, 135)
    } else {
        Color::rgba(15, 23, 42, 16)
    };
    c.fill_rrect(viz_r.x, viz_r.y, viz_r.w, viz_r.h, 9.0, viz_bg);
    c.stroke_rrect(
        viz_r.x,
        viz_r.y,
        viz_r.w,
        viz_r.h,
        9.0,
        if theme.dark {
            Color::rgba(255, 255, 255, 22)
        } else {
            Color::rgba(15, 23, 42, 18)
        },
        1.0,
    );
    draw_mini_visualizer(c, state, viz_r, pal, is_playing, theme.dark);

    // Bottom Controls Row: [Preset Pill] [EQ badge] ---- [Prev] [Play/Pause Orb] [Next]
    let preset_r = Rect::new(15.0, row_y + 4.0, 142.0, 31.0);
    let preset_hov = mem.active_drag.is_none() && preset_r.contains(input.mx, input.my);
    if preset_hov {
        hit_any = true;
        mem.cursor_hand = true;
        if input.left_pressed || input.wheel_y.abs() > 0.0 {
            state.cycle_next_preset();
        }
    }
    let pill_bg = if preset_hov {
        if theme.dark {
            Color::rgba(255, 255, 255, 36)
        } else {
            Color::rgba(15, 23, 42, 24)
        }
    } else if theme.dark {
        Color::rgba(255, 255, 255, 20)
    } else {
        Color::rgba(255, 255, 255, 175)
    };
    c.fill_rrect(preset_r.x, preset_r.y, preset_r.w, preset_r.h, 15.5, pill_bg);
    c.stroke_rrect(
        preset_r.x,
        preset_r.y,
        preset_r.w,
        preset_r.h,
        15.5,
        pal[0].with_alpha(if preset_hov { 0.68 } else { 0.34 }),
        1.0,
    );
    c.draw_glyph(
        Glyphs::EQUALIZER,
        preset_r.x + 9.0,
        preset_r.y,
        15.0,
        preset_r.h,
        11.5,
        pal[0].lerp(Color::WHITE, if theme.dark { 0.35 } else { 0.0 }),
    );
    let preset_name = state.current_preset_name();
    c.draw_text(
        &preset_name,
        preset_r.x + 28.0,
        preset_r.y,
        preset_r.w - 48.0,
        preset_r.h,
        FontSpec::ui(12.0, 600),
        theme.text_primary,
        TextAlign::Left,
        VAlign::Center,
    );
    c.draw_glyph(
        Glyphs::CHEVRON_RIGHT,
        preset_r.right() - 19.0,
        preset_r.y,
        12.0,
        preset_r.h,
        9.5,
        theme.text_muted,
    );

    // Quick EQ Active/Bypass pill
    let eq_r = Rect::new(preset_r.right() + 8.0, row_y + 4.0, 46.0, 31.0);
    let eq_hov = mem.active_drag.is_none() && eq_r.contains(input.mx, input.my);
    let eq_active = state.is_on() && !state.bypass;
    if eq_hov {
        hit_any = true;
        mem.cursor_hand = true;
        if input.left_pressed {
            if !state.is_on() {
                state.set_is_on(true);
            } else {
                state.set_bypass(!state.bypass);
            }
        }
    }
    if eq_active {
        c.fill_radial_glow(
            eq_r.x + eq_r.w * 0.5,
            eq_r.y + eq_r.h * 0.5,
            eq_r.w * 0.65,
            eq_r.h * 0.8,
            pal[1].with_alpha(0.32),
            pal[1].with_alpha(0.0),
        );
        c.fill_grad_rrect(
            eq_r.x,
            eq_r.y,
            eq_r.w,
            eq_r.h,
            15.5,
            (eq_r.x, eq_r.y),
            (eq_r.right(), eq_r.bottom()),
            &[(0.0, pal[0]), (0.5, pal[1]), (1.0, pal[2])],
        );
        c.stroke_rrect(
            eq_r.x + 0.5,
            eq_r.y + 0.5,
            eq_r.w - 1.0,
            eq_r.h - 1.0,
            15.0,
            Color::rgba(255, 255, 255, 68),
            1.0,
        );
    } else {
        c.fill_rrect(
            eq_r.x,
            eq_r.y,
            eq_r.w,
            eq_r.h,
            15.5,
            if eq_hov { theme.control_hover } else { theme.control_bg },
        );
        c.stroke_rrect(eq_r.x, eq_r.y, eq_r.w, eq_r.h, 15.5, theme.border, 1.0);
    }
    c.draw_text(
        "EQ",
        eq_r.x,
        eq_r.y,
        eq_r.w,
        eq_r.h,
        FontSpec::ui(11.5, 700),
        if eq_active { Color::WHITE } else { theme.text_secondary },
        TextAlign::Center,
        VAlign::Center,
    );

    // Media transport buttons on the right
    let has_media = state.media.is_some();
    let next_r = Rect::new(w - 46.0, row_y + 4.0, 31.0, 31.0);
    let play_r = Rect::new(next_r.x - 45.0, row_y, 38.0, 38.0);
    let prev_r = Rect::new(play_r.x - 38.0, row_y + 4.0, 31.0, 31.0);

    let (prev_hov, prev_click) = draw_circle_icon_btn(
        c,
        theme,
        input,
        mem,
        prev_r,
        Glyphs::PREV,
        12.0,
        CircleStyle::Glass,
        has_media,
        pal,
    );
    if prev_hov {
        hit_any = true;
    }
    if prev_click {
        state.media_prev();
    }

    let (play_hov, play_click) = draw_circle_icon_btn(
        c,
        theme,
        input,
        mem,
        play_r,
        if is_playing { Glyphs::PAUSE } else { Glyphs::PLAY },
        14.0,
        CircleStyle::PrimaryOrb,
        has_media,
        pal,
    );
    if play_hov {
        hit_any = true;
    }
    if play_click {
        state.media_toggle_play();
    }

    let (next_hov, next_click) = draw_circle_icon_btn(
        c,
        theme,
        input,
        mem,
        next_r,
        Glyphs::NEXT,
        12.0,
        CircleStyle::Glass,
        has_media,
        pal,
    );
    if next_hov {
        hit_any = true;
    }
    if next_click {
        state.media_next();
    }

    (action, hit_any)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CircleStyle {
    Glass,
    AccentGlass,
    CloseGlass,
    PrimaryOrb,
}

#[allow(clippy::too_many_arguments)]
fn draw_circle_icon_btn(
    c: &mut D2dCanvas<'_>,
    theme: &Theme,
    input: &InputState,
    mem: &mut UiMemory,
    rect: Rect,
    glyph: &str,
    size: f32,
    style: CircleStyle,
    enabled: bool,
    pal: [Color; 3],
) -> (bool, bool) {
    let hov = mem.active_drag.is_none() && rect.contains(input.mx, input.my);
    let mut clicked = false;
    if hov && enabled {
        mem.cursor_hand = true;
        if input.left_pressed {
            clicked = true;
        }
    }

    let cx = rect.x + rect.w * 0.5;
    let cy = rect.y + rect.h * 0.5;
    let r = rect.w.min(rect.h) * 0.5;

    match style {
        CircleStyle::PrimaryOrb => {
            if enabled {
                c.fill_radial_glow(
                    cx,
                    cy + 2.0,
                    r + if hov { 10.0 } else { 7.0 },
                    r + if hov { 10.0 } else { 7.0 },
                    pal[1].with_alpha(if hov { 0.48 } else { 0.34 }),
                    pal[1].with_alpha(0.0),
                );
                c.fill_grad_rrect(
                    rect.x,
                    rect.y,
                    rect.w,
                    rect.h,
                    r,
                    (rect.x, rect.y),
                    (rect.right(), rect.bottom()),
                    &[(0.0, pal[0]), (0.5, pal[1]), (1.0, pal[2])],
                );
                c.fill_radial_glow(
                    cx - r * 0.25,
                    cy - r * 0.38,
                    r * 0.85,
                    r * 0.65,
                    Color::rgba(255, 255, 255, if hov { 95 } else { 64 }),
                    Color::rgba(255, 255, 255, 0),
                );
                c.stroke_circle(cx, cy, r - 0.5, Color::rgba(255, 255, 255, 86), 1.0);
                c.draw_glyph(glyph, rect.x, rect.y, rect.w, rect.h, size, Color::WHITE);
            } else {
                c.fill_circle(cx, cy, r, theme.control_bg);
                c.draw_glyph(glyph, rect.x, rect.y, rect.w, rect.h, size, theme.text_muted);
            }
        }
        CircleStyle::AccentGlass => {
            c.fill_grad_rrect(
                rect.x,
                rect.y,
                rect.w,
                rect.h,
                r,
                (rect.x, rect.y),
                (rect.right(), rect.bottom()),
                &[(0.0, pal[0]), (1.0, pal[2])],
            );
            c.stroke_circle(cx, cy, r - 0.5, Color::rgba(255, 255, 255, 84), 1.0);
            c.draw_glyph(glyph, rect.x, rect.y, rect.w, rect.h, size, Color::WHITE);
        }
        CircleStyle::Glass | CircleStyle::CloseGlass => {
            let is_close_hov = style == CircleStyle::CloseGlass && hov && enabled;
            let bg = if is_close_hov {
                Color::BRAND_RED.with_alpha(0.85)
            } else if hov && enabled {
                if theme.dark {
                    Color::rgba(255, 255, 255, 42)
                } else {
                    Color::rgba(15, 23, 42, 26)
                }
            } else if theme.dark {
                Color::rgba(255, 255, 255, 20)
            } else {
                Color::rgba(255, 255, 255, 175)
            };
            c.fill_circle(cx, cy, r, bg);
            c.stroke_circle(
                cx,
                cy,
                r - 0.5,
                if is_close_hov {
                    Color::rgba(255, 255, 255, 90)
                } else if theme.dark {
                    Color::rgba(255, 255, 255, 38)
                } else {
                    Color::rgba(15, 23, 42, 24)
                },
                1.0,
            );
            let fg = if is_close_hov {
                Color::WHITE
            } else if enabled {
                theme.text_primary
            } else {
                theme.text_muted
            };
            c.draw_glyph(glyph, rect.x, rect.y, rect.w, rect.h, size, fg);
        }
    }

    (hov, clicked)
}

fn draw_mini_visualizer(
    c: &mut D2dCanvas<'_>,
    state: &mut AppState,
    rect: Rect,
    pal: [Color; 3],
    is_playing: bool,
    dark: bool,
) {
    const BARS: usize = 36;
    let pad_x = 9.0;
    let pad_y = if rect.h < 28.0 { 4.0 } else { 6.0 };
    let inner_w = (rect.w - pad_x * 2.0).max(40.0);
    let inner_h = (rect.h - pad_y * 2.0).max(6.0);
    let slot_w = inner_w / BARS as f32;
    let bar_w = (slot_w * 0.60).clamp(3.0, 6.5);
    let base_y = rect.bottom() - pad_y;

    let mut levels = [0.0f32; BARS];
    let mut peaks = [0.0f32; BARS];

    if state.preview_mode {
        for i in 0..BARS {
            let t = i as f32 / (BARS - 1) as f32;
            let env = (1.0 - (t - 0.35).abs() * 1.12).clamp(0.18, 1.0);
            let wave = 0.54 + 0.28 * (i as f32 * 0.52 + 0.3).sin() + 0.18 * (i as f32 * 1.08).cos();
            levels[i] = (env * wave).clamp(0.12, 0.94);
            peaks[i] = (levels[i] + 0.09).min(0.98);
        }
    } else if state.is_processing() {
        let (bands, pks) = state.spectrum_bands();
        for i in 0..BARS {
            let b0 = i * bands.len() / BARS;
            let b1 = ((i + 1) * bands.len() / BARS).max(b0 + 1).min(bands.len());
            let mut sum = 0.0f32;
            let mut pmax = 0.0f32;
            for b in b0..b1 {
                sum += bands[b];
                pmax = pmax.max(pks[b]);
            }
            levels[i] = (sum / (b1 - b0) as f32).clamp(0.0, 1.0);
            peaks[i] = pmax.clamp(0.0, 1.0);
        }
    } else if is_playing {
        let ph = state.anim_phase;
        for i in 0..BARS {
            let t = i as f32 / (BARS - 1) as f32;
            let env = (1.0 - (t - 0.38).abs() * 1.32).clamp(0.15, 1.0);
            let w1 = (ph * 2.2 + i as f32 * 0.38).sin() * 0.5 + 0.5;
            let w2 = (ph * 3.5 - i as f32 * 0.26).cos() * 0.5 + 0.5;
            levels[i] = (env * (0.20 + 0.56 * w1 * w2)).clamp(0.08, 0.80);
            peaks[i] = (levels[i] + 0.07).min(0.88);
        }
    }

    if dark && (is_playing || state.is_processing() || state.preview_mode) {
        c.fill_radial_glow(
            rect.x + rect.w * 0.35,
            base_y - inner_h * 0.35,
            rect.w * 0.35,
            inner_h * 0.9,
            pal[0].with_alpha(0.14),
            pal[0].with_alpha(0.0),
        );
        c.fill_radial_glow(
            rect.x + rect.w * 0.70,
            base_y - inner_h * 0.35,
            rect.w * 0.32,
            inner_h * 0.9,
            pal[2].with_alpha(0.14),
            pal[2].with_alpha(0.0),
        );
    }

    for i in 0..BARS {
        let t = i as f32 / (BARS - 1) as f32;
        let col = if t < 0.5 {
            pal[0].lerp(pal[1], t * 2.0)
        } else {
            pal[1].lerp(pal[2], (t - 0.5) * 2.0)
        };
        let bx = rect.x + pad_x + i as f32 * slot_w + (slot_w - bar_w) * 0.5;
        let bh = (levels[i] * inner_h).max(2.6);
        let by = base_y - bh;

        if levels[i] > 0.06 {
            let top_col = if dark { col.lerp(Color::WHITE, 0.25) } else { col };
            let bot_col = col.with_alpha(if dark { 0.72 } else { 0.68 });
            c.fill_grad_rrect(
                bx,
                by,
                bar_w,
                bh,
                bar_w * 0.5,
                (bx, by),
                (bx, base_y),
                &[(0.0, top_col), (1.0, bot_col)],
            );
        } else {
            c.fill_rrect(
                bx,
                by,
                bar_w,
                bh,
                bar_w * 0.5,
                col.with_alpha(if dark { 0.25 } else { 0.22 }),
            );
        }

        if peaks[i] > levels[i] + 0.035 && peaks[i] > 0.14 {
            let py = (base_y - peaks[i] * inner_h).clamp(rect.y + pad_y, base_y - 2.8);
            let cap_col = if dark {
                col.lerp(Color::WHITE, 0.68)
            } else {
                col
            };
            c.fill_rrect(bx, py, bar_w, 2.0, 1.0, cap_col.with_alpha(0.92));
        }
    }
}
