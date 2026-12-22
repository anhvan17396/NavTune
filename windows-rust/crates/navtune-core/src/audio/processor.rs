use std::f64::consts::PI;
use std::sync::atomic::{AtomicI64, AtomicU32, AtomicU64, Ordering};
use std::sync::Mutex;

use crate::audio::biquad::Biquad;
use crate::model::sound::{EQMode, SoundSettings, MAX_PARAMETRIC_BANDS};

pub const FREQUENCIES: [f64; 10] = [
    32.0, 64.0, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0, 16000.0,
];
pub const BAND_Q: f64 = 1.4;
pub const BASS_FREQUENCY: f64 = 90.0;
pub const CLARITY_FREQUENCY: f64 = 9000.0;
pub const VOCAL_PRESENCE_FREQ: f64 = 2850.0;
pub const VOCAL_MUD_FREQ: f64 = 260.0;
pub const EQ_SLOTS: usize = MAX_PARAMETRIC_BANDS; // 10
pub const FILTER_COUNT: usize = EQ_SLOTS + 4; // 14: 10 EQ + Bass + Clarity + Vocal Presence + Vocal Mud Cut
pub const SPECTRUM_CAPACITY: usize = 65536;
pub const MAX_CHANNELS: usize = 8;
const MAX_FRAMES: usize = 16384;
const CONTROL_INTERVAL: usize = 16;
const SOFT_KNEE: f32 = 0.84;
const CEILING: f32 = 0.95;

#[derive(Clone, Copy)]
struct ProcessorParams {
    filters: [Biquad; FILTER_COUNT],
    input_gain: f32,
    output_gain: f32,
    width: f32,
    loudness: f32,
    warmth: f32,
    bypass: bool,
}

impl Default for ProcessorParams {
    fn default() -> Self {
        Self {
            filters: [Biquad::IDENTITY; FILTER_COUNT],
            input_gain: 1.0,
            output_gain: 1.0,
            width: 1.0,
            loudness: 0.0,
            warmth: 0.0,
            bypass: false,
        }
    }
}

struct ParamsSlot {
    pending: ProcessorParams,
    last_settings: Option<SoundSettings>,
    last_bypass: bool,
    sample_rate: f64,
}

struct AudioState {
    applied_version: u64,
    coeffs: [Biquad; FILTER_COUNT],
    active_filters: [usize; FILTER_COUNT],
    active_count: usize,
    /// [channel][filter][z1, z2]
    filter_state: Box<[f64]>,
    /// Planar scratch: channel c starts at c * MAX_FRAMES
    scratch: Box<[f32]>,
    /// Dry buffer used only during click-free bypass crossfades
    dry_scratch: Box<[f32]>,
    target: ProcessorParams,
    /// 1.0 = wet (processed), 0.0 = dry (bypassed), smoothly crossfaded over ~12ms
    wet_mix: f32,
    was_fully_bypassed: bool,
    input_gain: f32,
    output_gain: f32,
    width: f32,
    warmth: f32,
    /// 120 Hz bass-mono crossover state on stereo Side signal
    side_lp: f32,
    side_lp_coef: f32,
    /// 320 Hz per-channel low-mid harmonic warmth state
    warmth_lp: [f32; MAX_CHANNELS],
    warmth_lp_coef: f32,
    envelope: f32,
    leveler_gain: f32,
    leveler_step: f32,
    limiter_gain: f32,
    limiter_slow_gain: f32,
    gain_reduction_db: f32,
    input_level: f32,
    output_level: f32,
    output_level_l: f32,
    output_level_r: f32,
    attack: f32,
    release: f32,
    limiter_fast_release: f32,
    limiter_slow_release: f32,
    bypass_step: f32,
    smoothing_frames: f32,
    level_frames: f32,
    block_frames: usize,
    block_smoothing: f32,
    block_level_decay: f32,
}

