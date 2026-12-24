//! Motion that follows the music: colors drifting towards the cover's, the turning record, the meter needles.

use std::f32::consts::TAU;
use std::time::Instant;

use super::AppState;
use crate::ui::theme::Color;

/// Radians per second of the record while it plays.
const RECORD_SPEED: f32 = 0.62;

#[derive(Debug, Clone, Copy, Default)]
pub struct Needle {
    pub level: f32,
    pub peak: f32,
}

pub struct Visuals {
    /// Colors of the glow, on their way to those of the current cover or preset.
    pub palette: [Color; 3],
    target: [Color; 3],
    /// How strong the bass is, from 0 to 1.
    pub bass: f32,
    /// Runs in circles from 0 to 2π, for decoration.
    pub phase: f32,
    pub record_angle: f32,
    record_speed: f32,
    /// 0 = beside the record, 1 = on it.
    pub tonearm: f32,
    /// Left and right.
    pub needles: [Needle; 2],
    last_step: Option<Instant>,
}

impl Default for Visuals {
    fn default() -> Self {
        let palette = [Color::BRAND_CYAN, Color::BRAND_INDIGO, Color::BRAND_PURPLE];
        Self {
            palette,
            target: palette,
            bass: 0.0,
            phase: 0.0,
            record_angle: 0.0,
            record_speed: 0.0,
            tonearm: 0.0,
            needles: [Needle::default(); 2],
            last_step: None,
        }
    }
}

/// How far to move towards a goal in `dt` seconds, whatever the frame rate.
fn ease(dt: f32, rate: f32) -> f32 {
    1.0 - (-rate * dt).exp()
}

impl Visuals {
    /// What a screenshot shows.
    fn still(palette: [Color; 3]) -> Self {
        Self {
            palette,
            target: palette,
            bass: 0.54,
            record_angle: 0.42,
            tonearm: 1.0,
            needles: [Needle { level: 0.68, peak: 0.72 }, Needle { level: 0.63, peak: 0.66 }],
            ..Self::default()
        }
    }

    fn step(&mut self, dt: f32, is_playing: bool, bass: f32, levels: [f32; 2]) {
        for (color, target) in self.palette.iter_mut().zip(self.target) {
            *color = color.lerp(target, ease(dt, 4.5));
        }
        self.phase = (self.phase + dt * 2.2) % TAU;

        let speed = if is_playing { RECORD_SPEED } else { 0.0 };
        self.record_speed += (speed - self.record_speed) * ease(dt, 3.8);
        self.record_angle = (self.record_angle + self.record_speed * dt) % TAU;
        self.tonearm += (if is_playing { 1.0 } else { 0.0 } - self.tonearm) * ease(dt, 6.5);
        self.bass += (bass - self.bass) * ease(dt, if bass > self.bass { 12.0 } else { 5.0 });

        for (needle, level) in self.needles.iter_mut().zip(levels) {
            needle.level += (level - needle.level) * ease(dt, if level > needle.level { 15.0 } else { 5.2 });
            needle.peak = level.max(needle.peak - dt * 0.45).max(needle.level);
        }
        if !is_playing && bass == 0.0 && !self.is_moving() {
            // Come to a real standstill, so that drawing can stop.
            (self.record_speed, self.tonearm, self.bass) = (0.0, 0.0, 0.0);
            (self.palette, self.needles) = (self.target, Default::default());
        }
    }

    /// Something is still visibly on its way.
    fn is_moving(&self) -> bool {
        let differs = |a: Color, b: Color| {
            [a.r - b.r, a.g - b.g, a.b - b.b].iter().any(|difference| difference.abs() > 0.008)
        };
        self.record_speed > 0.015
            || (0.015..0.985).contains(&self.tonearm)
            || self.bass > 0.015
            || self.needles.iter().any(|n| n.peak > 0.01)
            || self.palette.iter().zip(self.target).any(|(a, b)| differs(*a, b))
    }
}

