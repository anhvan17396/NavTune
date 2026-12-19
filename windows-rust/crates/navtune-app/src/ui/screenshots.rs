use std::path::Path;

use navtune_core::audio::ContentKind;
use navtune_core::model::{AppLanguage, EQMode, L10n};
use windows::Win32::Foundation::HWND;

use crate::state::{AppState, WakeChannel};
use crate::ui::d2d::D2dShared;
use crate::ui::flyout::{draw_tray_flyout, flyout_height, FLYOUT_WIDTH};
use crate::ui::mini_player::{
    draw_mini_player, MINI_HEIGHT, MINI_VIDEO_HEIGHT, MINI_VIDEO_WIDTH, MINI_WIDTH,
};
use crate::ui::pages::{draw_main_window, PageId};
use crate::ui::theme::Theme;
use crate::ui::widgets::{InputState, UiMemory};

pub fn run(folder: &str, args: &[String]) -> i32 {
    let dir = Path::new(folder);
    let _ = std::fs::create_dir_all(dir);

    let is_en = args.iter().any(|a| a == "en");
    let is_light = args.iter().any(|a| a == "light");
    let is_dark = args.iter().any(|a| a == "dark") || !is_light;
    let theme = Theme::for_mode(is_dark);

    L10n::apply(if is_en {
        AppLanguage::English
    } else {
        AppLanguage::Vietnamese
    });
    let suffix = format!(
        "{}-{}",
        if is_en { "en" } else { "vi" },
        if is_dark { "dark" } else { "light" }
    );

    let mut d2d = match D2dShared::new() {
        Ok(d) => d,
        Err(e) => {
            eprintln!("D2D init failed: {e}");
            return 1;
        }
    };

    let mut state = AppState::new(WakeChannel::new(HWND::default()), true);
    state.set_language(if is_en {
        AppLanguage::English
    } else {
        AppLanguage::Vietnamese
    });

    let win_w = 980.0;
    let win_h = 680.0;
    let scale = 1.25; // crisp HiDPI screenshot

    let mut mem = UiMemory::default();
    let mut input = InputState {
        mx: -9999.0,
        my: -9999.0,
        ..Default::default()
    };

    // 0: Welcome / Onboarding
    let mut page = PageId::Equalizer;
    let _ = d2d.render_to_png(
        &dir.join(format!("0-welcome-{suffix}.png")),
        win_w,
        win_h,
        scale,
        |c| {
            let _ = draw_main_window(c, &theme, &mut state, &mut page, &mut input, &mut mem, win_w, win_h);
        },
    );

    // Complete onboarding + apply Rock preset so EQ curve looks vivid!
    state.complete_onboarding();
    state.apply_preset_by_id("rock");
    state.config.auto_preset = true;
    state.detected_content = Some(ContentKind::Rock);
    state.sound.bass = 3.0;
    state.sound.clarity = 2.0;
    state.sound.vocal = 0.40;
    state.sound.warmth = 0.35;
    state.sound.width = 1.2;
    state.sound.loudness = 0.45;
    state.sound.boost = 2.5;

    let pages = [
        ("1-equalizer", PageId::Equalizer),
        ("2-effects", PageId::Effects),
        ("3-apps", PageId::Apps),
        ("4-presets", PageId::Presets),
        ("5-devices", PageId::Devices),
        ("6-settings", PageId::Settings),
    ];
    for (name, p) in pages {
        let mut pg = p;
        let _ = d2d.render_to_png(
            &dir.join(format!("{name}-{suffix}.png")),
            win_w,
            win_h,
            scale,
            |c| {
                let _ = draw_main_window(c, &theme, &mut state, &mut pg, &mut input, &mut mem, win_w, win_h);
            },
        );
    }

    // 7: Parametric mode with nice curve
    state.set_eq_mode(EQMode::Parametric);
    if let Some(b0) = state.sound.bands.get_mut(0) {
        b0.gain = 3.5;
    }
    if let Some(b2) = state.sound.bands.get_mut(2) {
        b2.gain = -2.0;
    }
    if let Some(b4) = state.sound.bands.get_mut(4) {
        b4.gain = 4.0;
    }
    let mut pg_eq = PageId::Equalizer;
    let _ = d2d.render_to_png(
        &dir.join(format!("7-parametric-{suffix}.png")),
        win_w,
        win_h,
        scale,
        |c| {
            let _ = draw_main_window(c, &theme, &mut state, &mut pg_eq, &mut input, &mut mem, win_w, win_h);
        },
    );

    // 8: Tray flyout
    state.apply_preset_by_id("vpop");
    let fh = flyout_height(&state);
    let mut fmem = UiMemory::default();
    let _ = d2d.render_to_png(
        &dir.join(format!("8-tray-{suffix}.png")),
        FLYOUT_WIDTH,
        fh,
        scale,
        |c| {
            let _ = draw_tray_flyout(c, &theme, &mut state, &mut input, &mut fmem, FLYOUT_WIDTH, fh);
        },
    );

    // 9: Floating Corner Mini-Player (Spinning Vinyl Disc Mode)
    state.mini_video_mode = false;
    let mut mmem = UiMemory::default();
    let _ = d2d.render_to_png(
        &dir.join(format!("9-miniplayer-{suffix}.png")),
        MINI_WIDTH,
        MINI_HEIGHT,
        1.5,
        |c| {
            let _ = draw_mini_player(c, &theme, &mut state, &mut input, &mut mmem, MINI_WIDTH, MINI_HEIGHT);
        },
    );

    // 10: Floating Corner Mini-Player (Live 60 FPS Video Mirror Mode)
    state.mini_video_mode = true;
    let mut vmem = UiMemory::default();
    let _ = d2d.render_to_png(
        &dir.join(format!("10-miniplayer-video-{suffix}.png")),
        MINI_VIDEO_WIDTH,
        MINI_VIDEO_HEIGHT,
        1.5,
        |c| {
            let _ = draw_mini_player(c, &theme, &mut state, &mut input, &mut vmem, MINI_VIDEO_WIDTH, MINI_VIDEO_HEIGHT);
        },
    );

    // 11: Cyber Neon style preview of Mini-Player (Spinning Vinyl)
    if is_dark {
        state.mini_video_mode = false;
        state.config.theme_style = "neon".to_string();
        let neon_theme = Theme::neon();
        let mut nmem = UiMemory::default();
        let _ = d2d.render_to_png(
            &dir.join("11-miniplayer-neon.png"),
            MINI_WIDTH,
            MINI_HEIGHT,
            1.5,
            |c| {
                let _ = draw_mini_player(c, &neon_theme, &mut state, &mut input, &mut nmem, MINI_WIDTH, MINI_HEIGHT);
            },
        );
    }
    state.mini_video_mode = false;

    0
}