impl AudioState {
    fn new() -> Self {
        Self {
            applied_version: 0,
            coeffs: [Biquad::IDENTITY; FILTER_COUNT],
            active_filters: [0; FILTER_COUNT],
            active_count: 0,
            filter_state: vec![0.0; MAX_CHANNELS * FILTER_COUNT * 2].into_boxed_slice(),
            scratch: vec![0.0; MAX_CHANNELS * MAX_FRAMES].into_boxed_slice(),
            dry_scratch: vec![0.0; MAX_CHANNELS * MAX_FRAMES].into_boxed_slice(),
            target: ProcessorParams::default(),
            wet_mix: 1.0,
            was_fully_bypassed: true,
            input_gain: 1.0,
            output_gain: 1.0,
            width: 1.0,
            warmth: 0.0,
            side_lp: 0.0,
            side_lp_coef: 0.015,
            warmth_lp: [0.0; MAX_CHANNELS],
            warmth_lp_coef: 0.04,
            envelope: 0.0,
            leveler_gain: 1.0,
            leveler_step: 0.0,
            limiter_gain: 1.0,
            limiter_slow_gain: 1.0,
            gain_reduction_db: 0.0,
            input_level: 0.0,
            output_level: 0.0,
            output_level_l: 0.0,
            output_level_r: 0.0,
            attack: 0.0,
            release: 0.0,
            limiter_fast_release: 0.0,
            limiter_slow_release: 0.0,
            bypass_step: 1.0 / 576.0,
            smoothing_frames: 960.0,
            level_frames: 14400.0,
            block_frames: 0,
            block_smoothing: 0.0,
            block_level_decay: 0.0,
        }
    }

    fn clear_filter_state(&mut self, filter: usize) {
        for c in 0..MAX_CHANNELS {
            let z = (c * FILTER_COUNT + filter) * 2;
            self.filter_state[z] = 0.0;
            self.filter_state[z + 1] = 0.0;
        }
    }

    fn update_block_constants(&mut self, frames: usize) {
        self.block_frames = frames;
        self.block_smoothing = 1.0 - (-(frames as f32) / self.smoothing_frames).exp();
        self.block_level_decay = (-(frames as f32) / self.level_frames).exp();
    }

    #[inline]
    fn ramp(value: &mut f32, goal: f32, block_smoothing: f32, frames: usize) -> (f32, f32) {
        let start = *value;
        *value = if (goal - start).abs() < 1e-6 {
            goal
        } else {
            start + (goal - start) * block_smoothing
        };
        (start, (*value - start) / frames as f32)
    }

    fn apply_input_gain(&mut self, frames: usize, channels: usize) {
        let (start, step) = Self::ramp(
            &mut self.input_gain,
            self.target.input_gain,
            self.block_smoothing,
            frames,
        );
        if start == 1.0 && step == 0.0 {
            return;
        }
        for c in 0..channels {
            let slice = &mut self.scratch[c * MAX_FRAMES..c * MAX_FRAMES + frames];
            let mut g = start;
            for x in slice.iter_mut() {
                *x *= g;
                g += step;
            }
        }
    }

    fn run_filter(&mut self, index: usize, frames: usize, channels: usize) {
        let k = self.coeffs[index];
        let (b0, b1, b2, a1, a2) = (k.b0, k.b1, k.b2, k.a1, k.a2);
        for c in 0..channels {
            let slice = &mut self.scratch[c * MAX_FRAMES..c * MAX_FRAMES + frames];
            let z_idx = (c * FILTER_COUNT + index) * 2;
            let mut z1 = self.filter_state[z_idx];
            let mut z2 = self.filter_state[z_idx + 1];
            for sample in slice.iter_mut() {
                let input = *sample as f64;
                let y = b0 * input + z1;
                z1 = b1 * input - a1 * y + z2;
                z2 = b2 * input - a2 * y;
                *sample = y as f32;
            }
            self.filter_state[z_idx] = if z1.abs() < 1e-25 { 0.0 } else { z1 };
            self.filter_state[z_idx + 1] = if z2.abs() < 1e-25 { 0.0 } else { z2 };
        }
    }

