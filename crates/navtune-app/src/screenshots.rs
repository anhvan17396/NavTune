//! Pictures of every screen with made-up data: `NavTune --screenshots <folder> [vi|en] [dark|light|neon|minimal]`.

use std::path::Path;

use navtune_core::audio::ContentKind;
use navtune_core::model::{AppLanguage, EQMode, tr};

use crate::gfx::Gpu;
use crate::state::{AppState, Effect, WakeChannel};
use crate::ui::flyout::{FLYOUT_WIDTH, draw_flyout, flyout_height};
use crate::ui::mini_player::{VISUALIZERS, draw_mini_player, mini_size};
use crate::ui::pages::{PageId, WINDOW_SIZE, draw_main_window};
use crate::ui::theme::{Theme, ThemeStyle};
use crate::ui::widgets::{Input, Ui, UiMemory};

struct Camera<'a> {
    gpu: Gpu,
    theme: Theme,
    folder: &'a Path,
    suffix: String,
    failures: usize,
}

impl Camera<'_> {
    fn shoot(&mut self, name: &str, size: (f32, f32), draw: impl FnOnce(&mut Ui)) {
        let mut mem = UiMemory::default();
        let theme = self.theme;
        let picture = self
            .gpu
            .render_offscreen(size, 2.0, |canvas| draw(&mut Ui::new(canvas, theme, Input::AWAY, &mut mem, size)));
        let file = self.folder.join(format!("{name}-{}.png", self.suffix));
        if !picture.is_some_and(|picture| picture.write_png(&file)) {
            eprintln!("Can't write {}", file.display());
            self.failures += 1;
        }
    }

    fn shoot_page(&mut self, name: &str, state: &mut AppState, mut page: PageId, size: (f32, f32)) {
        self.shoot(name, size, |ui| {
            draw_main_window(ui, state, &mut page);
        });
    }

    fn shoot_mini(&mut self, name: &str, state: &mut AppState) {
        let size = mini_size(state);
        self.shoot(name, size, |ui| {
            draw_mini_player(ui, state);
        });
    }
}

/// Returns the exit code.
pub fn run(folder: &Path, options: &[String]) -> i32 {
    let has = |option: &str| options.iter().any(|o| o == option);
    let style = ThemeStyle::ALL.into_iter().find(|s| has(s.code())).unwrap_or(ThemeStyle::Dark);
    let language = if has("en") { AppLanguage::English } else { AppLanguage::Vietnamese };
    let gpu = match Gpu::new() {
        Ok(gpu) => gpu,
        Err(error) => {
            eprintln!("{error}");
            return 1;
        }
    };
    if let Err(error) = std::fs::create_dir_all(folder) {
        eprintln!("Can't create {}: {error}", folder.display());
        return 1;
    }
    let suffix = format!("{}-{}", language.code(), style.code());
    let mut camera = Camera { gpu, theme: Theme::for_style(style, true), folder, suffix, failures: 0 };

    // The sample data has translated names, so the language comes first.
    navtune_core::model::L10n::apply(language);
    let mut state = AppState::new(WakeChannel::new(|| {}), true);
    state.set_language(language);
    state.set_theme_style(style);
    camera.shoot_page("0-welcome", &mut state, PageId::Equalizer, WINDOW_SIZE);

    state.complete_onboarding();
    state.apply_preset_by_id("rock");
    state.set_auto_preset(true);
    state.detected_content = Some(ContentKind::Rock);
    for (effect, value) in [
        (Effect::Bass, 3.0),
        (Effect::Clarity, 2.0),
        (Effect::Vocal, 0.40),
        (Effect::Warmth, 0.35),
        (Effect::Width, 1.2),
        (Effect::Loudness, 0.45),
        (Effect::Boost, 2.5),
    ] {
        state.set_effect(effect, value);
    }
    for (name, page, height) in [
        ("1-equalizer", PageId::Equalizer, WINDOW_SIZE.1),
        ("2-effects", PageId::Effects, WINDOW_SIZE.1),
        ("3-apps", PageId::Apps, WINDOW_SIZE.1),
        ("4-presets", PageId::Presets, WINDOW_SIZE.1),
        ("5-devices", PageId::Devices, WINDOW_SIZE.1),
        ("6-settings", PageId::Settings, 900.0), // tall enough for the whole page
    ] {
        camera.shoot_page(name, &mut state, page, (WINDOW_SIZE.0, height));
    }
    camera.shoot("8-menu-bar", (FLYOUT_WIDTH, flyout_height(&state)), |ui| {
        draw_flyout(ui, &mut state);
    });

    state.set_eq_mode(EQMode::Parametric);
    let bands: Vec<_> = state.sound.bands.iter().map(|b| b.id).collect();
    for (i, gain) in [(0, 3.5), (2, -2.0), (4, 4.0)] {
        state.update_band(bands[i], |band| band.gain = gain);
    }
    state.save_as_preset(tr("Tai nghe đi làm", "Commute headphones"));
    camera.shoot_page("7-parametric", &mut state, PageId::Equalizer, WINDOW_SIZE);
    camera.shoot_page("4-presets-own", &mut state, PageId::Presets, WINDOW_SIZE);

    state.apply_preset_by_id("vpop");
    for (id, ..) in VISUALIZERS {
        state.set_mini_visualizer(id);
        camera.shoot_mini(&format!("9-mini-{id}"), &mut state);
        state.set_mini_portrait(true);
        camera.shoot_mini(&format!("9-mini-portrait-{id}"), &mut state);
        state.set_mini_portrait(false);
    }
    state.set_mini_visualizer(VISUALIZERS[0].0);
    state.set_mini_art_style("card");
    camera.shoot_mini("9-mini-card", &mut state);
    state.set_mini_art_style("video");
    camera.shoot_mini("9-mini-video", &mut state);
    (camera.failures > 0) as i32
}
