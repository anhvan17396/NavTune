//! Changing the sound: effects, equalizer and presets.

use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

use navtune_core::model::preset::CUSTOM_ID;
use navtune_core::model::sound::{BAND_COUNT, MAX_PARAMETRIC_BANDS};
use navtune_core::model::{EQBand, EQMode, FilterKind, L10n, Preset, SoundSettings, tr};
use uuid::Uuid;

use super::AppState;
use crate::format::snap;

const TRANSITION: Duration = Duration::from_millis(1150);
const TRANSITION_STEP: Duration = Duration::from_millis(32);

/// The sliders on the Effects page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Effect {
    Bass,
    Clarity,
    Vocal,
    Warmth,
    Width,
    Loudness,
    Boost,
}

/// What a slider can be set to.
#[derive(Debug, Clone, Copy)]
pub struct Range {
    pub min: f32,
    pub max: f32,
    pub step: f32,
    pub default: f32,
}

impl Range {
    pub const fn new(min: f32, max: f32, step: f32, default: f32) -> Self {
        Self { min, max, step, default }
    }

    pub const GAIN: Self = Self::new(-12.0, 12.0, 0.5, 0.0);
    pub const PREAMP: Self = Self::new(-12.0, 6.0, 0.5, 0.0);

    fn snap(self, value: f32) -> f32 {
        snap(value, self.step, self.min, self.max)
    }
}

impl Effect {
    pub fn range(self) -> Range {
        match self {
            Self::Bass | Self::Clarity => Range::GAIN,
            Self::Vocal | Self::Warmth | Self::Loudness => Range::new(0.0, 1.0, 0.05, 0.0),
            Self::Width => Range::new(0.0, 2.0, 0.05, 1.0),
            Self::Boost => Range::new(0.0, 12.0, 0.5, 0.0),
        }
    }

    pub fn is_in_decibels(self) -> bool {
        matches!(self, Self::Bass | Self::Clarity | Self::Boost)
    }

    fn slot(self, sound: &mut SoundSettings) -> &mut f32 {
        match self {
            Self::Bass => &mut sound.bass,
            Self::Clarity => &mut sound.clarity,
            Self::Vocal => &mut sound.vocal,
            Self::Warmth => &mut sound.warmth,
            Self::Width => &mut sound.width,
            Self::Loudness => &mut sound.loudness,
            Self::Boost => &mut sound.boost,
        }
    }
}

/// The curve of an automatically chosen preset fades in instead of jumping.
pub(super) struct PresetTransition {
    from: ([f32; BAND_COUNT], f32),
    to: ([f32; BAND_COUNT], f32),
    started: Instant,
    last_step: Instant,
}

impl PresetTransition {
    pub(super) fn next_step(&self) -> Instant {
        self.last_step + TRANSITION_STEP
    }
}

impl AppState {
    // MARK: - Applying and remembering

    pub(super) fn push_sound(&self) {
        self.engine.processor().update(&self.sound, self.bypass);
        self.push_app_sounds();
    }

    /// The sound to remember: during a transition, the one it leads to.
    fn target_sound(&self) -> SoundSettings {
        let mut sound = self.sound.clone();
        if let Some(transition) = &self.transition {
            (sound.gains, sound.preamp) = transition.to;
        }
        sound
    }

    fn sound_changed(&mut self) {
        self.push_sound();
        let (key, sound) = (self.sound_key(), self.target_sound());
        self.config.sound.insert(key, sound);
        self.settings_changed();
    }

    /// Switches to the sound remembered for the active device.
    pub(super) fn load_sound(&mut self) {
        self.transition = None;
        self.sound = self.config.sound.get(&self.sound_key()).cloned().unwrap_or_default();
        self.select_first_band();
        self.push_sound();
        self.mark_changed();
    }

    fn select_first_band(&mut self) {
        self.selected_band_id = self.sound.bands.first().map(|b| b.id);
    }

    fn change_sound(&mut self, change: impl FnOnce(&mut SoundSettings)) {
        let before = self.sound.clone();
        change(&mut self.sound);
        if self.sound != before {
            self.sound_changed();
        }
    }

    /// A change by hand: the curve no longer belongs to a preset, and automatic presets turn off.
    fn edit_eq(&mut self, change: impl FnOnce(&mut SoundSettings)) {
        self.finish_transition();
        let before = self.sound.clone();
        change(&mut self.sound);
        if self.sound != before {
            self.set_auto_preset(false);
            self.sound.preset_id = CUSTOM_ID.to_string();
            self.sound_changed();
        }
    }

