use std::f64::consts::{PI, SQRT_2};

/// Normalized biquad coefficients (RBJ Audio EQ Cookbook).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Biquad {
    pub b0: f64,
    pub b1: f64,
    pub b2: f64,
    pub a1: f64,
    pub a2: f64,
}

impl Biquad {
    pub const IDENTITY: Self = Self {
        b0: 1.0,
        b1: 0.0,
        b2: 0.0,
        a1: 0.0,
        a2: 0.0,
    };

    #[inline]
    pub fn butterworth_q() -> f64 {
        1.0 / SQRT_2
    }

    #[inline]
    fn normalized(b0: f64, b1: f64, b2: f64, a0: f64, a1: f64, a2: f64) -> Self {
        Self {
            b0: b0 / a0,
            b1: b1 / a0,
            b2: b2 / a0,
            a1: a1 / a0,
            a2: a2 / a0,
        }
    }

    pub fn peaking(frequency: f64, gain_db: f64, q: f64, sample_rate: f64) -> Self {
        if gain_db == 0.0 || frequency >= sample_rate * 0.45 {
            return Self::IDENTITY;
        }
        let a = 10.0_f64.powf(gain_db / 40.0);
        let w0 = 2.0 * PI * frequency / sample_rate;
        let alpha = w0.sin() / (2.0 * q);
        let cosw = w0.cos();
        Self::normalized(
            1.0 + alpha * a,
            -2.0 * cosw,
            1.0 - alpha * a,
            1.0 + alpha / a,
            -2.0 * cosw,
            1.0 - alpha / a,
        )
    }

    pub fn low_shelf(frequency: f64, gain_db: f64, sample_rate: f64, q: Option<f64>) -> Self {
        if gain_db == 0.0 {
            return Self::IDENTITY;
        }
        let a = 10.0_f64.powf(gain_db / 40.0);
        let w0 = 2.0 * PI * frequency / sample_rate;
        let cosw = w0.cos();
        let k = 2.0 * a.sqrt() * w0.sin() / (2.0 * q.unwrap_or_else(Self::butterworth_q));
        Self::normalized(
            a * ((a + 1.0) - (a - 1.0) * cosw + k),
            2.0 * a * ((a - 1.0) - (a + 1.0) * cosw),
            a * ((a + 1.0) - (a - 1.0) * cosw - k),
            (a + 1.0) + (a - 1.0) * cosw + k,
            -2.0 * ((a - 1.0) + (a + 1.0) * cosw),
            (a + 1.0) + (a - 1.0) * cosw - k,
        )
    }

    pub fn high_shelf(frequency: f64, gain_db: f64, sample_rate: f64, q: Option<f64>) -> Self {
        if gain_db == 0.0 || frequency >= sample_rate * 0.45 {
            return Self::IDENTITY;
        }
        let a = 10.0_f64.powf(gain_db / 40.0);
        let w0 = 2.0 * PI * frequency / sample_rate;
        let cosw = w0.cos();
        let k = 2.0 * a.sqrt() * w0.sin() / (2.0 * q.unwrap_or_else(Self::butterworth_q));
        Self::normalized(
            a * ((a + 1.0) + (a - 1.0) * cosw + k),
            -2.0 * a * ((a - 1.0) + (a + 1.0) * cosw),
            a * ((a + 1.0) + (a - 1.0) * cosw - k),
            (a + 1.0) - (a - 1.0) * cosw + k,
            2.0 * ((a - 1.0) - (a + 1.0) * cosw),
            (a + 1.0) - (a - 1.0) * cosw - k,
        )
    }

    pub fn high_pass(frequency: f64, sample_rate: f64, q: Option<f64>) -> Self {
        if frequency >= sample_rate * 0.45 {
            return Self::IDENTITY;
        }
        let w0 = 2.0 * PI * frequency / sample_rate;
        let alpha = w0.sin() / (2.0 * q.unwrap_or_else(Self::butterworth_q));
        let cosw = w0.cos();
        Self::normalized(
            (1.0 + cosw) / 2.0,
            -(1.0 + cosw),
            (1.0 + cosw) / 2.0,
            1.0 + alpha,
            -2.0 * cosw,
            1.0 - alpha,
        )
    }

    pub fn low_pass(frequency: f64, sample_rate: f64, q: Option<f64>) -> Self {
        if frequency >= sample_rate * 0.45 {
            return Self::IDENTITY;
        }
        let w0 = 2.0 * PI * frequency / sample_rate;
        let alpha = w0.sin() / (2.0 * q.unwrap_or_else(Self::butterworth_q));
        let cosw = w0.cos();
        Self::normalized(
            (1.0 - cosw) / 2.0,
            1.0 - cosw,
            (1.0 - cosw) / 2.0,
            1.0 + alpha,
            -2.0 * cosw,
            1.0 - alpha,
        )
    }

    #[inline]
    pub fn is_identity(self) -> bool {
        self.b0 == 1.0 && self.b1 == 0.0 && self.b2 == 0.0 && self.a1 == 0.0 && self.a2 == 0.0
    }

    #[inline]
    pub fn power(self, cos1: f64, sin1: f64, cos2: f64, sin2: f64) -> f64 {
        let nr = self.b0 + self.b1 * cos1 + self.b2 * cos2;
        let ni = -(self.b1 * sin1 + self.b2 * sin2);
        let dr = 1.0 + self.a1 * cos1 + self.a2 * cos2;
        let di = -(self.a1 * sin1 + self.a2 * sin2);
        (nr * nr + ni * ni) / (dr * dr + di * di).max(1e-30)
    }

    pub fn magnitude_db(self, frequency: f64, sample_rate: f64) -> f64 {
        let w = 2.0 * PI * frequency / sample_rate;
        10.0 * self
            .power(w.cos(), w.sin(), (2.0 * w).cos(), (2.0 * w).sin())
            .max(1e-30)
            .log10()
    }
}

/// Precomputed trigonometry for evaluating an EQ response at log-spaced frequencies.
pub struct ResponseTable {
    pub frequencies: Vec<f64>,
    cos1: Vec<f64>,
    sin1: Vec<f64>,
    cos2: Vec<f64>,
    sin2: Vec<f64>,
}

impl ResponseTable {
    pub fn new(sample_rate: f64, count: usize, low: f64, high: f64) -> Self {
        let mut frequencies = Vec::with_capacity(count);
        let mut cos1 = Vec::with_capacity(count);
        let mut sin1 = Vec::with_capacity(count);
        let mut cos2 = Vec::with_capacity(count);
        let mut sin2 = Vec::with_capacity(count);
        let denom = (count.saturating_sub(1)).max(1) as f64;
        for i in 0..count {
            let f = low * (high / low).powf(i as f64 / denom);
            let w = 2.0 * PI * f / sample_rate;
            frequencies.push(f);
            cos1.push(w.cos());
            sin1.push(w.sin());
            cos2.push((2.0 * w).cos());
            sin2.push((2.0 * w).sin());
        }
        Self {
            frequencies,
            cos1,
            sin1,
            cos2,
            sin2,
        }
    }

    pub fn decibels(&self, filters: &[Biquad], gain: f64) -> Vec<f64> {
        let active: Vec<Biquad> = filters.iter().copied().filter(|f| !f.is_identity()).collect();
        let mut result = vec![0.0; self.frequencies.len()];
        for i in 0..result.len() {
            let mut power = 1.0;
            for k in &active {
                power *= k.power(self.cos1[i], self.sin1[i], self.cos2[i], self.sin2[i]);
            }
            result[i] = 10.0 * power.max(1e-30).log10() + gain;
        }
        result
    }
}
