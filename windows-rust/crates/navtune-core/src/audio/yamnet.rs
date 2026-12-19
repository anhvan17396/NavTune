use std::collections::HashMap;
use std::f64::consts::PI;
use std::io::{self, ErrorKind};
use std::sync::OnceLock;

pub const SAMPLE_RATE: usize = 16000;
pub const PATCH_FRAMES: usize = 96;
pub const MEL_BANDS: usize = 64;
pub const CLASS_COUNT: usize = 521;
const WINDOW: usize = 400;
const HOP: usize = 160;
const FFT_SIZE: usize = 512;
const BINS: usize = FFT_SIZE / 2 + 1;
const MEL_MIN_HZ: f64 = 125.0;
const MEL_MAX_HZ: f64 = 7500.0;
const LOG_OFFSET: f64 = 0.001;
const EMBEDDING: usize = 1024;

/// Samples one classification looks at: 96 frames of 25 ms, 10 ms apart (0.975 s at 16 kHz).
pub const PATCH_SAMPLES: usize = (PATCH_FRAMES - 1) * HOP + WINDOW;

const LAYER_DEFS: [(usize, usize); 14] = [
    (2, 32),
    (1, 64),
    (2, 128),
    (1, 128),
    (2, 256),
    (1, 256),
    (2, 512),
    (1, 512),
    (1, 512),
    (1, 512),
    (1, 512),
    (1, 512),
    (2, 1024),
    (1, 1024),
];

// Embedded read-only data in PE .rdata section: Windows demand-pages it,
// so 0 bytes of RAM are used until Auto Preset is actually turned on!
static YAMNET_BIN: &[u8] = include_bytes!("../../../../../windows/src/NavTune.Core/Resources/yamnet.bin");
static YAMNET_CLASS_MAP: &str = include_str!("../../../../../windows/src/NavTune.Core/Resources/yamnet_class_map.csv");

struct FeatureTables {
    hann: [f64; WINDOW],
    twiddle_cos: [f64; FFT_SIZE / 2],
    twiddle_sin: [f64; FFT_SIZE / 2],
    bit_reversed: [usize; FFT_SIZE],
    mel_filters: Vec<(usize, Vec<f64>)>,
}

fn feature_tables() -> &'static FeatureTables {
    static TABLES: OnceLock<FeatureTables> = OnceLock::new();
    TABLES.get_or_init(|| {
        let mut hann = [0.0f64; WINDOW];
        for n in 0..WINDOW {
            hann[n] = 0.5 - 0.5 * (2.0 * PI * n as f64 / WINDOW as f64).cos();
        }
        let mut twiddle_cos = [0.0f64; FFT_SIZE / 2];
        let mut twiddle_sin = [0.0f64; FFT_SIZE / 2];
        for k in 0..(FFT_SIZE / 2) {
            let angle = 2.0 * PI * k as f64 / FFT_SIZE as f64;
            twiddle_cos[k] = angle.cos();
            twiddle_sin[k] = angle.sin();
        }
        let bits = FFT_SIZE.trailing_zeros() as usize;
        let mut bit_reversed = [0usize; FFT_SIZE];
        for i in 0..FFT_SIZE {
            let mut r = 0usize;
            for b in 0..bits {
                r |= ((i >> b) & 1) << (bits - 1 - b);
            }
            bit_reversed[i] = r;
        }

        let mel = |hz: f64| 1127.0 * (1.0 + hz / 700.0).ln();
        let low = mel(MEL_MIN_HZ);
        let high = mel(MEL_MAX_HZ);
        let edges: Vec<f64> = (0..MEL_BANDS + 2)
            .map(|i| low + (high - low) * i as f64 / (MEL_BANDS + 1) as f64)
            .collect();
        let mut mel_filters = Vec::with_capacity(MEL_BANDS);
        for m in 0..MEL_BANDS {
            let mut weights = [0.0f64; BINS];
            let mut first: Option<usize> = None;
            let mut last = 0usize;
            for k in 1..BINS {
                let f_mel = mel(k as f64 * (SAMPLE_RATE as f64 / 2.0) / (BINS - 1) as f64);
                let rising = (f_mel - edges[m]) / (edges[m + 1] - edges[m]);
                let falling = (edges[m + 2] - f_mel) / (edges[m + 2] - edges[m + 1]);
                weights[k] = rising.min(falling).max(0.0);
                if weights[k] > 0.0 {
                    if first.is_none() {
                        first = Some(k);
                    }
                    last = k;
                }
            }
            match first {
                Some(f) => mel_filters.push((f, weights[f..=last].to_vec())),
                None => mel_filters.push((0, Vec::new())),
            }
        }

        FeatureTables {
            hann,
            twiddle_cos,
            twiddle_sin,
            bit_reversed,
            mel_filters,
        }
    })
}