    // MARK: - Effects

    pub fn effect(&self, effect: Effect) -> f32 {
        *effect.slot(&mut self.sound.clone())
    }

    pub fn set_effect(&mut self, effect: Effect, value: f32) {
        self.change_sound(|sound| *effect.slot(sound) = effect.range().snap(value));
    }

    pub fn apply_studio_enhance(&mut self) {
        self.change_sound(SoundSettings::apply_studio_enhance);
    }

    pub fn reset_effects(&mut self) {
        self.change_sound(SoundSettings::reset_effects);
    }

    // MARK: - Equalizer

    pub fn set_preamp(&mut self, value: f32) {
        self.finish_transition();
        self.change_sound(|sound| sound.preamp = Range::PREAMP.snap(value));
    }

    pub fn set_gain(&mut self, band: usize, value: f32) {
        self.edit_eq(|sound| sound.gains[band] = Range::GAIN.snap(value));
    }

    pub fn set_eq_mode(&mut self, mode: EQMode) {
        self.edit_eq(|sound| sound.mode = mode);
        if self.selected_band().is_none() {
            self.select_first_band();
        }
    }

    pub fn selected_band(&self) -> Option<&EQBand> {
        let selected = self.sound.bands.iter().find(|b| Some(b.id) == self.selected_band_id);
        selected.or(self.sound.bands.first())
    }

    pub fn update_band(&mut self, id: Uuid, change: impl FnOnce(&mut EQBand)) {
        self.edit_eq(|sound| {
            if let Some(band) = sound.bands.iter_mut().find(|b| b.id == id) {
                change(band);
            }
        });
    }

    /// Adds a bell filter in the widest gap of the spectrum.
    pub fn add_band(&mut self) {
        if self.sound.bands.len() >= MAX_PARAMETRIC_BANDS {
            return;
        }
        let mut used: Vec<f64> = self.sound.bands.iter().map(|b| b.frequency.max(20.0).log10()).collect();
        used.extend([20.0_f64.log10(), 20000.0_f64.log10()]);
        used.sort_by(f64::total_cmp);
        let center = used
            .windows(2)
            .max_by(|a, b| (a[1] - a[0]).total_cmp(&(b[1] - b[0])))
            .map_or(3.0, |gap| (gap[0] + gap[1]) * 0.5);
        let band = EQBand {
            id: Uuid::new_v4(),
            kind: FilterKind::Peak,
            frequency: 10.0_f64.powf(center).round(),
            gain: 0.0,
            q: 1.0,
            enabled: true,
        };
        self.selected_band_id = Some(band.id);
        self.edit_eq(|sound| sound.bands.push(band));
    }

    pub fn remove_band(&mut self, id: Uuid) {
        if self.sound.bands.len() > 1 {
            self.edit_eq(|sound| sound.bands.retain(|b| b.id != id));
            self.select_first_band();
        }
    }

    pub fn reset_eq(&mut self) {
        if self.sound.mode == EQMode::Parametric {
            self.edit_eq(|sound| sound.bands = SoundSettings::default_bands());
            self.select_first_band();
        } else {
            self.apply_preset(&Preset::built_ins()[0]);
        }
    }

    /// Forgets the sound of every device.
    pub fn reset_all_sound(&mut self) {
        self.transition = None;
        self.config.sound.clear();
        self.sound = SoundSettings::default();
        self.select_first_band();
        self.sound_changed();
    }

    // MARK: - Presets

    pub fn all_presets(&self) -> impl Iterator<Item = &Preset> {
        Preset::built_ins().iter().chain(&self.config.user_presets)
    }

    pub fn find_preset(&self, id: &str) -> Option<&Preset> {
        self.all_presets().find(|p| p.id == id)
    }

    pub fn current_preset_name(&self) -> String {
        self.find_preset(&self.sound.preset_id)
            .map_or_else(|| tr("Tuỳ chỉnh", "Custom"), Preset::display_name)
            .to_string()
    }

    /// The user picked a preset, which turns automatic presets off.
    pub fn apply_preset(&mut self, preset: &Preset) {
        self.set_auto_preset(false);
        self.transition = None;
        self.sound.apply_preset(preset);
        if preset.bands.is_some() {
            self.select_first_band();
        }
        self.sound_changed();
    }