    /// Subtle analog tube warmth & psychoacoustic low-mid harmonic exciter.
    /// Zero-cost bypass when warmth == 0.0; exact 0.0 on silence.
    fn apply_warmth(&mut self, frames: usize, channels: usize) {
        let (start, step) = Self::ramp(
            &mut self.warmth,
            self.target.warmth,
            self.block_smoothing,
            frames,
        );
        if start <= 1e-5 && step <= 0.0 {
            self.warmth = 0.0;
            return;
        }
        let lp_coef = self.warmth_lp_coef;
        for c in 0..channels {
            let slice = &mut self.scratch[c * MAX_FRAMES..c * MAX_FRAMES + frames];
            let mut lp = self.warmth_lp[c];
            let mut w = start;
            for sample in slice.iter_mut() {
                let x = *sample;
                lp += (x - lp) * lp_coef;
                if w > 1e-4 {
                    // 1. Psychoacoustic low-mid warm harmonics (< 320 Hz) for deep, rich bass perception
                    let low_drive = 1.0 + w * 2.1;
                    let low_sat = (lp * low_drive).tanh() / low_drive;
                    let low_harm = (low_sat - lp) * (-0.65 * w);

                    // 2. Silky full-band analog tape/tube glue
                    let glue_drive = 1.0 + w * 0.85;
                    let glued = (x * glue_drive).tanh() / glue_drive;
                    let mix = 0.16 * w;
                    *sample = x * (1.0 - mix) + glued * mix + low_harm;
                }
                w += step;
            }
            self.warmth_lp[c] = if lp.abs() < 1e-25 { 0.0 } else { lp };
        }
    }

    /// Bass-mono preserving 3D stereo soundstage:
    /// When widening (> 100%), keeps sub-bass (< 120 Hz) tight & centered while expanding mids/highs.
    /// When narrowing (< 100%), cleanly scales full-band side down to pure mono at 0%.
    fn apply_width(&mut self, frames: usize) {
        let (start, step) = Self::ramp(
            &mut self.width,
            self.target.width,
            self.block_smoothing,
            frames,
        );
        if start == 1.0 && step == 0.0 {
            return;
        }
        let (left_all, rest) = self.scratch.split_at_mut(MAX_FRAMES);
        let left = &mut left_all[..frames];
        let right = &mut rest[..frames];
        let lp_coef = self.side_lp_coef;
        let mut side_lp = self.side_lp;
        let mut w = start;
        for f in 0..frames {
            let l = left[f];
            let r = right[f];
            let mid = (l + r) * 0.5;
            let side_raw = (l - r) * 0.5;
            side_lp += (side_raw - side_lp) * lp_coef;
            let side = if w > 1.0 {
                let side_high = side_raw - side_lp;
                // Keep sub-bass tight and punchy in center; widen harmonics above 120 Hz
                side_lp + side_high * w
            } else {
                side_raw * w
            };
            left[f] = mid + side;
            right[f] = mid - side;
            w += step;
        }
        self.side_lp = if side_lp.abs() < 1e-25 { 0.0 } else { side_lp };
    }