struct Separable {
    stride: usize,
    inputs: usize,
    outputs: usize,
    depthwise: Vec<f32>,
    depthwise_bias: Vec<f32>,
    pointwise: Vec<f32>,
    pointwise_bias: Vec<f32>,
}

/// Pure-Rust YAMNet (Google AudioSet 521-class sound classifier).
/// Not thread-safe; intended for use on a single background thread.
pub struct YamNet {
    conv1: Vec<f32>,
    conv1_bias: Vec<f32>,
    layers: Vec<Separable>,
    logits: Vec<f32>,
    logits_bias: Vec<f32>,
    class_names: Vec<String>,
    class_index: HashMap<String, usize>,
    // Reused scratch buffers
    re: [f64; FFT_SIZE],
    im: [f64; FFT_SIZE],
    magnitude: [f64; BINS],
    features: Vec<f32>,
    ping: Vec<f32>,
    pong: Vec<f32>,
    embedding: [f32; EMBEDDING],
}

impl YamNet {
    pub fn load() -> io::Result<Self> {
        Self::from_bytes(YAMNET_BIN, YAMNET_CLASS_MAP)
    }

    pub fn from_bytes(weights: &[u8], class_map_csv: &str) -> io::Result<Self> {
        let mut tensors = read_tensors(weights)?;
        let mut take = |name: &str, expected: &[usize]| -> io::Result<Vec<f32>> {
            let (shape, values) = tensors.remove(name).ok_or_else(|| {
                io::Error::new(ErrorKind::InvalidData, format!("YAMNet weights lack {name}"))
            })?;
            if shape.as_slice() != expected {
                return Err(io::Error::new(
                    ErrorKind::InvalidData,
                    format!("YAMNet {name} shape mismatch: {shape:?} vs {expected:?}"),
                ));
            }
            Ok(values)
        };

        let conv1 = take("conv1.w", &[3, 3, LAYER_DEFS[0].1])?;
        let conv1_bias = take("conv1.b", &[LAYER_DEFS[0].1])?;
        let mut layers = Vec::with_capacity(LAYER_DEFS.len() - 1);
        let mut channels = LAYER_DEFS[0].1;
        for (i, &(stride, filters)) in LAYER_DEFS.iter().enumerate().skip(1) {
            let prefix = format!("l{}", i + 1);
            layers.push(Separable {
                stride,
                inputs: channels,
                outputs: filters,
                depthwise: take(&format!("{prefix}.dw.w"), &[3, 3, channels])?,
                depthwise_bias: take(&format!("{prefix}.dw.b"), &[channels])?,
                pointwise: take(&format!("{prefix}.pw.w"), &[channels, filters])?,
                pointwise_bias: take(&format!("{prefix}.pw.b"), &[filters])?,
            });
            channels = filters;
        }
        let logits = take("logits.w", &[EMBEDDING, CLASS_COUNT])?;
        let logits_bias = take("logits.b", &[CLASS_COUNT])?;

        let class_names = read_class_names(class_map_csv)?;
        let mut class_index = HashMap::with_capacity(class_names.len());
        for (i, name) in class_names.iter().enumerate() {
            class_index.entry(name.clone()).or_insert(i);
        }

        let mut largest = 0usize;
        let mut h = PATCH_FRAMES;
        let mut w = MEL_BANDS;
        for &(stride, filters) in &LAYER_DEFS {
            h = (h + stride - 1) / stride;
            w = (w + stride - 1) / stride;
            largest = largest.max(h * w * filters);
        }

        Ok(Self {
            conv1,
            conv1_bias,
            layers,
            logits,
            logits_bias,
            class_names,
            class_index,
            re: [0.0; FFT_SIZE],
            im: [0.0; FFT_SIZE],
            magnitude: [0.0; BINS],
            features: vec![0.0; PATCH_FRAMES * MEL_BANDS],
            ping: vec![0.0; largest],
            pong: vec![0.0; largest],
            embedding: [0.0; EMBEDDING],
        })
    }