    pub fn apply_preset_by_id(&mut self, id: &str) {
        if let Some(preset) = self.find_preset(id).cloned() {
            self.apply_preset(&preset);
        }
    }

    pub fn apply_next_preset(&mut self) {
        let presets: Vec<&Preset> = self.all_presets().collect();
        let next = presets.iter().position(|p| p.id == self.sound.preset_id).map_or(0, |i| (i + 1) % presets.len());
        let preset = presets[next].clone();
        self.apply_preset(&preset);
    }

    /// Content detection picked a preset: automatic mode stays on, and the curve moves there smoothly.
    pub(super) fn glide_to_preset(&mut self, preset: &Preset) {
        self.transition = None;
        let from = (self.sound.gains, self.sound.preamp);
        let was_graphic = self.sound.mode == EQMode::Graphic;
        self.sound.apply_preset(preset);
        if was_graphic && self.sound.mode == EQMode::Graphic {
            let now = Instant::now();
            let to = (self.sound.gains, self.sound.preamp);
            (self.sound.gains, self.sound.preamp) = from;
            self.transition = Some(PresetTransition { from, to, started: now, last_step: now });
        }
        self.sound_changed();
    }

    pub(super) fn step_transition(&mut self, now: Instant) {
        let Some(transition) = &mut self.transition else { return };
        if now < transition.next_step() {
            return;
        }
        transition.last_step = now;
        let t = (now - transition.started).as_secs_f32() / TRANSITION.as_secs_f32();
        if t >= 1.0 {
            return self.finish_transition();
        }
        let eased = t * t * (3.0 - 2.0 * t);
        let mix = |a: f32, b: f32| a + (b - a) * eased;
        let ((from, preamp_from), (to, preamp_to)) = (transition.from, transition.to);
        self.sound.gains = std::array::from_fn(|i| mix(from[i], to[i]));
        self.sound.preamp = mix(preamp_from, preamp_to);
        self.push_sound();
        self.needs_redraw = true;
    }

    fn finish_transition(&mut self) {
        if let Some(transition) = self.transition.take() {
            (self.sound.gains, self.sound.preamp) = transition.to;
            self.push_sound();
            self.needs_redraw = true;
        }
    }

    pub(super) fn has_transition(&self) -> bool {
        self.transition.is_some()
    }

    // MARK: - The user's presets

    pub fn save_as_preset(&mut self, name: &str) {
        self.finish_transition();
        let name = match name.trim() {
            "" => tr("Preset của tôi", "My preset"),
            name => name,
        };
        let bands = (self.sound.mode == EQMode::Parametric).then(|| self.sound.bands.clone());
        let preset = Preset::user(name.to_string(), &self.sound.gains, self.sound.preamp, bands);
        self.sound.preset_id = preset.id.clone();
        self.config.user_presets.push(preset);
        self.sound_changed();
    }

    pub fn rename_preset(&mut self, id: &str, name: &str) {
        let name = name.trim();
        if let Some(preset) = self.config.user_presets.iter_mut().find(|p| p.id == id && !name.is_empty()) {
            preset.name = name.to_string();
            self.settings_changed();
        }
    }

    pub fn delete_preset(&mut self, id: &str) {
        self.config.user_presets.retain(|p| p.id != id);
        if self.sound.preset_id == id {
            self.sound.preset_id = CUSTOM_ID.to_string();
        }
        self.sound_changed();
        // Apps that used it are back to a flat sound of their own; send them through the main one instead.
        let mut rules_changed = false;
        for rule in self.config.app_rules.iter_mut().filter(|r| r.preset_id == id) {
            rule.preset_id = Preset::built_ins()[0].id.clone();
            rule.mode = Default::default();
            rules_changed = true;
        }
        if rules_changed {
            self.config.app_rules.retain(|r| !r.is_neutral());
            self.route_apps();
            self.refresh_apps();
        }
    }