    /// RMS-blended loudness leveler + dual-stage program-dependent soft-knee mastering limiter
    /// + velvety soft-saturation ceiling (strictly < 1.0, zero harsh digital clipping).
    fn apply_dynamics(&mut self, frames: usize, channels: usize) {
        let (mut gain, step) = Self::ramp(
            &mut self.output_gain,
            self.target.output_gain,
            self.block_smoothing,
            frames,
        );
        let loudness = self.target.loudness;
        let leveling = loudness > 0.01;
        let threshold = -10.0 - 20.0 * loudness;
        let slope = 1.0 - 1.0 / (1.0 + 3.0 * loudness);
        let makeup = -threshold * slope * 0.5;
        let inv_ch = 1.0 / channels as f32;
        let mut min_lim = 1.0f32;

        for f in 0..frames {
            let mut peak = 0.0f32;
            let mut sum_sq = 0.0f32;
            for c in 0..channels {
                let s = self.scratch[c * MAX_FRAMES + f];
                let a = s.abs();
                if a > peak {
                    peak = a;
                }
                sum_sq += s * s;
            }

            if leveling {
                // Blend perceived RMS + Peak so leveling reacts naturally like human hearing
                let rms = (sum_sq * inv_ch).sqrt();
                let detector = 0.55 * rms + 0.45 * peak;
                let coef = if detector > self.envelope {
                    self.attack
                } else {
                    self.release
                };
                self.envelope += (detector - self.envelope) * coef;
                if f % CONTROL_INTERVAL == 0 {
                    let level = 20.0 * (self.envelope + 1e-9).log10();
                    let goal = 10.0_f32.powf((makeup - (level - threshold).max(0.0) * slope) / 20.0);
                    self.leveler_step = (goal - self.leveler_gain) / CONTROL_INTERVAL as f32;
                }
                self.leveler_gain += self.leveler_step;
            } else if self.leveler_gain != 1.0 {
                if (self.leveler_gain - 1.0).abs() < 1e-5 {
                    self.leveler_gain = 1.0;
                } else {
                    self.leveler_gain += (1.0 - self.leveler_gain) * self.limiter_slow_release;
                }
            }

            let total = gain * self.leveler_gain;
            let output = peak * total;

            // Smooth soft-knee mastering limiter onset (0.84 -> 0.95)
            let limit = if output <= SOFT_KNEE {
                1.0
            } else {
                let span = CEILING - SOFT_KNEE;
                let compressed = SOFT_KNEE + span * ((output - SOFT_KNEE) / span).tanh();
                (compressed / output).min(1.0)
            };

            // Dual-stage program-dependent release (fast on brief transients, smooth on sustained loud passages)
            if limit < self.limiter_gain {
                self.limiter_gain = limit;
            } else {
                let target_rel = self.limiter_slow_gain.min(limit);
                let fast = self.limiter_gain + (limit - self.limiter_gain) * self.limiter_fast_release;
                let slow = self.limiter_gain + (target_rel - self.limiter_gain) * self.limiter_slow_release;
                self.limiter_gain = fast.min(slow).max(self.limiter_gain);
                if limit > self.limiter_gain {
                    // Always recover smoothly toward 1.0 when signal drops
                    self.limiter_gain += (limit - self.limiter_gain) * self.limiter_slow_release;
                }
            }
            if limit < self.limiter_slow_gain {
                self.limiter_slow_gain += (limit - self.limiter_slow_gain) * self.limiter_fast_release;
            } else {
                self.limiter_slow_gain += (limit - self.limiter_slow_gain) * self.limiter_slow_release;
            }
            if self.limiter_gain < min_lim {
                min_lim = self.limiter_gain;
            }

            let applied_gain = total * self.limiter_gain;
            for c in 0..channels {
                let x = &mut self.scratch[c * MAX_FRAMES + f];
                *x = soft_ceiling(*x * applied_gain);
            }
            gain += step;
        }

        let gr_db = if min_lim < 0.999 {
            (-20.0 * min_lim.max(1e-4).log10()).clamp(0.0, 24.0)
        } else {
            0.0
        };
        self.gain_reduction_db = gr_db.max(self.gain_reduction_db * self.block_level_decay);
    }
}

#[inline]
fn soft_ceiling(v: f32) -> f32 {
    let a = v.abs();
    if a <= CEILING {
        v
    } else {
        // Silky analog soft-saturation safety ceiling: strictly <= 0.994 < 1.0
        const HEADROOM: f32 = 0.044;
        v.signum() * (CEILING + HEADROOM * ((a - CEILING) / HEADROOM).tanh())
    }
}

/// Lock-free real-time studio DSP chain:
/// input gain -> EQ (10 graphic or up to 10 parametric bands) -> bass shelf -> clarity shelf
/// -> vocal presence & anti-mud -> analog warmth -> bass-mono 3D width -> RMS loudness leveler
/// -> boost -> dual-stage soft-knee mastering limiter -> click-free bypass crossfade.
pub struct AudioProcessor {
    params_version: AtomicU64,
    params_slot: Mutex<ParamsSlot>,
    sample_rate_bits: AtomicU64,
    audio_state: Mutex<AudioState>,
    ring: Box<[AtomicU32]>,
    ring_write: AtomicI64,
    input_ring: Box<[AtomicU32]>,
    input_write: AtomicI64,
    callbacks: AtomicI64,
    published_input_level: AtomicU32,
    published_output_level: AtomicU32,
    published_output_level_l: AtomicU32,
    published_output_level_r: AtomicU32,
    published_gr_db: AtomicU32,
}

impl Default for AudioProcessor {
    fn default() -> Self {
        Self::new()
    }
}