    pub fn class_names(&self) -> &[String] {
        &self.class_names
    }

    pub fn index_of(&self, class_name: &str) -> Option<usize> {
        self.class_index.get(class_name).copied()
    }

    pub fn classify(&mut self, samples: &[f32]) -> Vec<f32> {
        assert!(samples.len() >= PATCH_SAMPLES);
        let tail = &samples[samples.len() - PATCH_SAMPLES..];
        self.compute_features(tail);
        self.infer()
    }

    pub fn log_mel(&mut self, samples: &[f32]) -> Vec<f32> {
        assert!(samples.len() >= PATCH_SAMPLES);
        let tail = &samples[samples.len() - PATCH_SAMPLES..];
        self.compute_features(tail);
        self.features.clone()
    }

    fn compute_features(&mut self, samples: &[f32]) {
        let tables = feature_tables();
        for t in 0..PATCH_FRAMES {
            let frame = &samples[t * HOP..t * HOP + WINDOW];
            for i in 0..WINDOW {
                self.re[i] = frame[i] as f64 * tables.hann[i];
            }
            self.re[WINDOW..FFT_SIZE].fill(0.0);
            self.im.fill(0.0);
            self.fft(tables);
            for k in 0..BINS {
                self.magnitude[k] = (self.re[k] * self.re[k] + self.im[k] * self.im[k]).sqrt();
            }
            for m in 0..MEL_BANDS {
                let (start, ref weights) = tables.mel_filters[m];
                let mut sum = 0.0f64;
                for (j, &w) in weights.iter().enumerate() {
                    sum += self.magnitude[start + j] * w;
                }
                self.features[t * MEL_BANDS + m] = (sum + LOG_OFFSET).ln() as f32;
            }
        }
    }

