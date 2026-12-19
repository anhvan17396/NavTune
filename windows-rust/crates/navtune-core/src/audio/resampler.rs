use std::f64::consts::PI;

const ROLLOFF: f64 = 0.9475937;
const ZERO_CROSSINGS: f64 = 32.0;
const BETA: f64 = 9.0;

/// Streaming mono sample-rate converter (Kaiser-windowed sinc, rational polyphase).
pub struct Resampler {
    input_rate: usize,
    output_rate: usize,
    up: usize,
    down: usize,
    half: usize,
    width: usize,
    table: Vec<f32>,
    buffer: Vec<f32>,
    length: usize,
    index: usize,
    phase: usize,
}

impl Resampler {
    pub fn new(input_rate: usize, output_rate: usize) -> Self {
        assert!(input_rate > 0 && output_rate > 0);
        let g = gcd(input_rate, output_rate);
        let up = output_rate / g;
        let down = input_rate / g;

        let cutoff = ROLLOFF * 0.5 * input_rate.min(output_rate) as f64 / input_rate as f64;
        let half = (ZERO_CROSSINGS / (2.0 * cutoff)).ceil() as usize;
        let width = 2 * half;
        let mut table = vec![0.0f32; up * width];
        let norm = bessel_i0(BETA);

        for p in 0..up {
            let fraction = p as f64 / up as f64;
            let mut sum = 0.0f64;
            let taps = &mut table[p * width..(p + 1) * width];
            for j in 0..width {
                let t = j as f64 - (half - 1) as f64 - fraction;
                let x = t / half as f64;
                let window = if x.abs() >= 1.0 {
                    0.0
                } else {
                    bessel_i0(BETA * (1.0 - x * x).sqrt()) / norm
                };
                let v = 2.0 * cutoff * sinc(2.0 * cutoff * t) * window;
                taps[j] = v as f32;
                sum += v;
            }
            for tap in taps.iter_mut() {
                *tap = (*tap as f64 / sum) as f32;
            }
        }

        let mut resampler = Self {
            input_rate,
            output_rate,
            up,
            down,
            half,
            width,
            table,
            buffer: vec![0.0; 4096.max(2 * width)],
            length: 0,
            index: 0,
            phase: 0,
        };
        resampler.reset();
        resampler
    }

    pub fn input_rate(&self) -> usize {
        self.input_rate
    }

    pub fn output_rate(&self) -> usize {
        self.output_rate
    }

    pub fn max_output(&self, input_count: usize) -> usize {
        ((input_count + self.width) as u64 * self.up as u64 / self.down as u64) as usize + 2
    }

    pub fn reset(&mut self) {
        self.length = self.half - 1;
        self.buffer[..self.length].fill(0.0);
        self.index = self.half - 1;
        self.phase = 0;
    }

    pub fn process(&mut self, input: &[f32], output: &mut [f32]) -> usize {
        if self.length + input.len() > self.buffer.len() {
            let new_len = (self.buffer.len() * 2).max(self.length + input.len());
            self.buffer.resize(new_len, 0.0);
        }
        self.buffer[self.length..self.length + input.len()].copy_from_slice(input);
        self.length += input.len();

        let mut produced = 0;
        while self.index + self.half < self.length && produced < output.len() {
            let start = self.index + 1 - self.half;
            let a = &self.buffer[start..start + self.width];
            let b = &self.table[self.phase * self.width..(self.phase + 1) * self.width];
            output[produced] = dot(a, b);
            produced += 1;

            self.phase += self.down;
            self.index += self.phase / self.up;
            self.phase %= self.up;
        }

        let consumed = (self.index + 1).saturating_sub(self.half).min(self.length);
        if consumed > 0 {
            self.buffer.copy_within(consumed..self.length, 0);
            self.length -= consumed;
            self.index -= consumed;
        }
        produced
    }
}

#[inline]
fn dot(a: &[f32], b: &[f32]) -> f32 {
    let mut sum0 = 0.0f32;
    let mut sum1 = 0.0f32;
    let mut sum2 = 0.0f32;
    let mut sum3 = 0.0f32;
    let chunks_a = a.chunks_exact(4);
    let chunks_b = b.chunks_exact(4);
    let rem_a = chunks_a.remainder();
    let rem_b = chunks_b.remainder();
    for (ca, cb) in chunks_a.zip(chunks_b) {
        sum0 += ca[0] * cb[0];
        sum1 += ca[1] * cb[1];
        sum2 += ca[2] * cb[2];
        sum3 += ca[3] * cb[3];
    }
    let mut total = (sum0 + sum1) + (sum2 + sum3);
    for (&x, &y) in rem_a.iter().zip(rem_b.iter()) {
        total += x * y;
    }
    total
}

fn gcd(mut a: usize, mut b: usize) -> usize {
    while b != 0 {
        let t = a % b;
        a = b;
        b = t;
    }
    a
}

fn sinc(x: f64) -> f64 {
    if x == 0.0 {
        1.0
    } else {
        (PI * x).sin() / (PI * x)
    }
}

fn bessel_i0(x: f64) -> f64 {
    let mut sum = 1.0;
    let mut term = 1.0;
    let q = x * x / 4.0;
    for k in 1..64 {
        term *= q / (k * k) as f64;
        sum += term;
        if term < sum * 1e-17 {
            break;
        }
    }
    sum
}