impl AudioProcessor {
    pub fn new() -> Self {
        let make_ring = || {
            (0..SPECTRUM_CAPACITY)
                .map(|_| AtomicU32::new(0))
                .collect::<Vec<_>>()
                .into_boxed_slice()
        };
        Self {
            params_version: AtomicU64::new(1),
            params_slot: Mutex::new(ParamsSlot {
                pending: ProcessorParams::default(),
                last_settings: None,
                last_bypass: false,
                sample_rate: 48000.0,
            }),
            sample_rate_bits: AtomicU64::new(48000.0_f64.to_bits()),
            audio_state: Mutex::new(AudioState::new()),
            ring: make_ring(),
            ring_write: AtomicI64::new(0),
            input_ring: make_ring(),
            input_write: AtomicI64::new(0),
            callbacks: AtomicI64::new(0),
            published_input_level: AtomicU32::new(0),
            published_output_level: AtomicU32::new(0),
            published_output_level_l: AtomicU32::new(0),
            published_output_level_r: AtomicU32::new(0),
            published_gr_db: AtomicU32::new(0),
        }
    }

    pub fn filters(settings: &SoundSettings, sample_rate: f64) -> [Biquad; FILTER_COUNT] {
        let mut out = [Biquad::IDENTITY; FILTER_COUNT];
        match settings.mode {
            EQMode::Graphic => {
                for i in 0..FREQUENCIES.len() {
                    out[i] = Biquad::peaking(FREQUENCIES[i], settings.gains[i] as f64, BAND_Q, sample_rate);
                }
            }
            EQMode::Parametric => {
                for (i, band) in settings.bands.iter().take(EQ_SLOTS).enumerate() {
                    out[i] = band.to_biquad(sample_rate);
                }
            }
        }
        out[EQ_SLOTS] = Biquad::low_shelf(BASS_FREQUENCY, settings.bass as f64, sample_rate, None);
        out[EQ_SLOTS + 1] = Biquad::high_shelf(CLARITY_FREQUENCY, settings.clarity as f64, sample_rate, None);
        let vocal = settings.vocal.clamp(0.0, 1.0) as f64;
        if vocal > 0.005 {
            // Studio vocal presence bell (+4.8 dB @ 2.85 kHz) + gentle low-mid mud cleanup (-1.8 dB @ 260 Hz)
            out[EQ_SLOTS + 2] = Biquad::peaking(VOCAL_PRESENCE_FREQ, vocal * 4.8, 0.9, sample_rate);
            out[EQ_SLOTS + 3] = Biquad::peaking(VOCAL_MUD_FREQ, -vocal * 1.8, 1.1, sample_rate);
        }
        out
    }

    pub fn sample_rate(&self) -> f64 {
        f64::from_bits(self.sample_rate_bits.load(Ordering::Acquire))
    }

    pub fn prepare(&self, sample_rate: f64) {
        self.sample_rate_bits.store(sample_rate.to_bits(), Ordering::Release);
        let coef = |seconds: f64| (1.0 - (-1.0 / (seconds * sample_rate)).exp()) as f32;

        {
            let mut st = self.audio_state.lock().unwrap();
            st.attack = coef(0.008);
            st.release = coef(0.32);
            st.limiter_fast_release = coef(0.028);
            st.limiter_slow_release = coef(0.185);
            st.side_lp_coef = (1.0 - (-2.0 * PI * 120.0 / sample_rate).exp()) as f32;
            st.warmth_lp_coef = (1.0 - (-2.0 * PI * 320.0 / sample_rate).exp()) as f32;
            st.bypass_step = (1.0 / (0.012 * sample_rate).max(1.0)) as f32;
            st.smoothing_frames = (0.02 * sample_rate) as f32;
            st.level_frames = (0.3 * sample_rate) as f32;
            st.block_frames = 0;
            st.was_fully_bypassed = true;
            st.side_lp = 0.0;
            st.warmth_lp = [0.0; MAX_CHANNELS];
            st.input_level = 0.0;
            st.output_level = 0.0;
            st.output_level_l = 0.0;
            st.output_level_r = 0.0;
            st.gain_reduction_db = 0.0;
            st.limiter_gain = 1.0;
            st.limiter_slow_gain = 1.0;
            st.active_count = 0;
            st.coeffs.fill(Biquad::IDENTITY);
            st.applied_version = 0;
        }
        self.published_input_level.store(0, Ordering::Relaxed);
        self.published_output_level.store(0, Ordering::Relaxed);
        self.published_output_level_l.store(0, Ordering::Relaxed);
        self.published_output_level_r.store(0, Ordering::Relaxed);
        self.published_gr_db.store(0, Ordering::Relaxed);

        let mut slot = self.params_slot.lock().unwrap();
        slot.sample_rate = sample_rate;
        if let Some(ref settings) = slot.last_settings.clone() {
            let bypass = slot.last_bypass;
            slot.pending = Self::build_params(settings, bypass, sample_rate);
            self.params_version.fetch_add(1, Ordering::Release);
        }
    }