impl AppState {
    /// Moves everything to where it is now. Call before drawing a frame, with the colors of the current cover.
    pub fn step_visuals(&mut self, cover: Option<[Color; 3]>) {
        let target = cover.unwrap_or_else(|| preset_palette(&self.sound.preset_id));
        if self.preview {
            self.visuals = Visuals::still(target);
            return;
        }
        let now = Instant::now();
        let since = self.visuals.last_step.replace(now);
        let dt = since.map_or(0.0, |t| now.duration_since(t).as_secs_f32()).min(0.1);
        let is_playing = self.has_playing_media();
        let (bass, levels) = if self.is_processing() {
            self.spectrum_bands();
            let (left, right) = self.engine.processor().current_output_levels_lr();
            (self.spectrum.bass_energy(), [left, right].map(needle_position))
        } else if is_playing {
            // NavTune hears nothing while it is off, so this is only decoration.
            let t = self.visuals.phase;
            let left = 0.42 + 0.24 * (t * 1.45).sin().abs() + 0.08 * (t * 3.1).cos();
            let right = 0.40 + 0.24 * (t * 1.45 + 0.55).sin().abs() + 0.08 * (t * 2.7).sin();
            (0.22 + 0.14 * (t * 1.35).sin().abs(), [left, right])
        } else {
            (0.0, [0.0; 2])
        };
        self.visuals.target = target;
        self.visuals.step(dt, is_playing, bass, levels);
    }

    /// False when nothing on screen moves by itself, so nothing needs to be drawn again.
    pub fn needs_animation(&self) -> bool {
        !self.preview
            && (self.is_processing()
                || self.has_transition()
                || self.has_playing_media()
                || self.visuals.is_moving())
    }
}

/// Meters show the range from -36 dB to 0 dB.
fn needle_position(level: f32) -> f32 {
    ((20.0 * level.max(1e-6).log10() + 36.0) / 36.0).clamp(0.0, 1.0)
}

/// Glow colors that suit a preset, used while there is no cover.
fn preset_palette(preset_id: &str) -> [Color; 3] {
    let colors = match preset_id {
        "rock" | "metal" => [(249, 115, 22), (225, 29, 72), (147, 51, 234)],
        "edm" | "dance" | "bass" | "rap" => [(6, 182, 212), (99, 102, 241), (236, 72, 153)],
        "vpop" | "pop" | "kpop" => [(56, 189, 248), (129, 140, 248), (244, 114, 182)],
        "bolero" | "acoustic" | "jazz" | "rnb" | "vocal" => [(245, 158, 11), (217, 119, 6), (190, 24, 93)],
        "lofi" | "night" | "classical" => [(20, 184, 166), (99, 102, 241), (139, 92, 246)],
        "game" | "movie" => [(14, 165, 233), (79, 70, 229), (168, 85, 247)],
        _ => return Visuals::default().palette,
    };
    colors.map(|(r, g, b)| Color::rgb(r, g, b))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everything_comes_to_rest_after_the_music() {
        let mut visuals = Visuals { target: [Color::BRAND_RED; 3], ..Default::default() };
        for _ in 0..60 {
            visuals.step(1.0 / 30.0, true, 0.8, [0.7, 0.6]);
        }
        assert!(visuals.is_moving());
        assert!(visuals.tonearm > 0.98 && visuals.bass > 0.75);
        for _ in 0..240 {
            visuals.step(1.0 / 30.0, false, 0.0, [0.0; 2]);
        }
        assert!(!visuals.is_moving());
        assert_eq!((visuals.bass, visuals.tonearm, visuals.needles[0].peak), (0.0, 0.0, 0.0));
        assert_eq!(visuals.palette, [Color::BRAND_RED; 3]);
    }

    #[test]
    fn colors_belong_to_presets_that_exist() {
        use navtune_core::model::Preset;
        let colored = Preset::built_ins().iter().filter(|p| preset_palette(&p.id) != Visuals::default().palette);
        assert_eq!(colored.count(), 19);
    }
}
