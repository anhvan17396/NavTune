use std::f64::consts::PI;
use std::time::Instant;

use crate::audio::processor::AudioProcessor;

pub const FFT_SIZE: usize = 2048;
const LOG2_SIZE: usize = 11;

pub struct SpectrumAnalyzer {
    band_count: usize,
    window: [f32; FFT_SIZE],
    re: [f32; FFT_SIZE],
    im: [f32; FFT_SIZE],
    cos_table: [f32; FFT_SIZE / 2],
    sin_table: [f32; FFT_SIZE / 2],
    bit_reverse: [usize; FFT_SIZE],
    levels: Vec<f32>,
    bins: Vec<(usize, usize)>,
    bins_sample_rate: f64,
    offset_db: f32,
}

impl SpectrumAnalyzer {
    pub fn new(band_count: usize) -> Self {
        let mut window = [0.0f32; FFT_SIZE];
        let mut bit_reverse = [0usize; FFT_SIZE];
        for i in 0..FFT_SIZE {
            window[i] = (0.5 * (1.0 - (2.0 * PI * i as f64 / FFT_SIZE as f64).cos())) as f32;
            let mut r = 0usize;
            for b in 0..LOG2_SIZE {
                r |= ((i >> b) & 1) << (LOG2_SIZE - 1 - b);
            }
            bit_reverse[i] = r;
        }
        let mut cos_table = [0.0f32; FFT_SIZE / 2];
        let mut sin_table = [0.0f32; FFT_SIZE / 2];
        for i in 0..(FFT_SIZE / 2) {
            let angle = 2.0 * PI * i as f64 / FFT_SIZE as f64;
            cos_table[i] = angle.cos() as f32;
            sin_table[i] = -angle.sin() as f32;
        }
        let offset_db = (20.0 * (FFT_SIZE as f64 / 4.0).log10()
            - 20.0 * (2.0 * (2.0_f64 / 3.0).sqrt()).log10()) as f32;

        Self {
            band_count,
            window,
            re: [0.0; FFT_SIZE],
            im: [0.0; FFT_SIZE],
            cos_table,
            sin_table,
            bit_reverse,
            levels: vec![0.0; band_count],
            bins: Vec::new(),
            bins_sample_rate: 0.0,
            offset_db,
        }
    }

    pub fn band_count(&self) -> usize {
        self.band_count
    }

    pub fn analyze(&mut self, samples: &[f32], sample_rate: f64) -> &[f32] {
        if sample_rate != self.bins_sample_rate {
            self.compute_bins(sample_rate);
        }
        for i in 0..FFT_SIZE {
            let j = self.bit_reverse[i];
            self.re[j] = if i < samples.len() {
                samples[i] * self.window[i]
            } else {
                0.0
            };
            self.im[j] = 0.0;
        }
        self.fft();
        for (band, &(first, count)) in self.bins.iter().enumerate() {
            let mut peak = 0.0f32;
            for k in first..(first + count) {
                let p = self.re[k] * self.re[k] + self.im[k] * self.im[k];
                if p > peak {
                    peak = p;
                }
            }
            let db = 10.0 * (peak + 1e-18).log10() - self.offset_db;
            self.levels[band] = ((db + 80.0) / 80.0).clamp(0.0, 1.0);
        }
        &self.levels
    }

    fn fft(&mut self) {
        let mut size = 2;
        while size <= FFT_SIZE {
            let half = size >> 1;
            let step = FFT_SIZE / size;
            let mut start = 0;
            while start < FFT_SIZE {
                for k in 0..half {
                    let wr = self.cos_table[k * step];
                    let wi = self.sin_table[k * step];
                    let a = start + k;
                    let b = a + half;
                    let tr = wr * self.re[b] - wi * self.im[b];
                    let ti = wr * self.im[b] + wi * self.re[b];
                    self.re[b] = self.re[a] - tr;
                    self.im[b] = self.im[a] - ti;
                    self.re[a] += tr;
                    self.im[a] += ti;
                }
                start += size;
            }
            size <<= 1;
        }
    }

    fn compute_bins(&mut self, sample_rate: f64) {
        self.bins_sample_rate = sample_rate;
        let half = FFT_SIZE / 2;
        let bin_width = sample_rate / FFT_SIZE as f64;
        self.bins.clear();
        self.bins.reserve(self.band_count);
        for band in 0..self.band_count {
            let lo = 20.0 * 1000.0_f64.powf(band as f64 / self.band_count as f64);
            let hi = 20.0 * 1000.0_f64.powf((band + 1) as f64 / self.band_count as f64);
            let first = ((lo / bin_width) as usize).clamp(1, half - 1);
            let last = ((hi / bin_width) as usize).clamp(first, half - 1);
            self.bins.push((first, last - first + 1));
        }
    }
}

pub const SPECTRUM_BAND_COUNT: usize = 64;

/// Spectrum + peak-hold model computed on demand when a visible graph asks for a frame.
pub struct SpectrumModel {
    analyzer: SpectrumAnalyzer,
    samples: Vec<f32>,
    bands: [f32; SPECTRUM_BAND_COUNT],
    peaks: [f32; SPECTRUM_BAND_COUNT],
    last_update: Option<Instant>,
}

impl Default for SpectrumModel {
    fn default() -> Self {
        Self::new()
    }
}

impl SpectrumModel {
    pub fn new() -> Self {
        Self {
            analyzer: SpectrumAnalyzer::new(SPECTRUM_BAND_COUNT),
            samples: vec![0.0; FFT_SIZE],
            bands: [0.0; SPECTRUM_BAND_COUNT],
            peaks: [0.0; SPECTRUM_BAND_COUNT],
            last_update: None,
        }
    }

    pub fn update(&mut self, now: Instant, processor: Option<&AudioProcessor>, sample_rate: f64) -> (&[f32; SPECTRUM_BAND_COUNT], &[f32; SPECTRUM_BAND_COUNT]) {
        let elapsed = self
            .last_update
            .map(|prev| now.saturating_duration_since(prev).as_secs_f64())
            .unwrap_or(1.0);
        if elapsed <= 0.012 {
            return (&self.bands, &self.peaks);
        }
        self.last_update = Some(now);

        let Some(proc) = processor else {
            self.clear();
            return (&self.bands, &self.peaks);
        };
        if sample_rate <= 0.0 {
            self.clear();
            return (&self.bands, &self.peaks);
        }
        proc.copy_recent_samples(&mut self.samples);
        let fresh = self.analyzer.analyze(&self.samples, sample_rate);
        let dt = elapsed.clamp(0.0, 0.1) as f32;
        let fall = dt * 0.78;
        let peak_fall = dt * 0.24;
        for i in 0..SPECTRUM_BAND_COUNT {
            self.bands[i] = fresh[i].max(self.bands[i] - fall);
            self.peaks[i] = self.bands[i].max(self.peaks[i] - peak_fall);
        }
        (&self.bands, &self.peaks)
    }

    pub fn clear(&mut self) {
        self.bands.fill(0.0);
        self.peaks.fill(0.0);
    }

    /// Low-frequency energy (20..160 Hz, bands 0..14) normalized to 0..1 for ambient glow pulsing.
    pub fn bass_energy(&self) -> f32 {
        let mut sum = 0.0f32;
        let count = 14usize.min(SPECTRUM_BAND_COUNT);
        for i in 0..count {
            sum += self.bands[i];
        }
        (sum / count as f32).clamp(0.0, 1.0)
    }
}