    pub fn update(&self, settings: &SoundSettings, bypass: bool) {
        let mut slot = self.params_slot.lock().unwrap();
        let sr = slot.sample_rate;
        slot.last_settings = Some(settings.clone());
        slot.last_bypass = bypass;
        slot.pending = Self::build_params(settings, bypass, sr);
        self.params_version.fetch_add(1, Ordering::Release);
    }

    fn build_params(settings: &SoundSettings, bypass: bool, sample_rate: f64) -> ProcessorParams {
        ProcessorParams {
            filters: Self::filters(settings, sample_rate),
            input_gain: 10.0_f32.powf(settings.preamp / 20.0),
            output_gain: 10.0_f32.powf(settings.boost / 20.0),
            width: settings.width,
            loudness: settings.loudness,
            warmth: settings.warmth.clamp(0.0, 1.0),
            bypass,
        }
    }

    pub fn callback_count(&self) -> i64 {
        self.callbacks.load(Ordering::Relaxed)
    }

    pub fn current_input_level(&self) -> f32 {
        f32::from_bits(self.published_input_level.load(Ordering::Relaxed))
    }

    pub fn current_output_level(&self) -> f32 {
        f32::from_bits(self.published_output_level.load(Ordering::Relaxed))
    }

    pub fn current_output_levels_lr(&self) -> (f32, f32) {
        (
            f32::from_bits(self.published_output_level_l.load(Ordering::Relaxed)),
            f32::from_bits(self.published_output_level_r.load(Ordering::Relaxed)),
        )
    }

    pub fn current_gain_reduction_db(&self) -> f32 {
        f32::from_bits(self.published_gr_db.load(Ordering::Relaxed))
    }

    pub fn sample_write_position(&self) -> i64 {
        self.ring_write.load(Ordering::Acquire)
    }

    pub fn input_write_position(&self) -> i64 {
        self.input_write.load(Ordering::Acquire)
    }

    pub fn read_input(&self, position: &mut i64, buffer: &mut [f32]) -> usize {
        let end = self.input_write.load(Ordering::Acquire);
        let start = (*position).clamp(end - SPECTRUM_CAPACITY as i64, end);
        let count = ((end - start) as usize).min(buffer.len());
        let mask = (SPECTRUM_CAPACITY - 1) as i64;
        for (i, dst) in buffer[..count].iter_mut().enumerate() {
            let idx = ((start + i as i64) & mask) as usize;
            *dst = f32::from_bits(self.input_ring[idx].load(Ordering::Relaxed));
        }
        *position = start + count as i64;
        count
    }

    pub fn reset_levels(&self) {
        if let Ok(mut st) = self.audio_state.try_lock() {
            st.input_level = 0.0;
            st.output_level = 0.0;
            st.output_level_l = 0.0;
            st.output_level_r = 0.0;
            st.gain_reduction_db = 0.0;
        }
        self.published_input_level.store(0, Ordering::Relaxed);
        self.published_output_level.store(0, Ordering::Relaxed);
        self.published_output_level_l.store(0, Ordering::Relaxed);
        self.published_output_level_r.store(0, Ordering::Relaxed);
        self.published_gr_db.store(0, Ordering::Relaxed);
    }