    fn fft(&mut self, tables: &FeatureTables) {
        for i in 0..FFT_SIZE {
            let j = tables.bit_reversed[i];
            if j > i {
                self.re.swap(i, j);
                self.im.swap(i, j);
            }
        }
        let mut size = 2;
        while size <= FFT_SIZE {
            let half = size >> 1;
            let step = FFT_SIZE / size;
            let mut start = 0;
            while start < FFT_SIZE {
                for k in 0..half {
                    let wr = tables.twiddle_cos[k * step];
                    let wi = -tables.twiddle_sin[k * step];
                    let a = start + k;
                    let b = a + half;
                    let tr = self.re[b] * wr - self.im[b] * wi;
                    let ti = self.re[b] * wi + self.im[b] * wr;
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

    fn infer(&mut self) -> Vec<f32> {
        let (mut h, mut w) = conv1(
            &self.features,
            PATCH_FRAMES,
            MEL_BANDS,
            &self.conv1,
            &self.conv1_bias,
            &mut self.ping,
        );
        let mut use_ping = true;
        for layer in &self.layers {
            if use_ping {
                let (nh, nw) = depthwise(
                    &self.ping,
                    h,
                    w,
                    layer.inputs,
                    layer.stride,
                    &layer.depthwise,
                    &layer.depthwise_bias,
                    &mut self.pong,
                );
                h = nh;
                w = nw;
                pointwise(
                    &self.pong,
                    h * w,
                    layer.inputs,
                    &layer.pointwise,
                    &layer.pointwise_bias,
                    layer.outputs,
                    &mut self.ping,
                );
            } else {
                let (nh, nw) = depthwise(
                    &self.pong,
                    h,
                    w,
                    layer.inputs,
                    layer.stride,
                    &layer.depthwise,
                    &layer.depthwise_bias,
                    &mut self.ping,
                );
                h = nh;
                w = nw;
                pointwise(
                    &self.ping,
                    h * w,
                    layer.inputs,
                    &layer.pointwise,
                    &layer.pointwise_bias,
                    layer.outputs,
                    &mut self.pong,
                );
            }
            // Note: depthwise + pointwise does 2 swaps so output stays in the same buffer
            let _ = &mut use_ping;
        }

        let final_buf = if use_ping { &self.ping } else { &self.pong };
        let pixels = h * w;
        self.embedding.fill(0.0);
        for p in 0..pixels {
            let row = &final_buf[p * EMBEDDING..(p + 1) * EMBEDDING];
            for c in 0..EMBEDDING {
                self.embedding[c] += row[c];
            }
        }
        let inv_pixels = 1.0 / pixels as f32;
        for c in 0..EMBEDDING {
            self.embedding[c] *= inv_pixels;
        }

        let mut scores = self.logits_bias.clone();
        for i in 0..EMBEDDING {
            let e = self.embedding[i];
            if e == 0.0 {
                continue;
            }
            let row = &self.logits[i * CLASS_COUNT..(i + 1) * CLASS_COUNT];
            for (s, &w_val) in scores.iter_mut().zip(row.iter()) {
                *s += e * w_val;
            }
        }
        for s in &mut scores {
            *s = 1.0 / (1.0 + (-*s).exp());
        }
        scores
    }
}

#[inline]
fn same_pad(size: usize, stride: usize) -> (usize, isize) {
    let output = (size + stride - 1) / stride;
    let pad = ((output - 1) * stride + 3).saturating_sub(size) / 2;
    (output, pad as isize)
}

fn conv1(
    input: &[f32],
    h: usize,
    w: usize,
    kernel: &[f32],
    bias: &[f32],
    output: &mut [f32],
) -> (usize, usize) {
    let c = bias.len();
    let (oh, top) = same_pad(h, 2);
    let (ow, left) = same_pad(w, 2);
    for y in 0..oh {
        let y0 = (y * 2) as isize - top;
        let ky_start = (-y0).max(0) as usize;
        let ky_end = (h as isize - y0).min(3).max(0) as usize;
        for x in 0..ow {
            let x0 = (x * 2) as isize - left;
            let kx_start = (-x0).max(0) as usize;
            let kx_end = (w as isize - x0).min(3).max(0) as usize;
            let out_row = &mut output[(y * ow + x) * c..(y * ow + x + 1) * c];
            out_row.copy_from_slice(bias);
            for ky in ky_start..ky_end {
                let iy = (y0 + ky as isize) as usize;
                for kx in kx_start..kx_end {
                    let ix = (x0 + kx as isize) as usize;
                    let v = input[iy * w + ix];
                    let k_row = &kernel[(ky * 3 + kx) * c..(ky * 3 + kx + 1) * c];
                    for ch in 0..c {
                        out_row[ch] += v * k_row[ch];
                    }
                }
            }
            for val in out_row.iter_mut() {
                if *val < 0.0 {
                    *val = 0.0;
                }
            }
        }
    }
    (oh, ow)
}

fn depthwise(
    input: &[f32],
    h: usize,
    w: usize,
    c: usize,
    stride: usize,
    kernel: &[f32],
    bias: &[f32],
    output: &mut [f32],
) -> (usize, usize) {
    let (oh, top) = same_pad(h, stride);
    let (ow, left) = same_pad(w, stride);
    for y in 0..oh {
        let y0 = (y * stride) as isize - top;
        let ky_start = (-y0).max(0) as usize;
        let ky_end = (h as isize - y0).min(3).max(0) as usize;
        for x in 0..ow {
            let x0 = (x * stride) as isize - left;
            let kx_start = (-x0).max(0) as usize;
            let kx_end = (w as isize - x0).min(3).max(0) as usize;
            let out_row = &mut output[(y * ow + x) * c..(y * ow + x + 1) * c];
            out_row.copy_from_slice(bias);
            for ky in ky_start..ky_end {
                let iy = (y0 + ky as isize) as usize;
                for kx in kx_start..kx_end {
                    let ix = (x0 + kx as isize) as usize;
                    let in_row = &input[(iy * w + ix) * c..(iy * w + ix + 1) * c];
                    let k_row = &kernel[(ky * 3 + kx) * c..(ky * 3 + kx + 1) * c];
                    for ch in 0..c {
                        out_row[ch] += in_row[ch] * k_row[ch];
                    }
                }
            }
            for val in out_row.iter_mut() {
                if *val < 0.0 {
                    *val = 0.0;
                }
            }
        }
    }
    (oh, ow)
}

/// 1x1 convolution + bias + ReLU, tiled 4 pixels x 32 channels to maximize SIMD/register reuse.
fn pointwise(
    input: &[f32],
    pixels: usize,
    cin: usize,
    kernel: &[f32],
    bias: &[f32],
    cout: usize,
    output: &mut [f32],
) {
    const TILE: usize = 32;
    let mut p = 0;
    while p + 4 <= pixels {
        let r0 = &input[p * cin..(p + 1) * cin];
        let r1 = &input[(p + 1) * cin..(p + 2) * cin];
        let r2 = &input[(p + 2) * cin..(p + 3) * cin];
        let r3 = &input[(p + 3) * cin..(p + 4) * cin];

        let mut co = 0;
        while co + TILE <= cout {
            let mut a0 = [0.0f32; TILE];
            let mut a1 = [0.0f32; TILE];
            let mut a2 = [0.0f32; TILE];
            let mut a3 = [0.0f32; TILE];
            let b_slice = &bias[co..co + TILE];
            a0.copy_from_slice(b_slice);
            a1.copy_from_slice(b_slice);
            a2.copy_from_slice(b_slice);
            a3.copy_from_slice(b_slice);

            for ci in 0..cin {
                let v0 = r0[ci];
                let v1 = r1[ci];
                let v2 = r2[ci];
                let v3 = r3[ci];
                let w_slice = &kernel[ci * cout + co..ci * cout + co + TILE];
                for t in 0..TILE {
                    let wt = w_slice[t];
                    a0[t] += v0 * wt;
                    a1[t] += v1 * wt;
                    a2[t] += v2 * wt;
                    a3[t] += v3 * wt;
                }
            }
            for t in 0..TILE {
                if a0[t] < 0.0 { a0[t] = 0.0; }
                if a1[t] < 0.0 { a1[t] = 0.0; }
                if a2[t] < 0.0 { a2[t] = 0.0; }
                if a3[t] < 0.0 { a3[t] = 0.0; }
            }
            output[p * cout + co..p * cout + co + TILE].copy_from_slice(&a0);
            output[(p + 1) * cout + co..(p + 1) * cout + co + TILE].copy_from_slice(&a1);
            output[(p + 2) * cout + co..(p + 2) * cout + co + TILE].copy_from_slice(&a2);
            output[(p + 3) * cout + co..(p + 3) * cout + co + TILE].copy_from_slice(&a3);
            co += TILE;
        }
        p += 4;
    }

    while p < pixels {
        let r = &input[p * cin..(p + 1) * cin];
        let out_row = &mut output[p * cout..(p + 1) * cout];
        out_row.copy_from_slice(bias);
        for ci in 0..cin {
            let v = r[ci];
            if v == 0.0 {
                continue;
            }
            let w_row = &kernel[ci * cout..(ci + 1) * cout];
            for co in 0..cout {
                out_row[co] += v * w_row[co];
            }
        }
        for val in out_row.iter_mut() {
            if *val < 0.0 {
                *val = 0.0;
            }
        }
        p += 1;
    }
}

#[inline]
fn f16_to_f32(bits: u16) -> f32 {
    let sign = ((bits >> 15) as u32) << 31;
    let exp = ((bits >> 10) & 0x1F) as u32;
    let mant = (bits & 0x3FF) as u32;
    if exp == 0 {
        if mant == 0 {
            f32::from_bits(sign)
        } else {
            let v = (mant as f32) * (1.0 / 16_777_216.0); // 2^-24
            if sign != 0 { -v } else { v }
        }
    } else if exp == 31 {
        let f_mant = mant << 13;
        f32::from_bits(sign | (0xFF << 23) | f_mant)
    } else {
        let f_exp = (exp + 112) << 23;
        let f_mant = mant << 13;
        f32::from_bits(sign | f_exp | f_mant)
    }
}

fn read_tensors(data: &[u8]) -> io::Result<HashMap<String, (Vec<usize>, Vec<f32>)>> {
    let mut pos = 0usize;
    let take = |pos: &mut usize, n: usize| -> io::Result<&[u8]> {
        if *pos + n > data.len() {
            return Err(io::Error::new(ErrorKind::UnexpectedEof, "Truncated yamnet.bin"));
        }
        let slice = &data[*pos..*pos + n];
        *pos += n;
        Ok(slice)
    };
    let read_u8 = |pos: &mut usize| -> io::Result<u8> { Ok(take(pos, 1)?[0]) };
    let read_u32 = |pos: &mut usize| -> io::Result<u32> {
        let b = take(pos, 4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    };

    if take(&mut pos, 8)? != b"NTYAMNET" || read_u32(&mut pos)? != 1 {
        return Err(io::Error::new(ErrorKind::InvalidData, "Not a NavTune YAMNet weights file"));
    }
    let count = read_u32(&mut pos)? as usize;
    let mut map = HashMap::with_capacity(count);
    for _ in 0..count {
        let name_len = read_u8(&mut pos)? as usize;
        let name = String::from_utf8(take(&mut pos, name_len)?.to_vec())
            .map_err(|e| io::Error::new(ErrorKind::InvalidData, e))?;
        let dtype = read_u8(&mut pos)?;
        let rank = read_u8(&mut pos)? as usize;
        let mut shape = Vec::with_capacity(rank);
        let mut size = 1usize;
        for _ in 0..rank {
            let d = read_u32(&mut pos)? as usize;
            shape.push(d);
            size = size.checked_mul(d).ok_or_else(|| io::Error::new(ErrorKind::InvalidData, "Overflow"))?;
        }
        let mut values = Vec::with_capacity(size);
        match dtype {
            1 => {
                let raw = take(&mut pos, size * 2)?;
                for chunk in raw.chunks_exact(2) {
                    values.push(f16_to_f32(u16::from_le_bytes([chunk[0], chunk[1]])));
                }
            }
            2 => {
                let raw = take(&mut pos, size * 4)?;
                for chunk in raw.chunks_exact(4) {
                    values.push(f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]));
                }
            }
            other => {
                return Err(io::Error::new(
                    ErrorKind::InvalidData,
                    format!("Unknown tensor type {other} for {name}"),
                ));
            }
        }
        map.insert(name, (shape, values));
    }
    Ok(map)
}

fn read_class_names(csv: &str) -> io::Result<Vec<String>> {
    let mut names = Vec::with_capacity(CLASS_COUNT);
    for line in csv.lines().skip(1) {
        if line.is_empty() {
            continue;
        }
        let mut fields = Vec::with_capacity(3);
        let mut field = String::new();
        let mut quoted = false;
        let chars: Vec<char> = line.chars().collect();
        let mut i = 0;
        while i < chars.len() {
            let ch = chars[i];
            if quoted && ch == '"' && i + 1 < chars.len() && chars[i + 1] == '"' {
                field.push('"');
                i += 2;
                continue;
            } else if ch == '"' {
                quoted = !quoted;
            } else if ch == ',' && !quoted {
                fields.push(std::mem::take(&mut field));
            } else {
                field.push(ch);
            }
            i += 1;
        }
        fields.push(field);
        if fields.len() != 3 {
            return Err(io::Error::new(ErrorKind::InvalidData, format!("Bad class map line: {line}")));
        }
        names.push(fields.remove(2));
    }
    if names.len() != CLASS_COUNT {
        return Err(io::Error::new(
            ErrorKind::InvalidData,
            format!("Class map has {} classes, expected {CLASS_COUNT}", names.len()),
        ));
    }
    Ok(names)
}