    pub fn import_presets(&mut self, path: &Path) {
        let presets = fs::read_to_string(path).ok().and_then(|text| serde_json::from_str::<Vec<Preset>>(&text).ok());
        self.preset_message = Some(match presets {
            None => tr("File không hợp lệ.", "Invalid file.").to_string(),
            Some(presets) => {
                let before = self.config.user_presets.len();
                for preset in presets.into_iter().filter(|p| p.gains.len() == BAND_COUNT) {
                    let gains = preset.gains_array();
                    let name = match preset.name.trim() {
                        "" => tr("Preset nhập", "Imported preset"),
                        name => name,
                    };
                    let copy = Preset::user(name.to_string(), &gains, preset.preamp, preset.bands);
                    self.config.user_presets.push(copy);
                }
                let count = self.config.user_presets.len() - before;
                if L10n::is_vietnamese() {
                    format!("Đã nhập {count} preset.")
                } else {
                    format!("Imported {count} presets.")
                }
            }
        });
        self.settings_changed();
    }

    pub fn export_presets(&mut self, path: &Path) {
        let presets = &self.config.user_presets;
        let count = presets.len();
        let written = serde_json::to_string_pretty(presets).is_ok_and(|text| fs::write(path, text).is_ok());
        self.preset_message = Some(match written {
            true if L10n::is_vietnamese() => format!("Đã xuất {count} preset."),
            true => format!("Exported {count} presets."),
            false => tr("Không xuất được file.", "Export failed.").to_string(),
        });
        self.needs_redraw = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::WakeChannel;

    fn state() -> AppState {
        let mut state = AppState::new(WakeChannel::new(|| {}), true);
        state.complete_onboarding();
        state
    }

    fn saved(state: &AppState) -> &SoundSettings {
        &state.config.sound[&state.sound_key()]
    }

    #[test]
    fn a_transition_saves_where_it_leads() {
        let mut state = state();
        state.set_auto_preset(true);
        let rock = Preset::built_ins().iter().find(|p| p.id == "rock").unwrap();
        state.glide_to_preset(rock);
        assert!(state.config.auto_preset, "automatic presets stay on");
        assert_ne!(state.sound.gains, rock.gains_array(), "the curve starts where it was");
        assert_eq!(saved(&state).gains, rock.gains_array());

        // Half-way, an effect changes: the file still gets the whole preset.
        state.step_transition(Instant::now() + TRANSITION / 2);
        state.set_effect(Effect::Bass, 3.0);
        assert_eq!(saved(&state).gains, rock.gains_array());
        assert_eq!(saved(&state).bass, 3.0);

        state.step_transition(Instant::now() + TRANSITION * 2);
        assert_eq!(state.sound.gains, rock.gains_array());
        assert!(!state.has_transition());
    }

    #[test]
    fn editing_by_hand_makes_a_custom_curve() {
        let mut state = state();
        state.apply_preset_by_id("rock");
        state.set_auto_preset(true);
        let gains = state.sound.gains;
        state.set_gain(3, gains[3]);
        assert!(state.config.auto_preset, "setting the same value changes nothing");
        state.set_gain(3, gains[3] + 1.0);
        assert_eq!(state.sound.preset_id, CUSTOM_ID);
        assert!(!state.config.auto_preset);
    }

    #[test]
    fn a_new_band_fills_the_widest_gap() {
        let mut state = state();
        state.set_eq_mode(EQMode::Parametric);
        let count = state.sound.bands.len();
        state.add_band();
        assert_eq!(state.sound.bands.len(), count + 1);
        assert_eq!(state.selected_band().unwrap().id, state.sound.bands[count].id);
        while state.sound.bands.len() < MAX_PARAMETRIC_BANDS {
            state.add_band();
        }
        state.add_band();
        assert_eq!(state.sound.bands.len(), MAX_PARAMETRIC_BANDS);
    }

    #[test]
    fn presets_survive_export_and_import() {
        let mut state = state();
        state.set_gain(0, 5.0);
        state.save_as_preset("  Của tôi ");
        assert_eq!(state.current_preset_name(), "Của tôi");
        let file = std::env::temp_dir().join(format!("navtune-presets-{}.json", Uuid::new_v4()));
        state.export_presets(&file);
        state.import_presets(&file);
        fs::remove_file(&file).unwrap();
        let [a, b] = &state.config.user_presets[..] else { panic!("one preset, one copy") };
        assert_ne!(a.id, b.id);
        assert_eq!((&a.name, &a.gains), (&b.name, &b.gains));

        let id = a.id.clone();
        state.delete_preset(&id);
        assert_eq!(state.sound.preset_id, CUSTOM_ID);
        assert_eq!(state.sound.gains[0], 5.0, "deleting a preset keeps the sound");
    }
}