    pub fn copy_recent_samples(&self, buffer: &mut [f32]) {
        let count = buffer.len().min(SPECTRUM_CAPACITY);
        let end = self.ring_write.load(Ordering::Acquire);
        let mask = (SPECTRUM_CAPACITY - 1) as i64;
        for (i, dst) in buffer[..count].iter_mut().enumerate() {
            let idx = ((end - count as i64 + i as i64) & mask) as usize;
            *dst = f32::from_bits(self.ring[idx].load(Ordering::Relaxed));
        }
    }

    /// Processes interleaved float frames. `input` may be `None` for silence.
    /// Returns the peak of the unprocessed input.
    pub fn process(&self, input: Option<&[f32]>, output: &mut [f32], frames: usize, channels: usize) -> f32 {
        if frames == 0 || channels == 0 {
            return 0.0;
        }
        let mut st = self.audio_state.lock().unwrap();
        let mut peak_in = 0.0f32;
        let mut done = 0;
        while done < frames {
            let n = (frames - done).min(MAX_FRAMES);
            let offset = done * channels;
            let len = n * channels;
            let in_slice = input.map(|src| &src[offset..offset + len]);
            let out_slice = &mut output[offset..offset + len];
            let p = self.process_block(&mut st, in_slice, out_slice, n, channels);
            if p > peak_in {
                peak_in = p;
            }
            done += n;
        }
        peak_in
    }

    fn pull_params(&self, st: &mut AudioState) {
        let ver = self.params_version.load(Ordering::Acquire);
        if ver == st.applied_version {
            return;
        }
        let Ok(slot) = self.params_slot.try_lock() else {
            return;
        };
        let next = slot.pending;
        drop(slot);

        // Snap wet_mix on very first pull (initial state) so tests/startup don't fade from silence
        if st.applied_version == 0 {
            st.wet_mix = if next.bypass { 0.0 } else { 1.0 };
            st.was_fully_bypassed = next.bypass;
        }

        st.active_count = 0;
        for i in 0..FILTER_COUNT {
            let k = next.filters[i];
            if k.is_identity() {
                if !st.coeffs[i].is_identity() {
                    st.clear_filter_state(i);
                }
            } else {
                st.active_filters[st.active_count] = i;
                st.active_count += 1;
            }
            st.coeffs[i] = k;
        }
        st.target = next;
        st.applied_version = ver;
    }

    fn process_block(
        &self,
        st: &mut AudioState,
        input: Option<&[f32]>,
        output: &mut [f32],
        frames: usize,
        stride: usize,
    ) -> f32 {
        self.callbacks.fetch_add(1, Ordering::Relaxed);
        self.pull_params(st);
        let channels = stride.min(MAX_CHANNELS);
        if frames != st.block_frames {
            st.update_block_constants(frames);
        }

        // Deinterleave into planar scratch
        for c in 0..channels {
            let dst = &mut st.scratch[c * MAX_FRAMES..c * MAX_FRAMES + frames];
            match input {
                None => dst.fill(0.0),
                Some(src) => {
                    for f in 0..frames {
                        dst[f] = src[f * stride + c];
                    }
                }
            }
        }

        let in_peak = Self::peak(&st.scratch, frames, channels);
        Self::write_ring(&self.input_ring, &self.input_write, &st.scratch, frames, channels);

        let target_wet = if st.target.bypass { 0.0f32 } else { 1.0f32 };
        let is_steady_bypass = target_wet == 0.0 && st.wet_mix <= 0.0;

        if is_steady_bypass {
            st.was_fully_bypassed = true;
            st.gain_reduction_db = 0.0;
        } else {
            let need_crossfade = (st.wet_mix - target_wet).abs() > 1e-5;
            if need_crossfade {
                for c in 0..channels {
                    let s0 = c * MAX_FRAMES;
                    st.dry_scratch[s0..s0 + frames].copy_from_slice(&st.scratch[s0..s0 + frames]);
                }
            }
            if st.was_fully_bypassed {
                st.filter_state.fill(0.0);
                st.side_lp = 0.0;
                st.warmth_lp = [0.0; MAX_CHANNELS];
                st.envelope = 0.0;
                st.leveler_gain = 1.0;
                st.leveler_step = 0.0;
                st.limiter_gain = 1.0;
                st.limiter_slow_gain = 1.0;
                st.gain_reduction_db = 0.0;
                st.was_fully_bypassed = false;
            }
            st.apply_input_gain(frames, channels);
            for i in 0..st.active_count {
                let idx = st.active_filters[i];
                st.run_filter(idx, frames, channels);
            }
            st.apply_warmth(frames, channels);
            if channels == 2 {
                st.apply_width(frames);
            }
            st.apply_dynamics(frames, channels);

            // Click-free 12ms dry/wet bypass crossfade
            if need_crossfade {
                let step = if target_wet > st.wet_mix {
                    st.bypass_step
                } else {
                    -st.bypass_step
                };
                let start_mix = st.wet_mix;
                for c in 0..channels {
                    let s0 = c * MAX_FRAMES;
                    let wet = &mut st.scratch[s0..s0 + frames];
                    let dry = &st.dry_scratch[s0..s0 + frames];
                    let mut m = start_mix;
                    for f in 0..frames {
                        m = (m + step).clamp(0.0, 1.0);
                        wet[f] = dry[f] * (1.0 - m) + wet[f] * m;
                    }
                }
                st.wet_mix = (start_mix + step * frames as f32).clamp(0.0, 1.0);
            }
        }

        let peak_l = Self::channel_peak(&st.scratch, 0, frames);
        let peak_r = if channels >= 2 {
            Self::channel_peak(&st.scratch, 1, frames)
        } else {
            peak_l
        };
        let out_peak = Self::peak(&st.scratch, frames, channels);
        st.input_level = in_peak.max(st.input_level * st.block_level_decay);
        st.output_level = out_peak.max(st.output_level * st.block_level_decay);
        st.output_level_l = peak_l.max(st.output_level_l * st.block_level_decay);
        st.output_level_r = peak_r.max(st.output_level_r * st.block_level_decay);
        self.published_input_level
            .store(st.input_level.to_bits(), Ordering::Relaxed);
        self.published_output_level
            .store(st.output_level.to_bits(), Ordering::Relaxed);
        self.published_output_level_l
            .store(st.output_level_l.to_bits(), Ordering::Relaxed);
        self.published_output_level_r
            .store(st.output_level_r.to_bits(), Ordering::Relaxed);
        self.published_gr_db
            .store(st.gain_reduction_db.to_bits(), Ordering::Relaxed);

        Self::write_ring(&self.ring, &self.ring_write, &st.scratch, frames, channels);

        // Interleave back to output
        for c in 0..stride {
            if c < channels {
                let src = &st.scratch[c * MAX_FRAMES..c * MAX_FRAMES + frames];
                for f in 0..frames {
                    output[f * stride + c] = src[f];
                }
            } else {
                for f in 0..frames {
                    output[f * stride + c] = 0.0;
                }
            }
        }

        in_peak
    }

    fn channel_peak(scratch: &[f32], ch: usize, frames: usize) -> f32 {
        let mut result = 0.0f32;
        for &x in &scratch[ch * MAX_FRAMES..ch * MAX_FRAMES + frames] {
            let a = x.abs();
            if a > result {
                result = a;
            }
        }
        result
    }

    fn peak(scratch: &[f32], frames: usize, channels: usize) -> f32 {
        let mut result = 0.0f32;
        for c in 0..channels {
            for &x in &scratch[c * MAX_FRAMES..c * MAX_FRAMES + frames] {
                let a = x.abs();
                if a > result {
                    result = a;
                }
            }
        }
        result
    }

    fn write_ring(
        target: &[AtomicU32],
        position: &AtomicI64,
        scratch: &[f32],
        frames: usize,
        channels: usize,
    ) {
        let mask = (SPECTRUM_CAPACITY - 1) as i64;
        let mut write = position.load(Ordering::Relaxed);
        let scale = 1.0 / channels as f32;
        for f in 0..frames {
            let mut sum = 0.0f32;
            for c in 0..channels {
                sum += scratch[c * MAX_FRAMES + f];
            }
            let idx = (write & mask) as usize;
            target[idx].store((sum * scale).to_bits(), Ordering::Relaxed);
            write += 1;
        }
        position.store(write, Ordering::Release);
    }
}
