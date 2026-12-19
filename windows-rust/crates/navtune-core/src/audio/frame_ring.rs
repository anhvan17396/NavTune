/// Interleaved float FIFO between the capture side and the render side of the engine.
pub struct FrameRing {
    buffer: Vec<f32>,
    capacity: usize,
    mask: usize,
    channels: usize,
    write_index: usize,
    read_index: usize,
    prebuffering: bool,
    underruns: u64,
    dropped_frames: u64,
}

impl FrameRing {
    pub fn new(minimum_frames: usize, channels: usize) -> Self {
        let capacity = minimum_frames.max(64).next_power_of_two();
        Self {
            buffer: vec![0.0; capacity * channels],
            capacity,
            mask: capacity - 1,
            channels,
            write_index: 0,
            read_index: 0,
            prebuffering: true,
            underruns: 0,
            dropped_frames: 0,
        }
    }

    pub fn channels(&self) -> usize {
        self.channels
    }

    pub fn capacity(&self) -> usize {
        self.capacity
    }

    pub fn count(&self) -> usize {
        self.write_index.wrapping_sub(self.read_index)
    }

    pub fn is_prebuffering(&self) -> bool {
        self.prebuffering
    }

    pub fn underruns(&self) -> u64 {
        self.underruns
    }

    pub fn dropped_frames(&self) -> u64 {
        self.dropped_frames
    }

    pub fn clear(&mut self) {
        self.read_index = self.write_index;
        self.prebuffering = true;
    }

    /// Appends `frames` interleaved frames; if the ring is full the oldest frames are dropped.
    pub fn write(&mut self, mut source: &[f32], mut frames: usize) {
        if frames == 0 {
            return;
        }
        if frames > self.capacity {
            let skip = frames - self.capacity;
            source = &source[skip * self.channels..];
            self.dropped_frames += skip as u64;
            frames = self.capacity;
        }
        let overflow = (self.count() + frames).saturating_sub(self.capacity);
        if overflow > 0 {
            self.read_index = self.read_index.wrapping_add(overflow);
            self.dropped_frames += overflow as u64;
        }
        let start = self.write_index & self.mask;
        let first = frames.min(self.capacity - start);
        let ch = self.channels;
        self.buffer[start * ch..(start + first) * ch].copy_from_slice(&source[..first * ch]);
        if frames > first {
            let rem = frames - first;
            self.buffer[..rem * ch].copy_from_slice(&source[first * ch..frames * ch]);
        }
        self.write_index = self.write_index.wrapping_add(frames);
    }

    /// Copies up to `frames` frames into `destination` and zero-fills the rest.
    pub fn read(&mut self, destination: &mut [f32], frames: usize, prebuffer_frames: usize) -> usize {
        let ch = self.channels;
        if self.prebuffering {
            if self.count() < prebuffer_frames.max(1) {
                destination[..frames * ch].fill(0.0);
                return 0;
            }
            self.prebuffering = false;
        }
        let n = frames.min(self.count());
        let start = self.read_index & self.mask;
        let first = n.min(self.capacity - start);
        destination[..first * ch].copy_from_slice(&self.buffer[start * ch..(start + first) * ch]);
        if n > first {
            let rem = n - first;
            destination[first * ch..n * ch].copy_from_slice(&self.buffer[..rem * ch]);
        }
        self.read_index = self.read_index.wrapping_add(n);
        if n < frames {
            destination[n * ch..frames * ch].fill(0.0);
            self.prebuffering = true;
            self.underruns += 1;
        }
        n
    }

    pub fn skip(&mut self, frames: usize) {
        let n = frames.min(self.count());
        self.read_index = self.read_index.wrapping_add(n);
        self.dropped_frames += n as u64;
    }
}

/// PI controller keeping the ring at its target fill across differing audio clocks.
pub struct DriftController {
    sample_rate: f64,
    target_frames: f64,
    average: f64,
    integral: f64,
    initialized: bool,
    correction: f64,
}

impl DriftController {
    const KP: f64 = 0.1;
    const KI: f64 = 0.0025;
    const MAX_CORRECTION: f64 = 0.005;

    pub fn new(sample_rate: f64, target_frames: f64) -> Self {
        Self {
            sample_rate,
            target_frames,
            average: 0.0,
            integral: 0.0,
            initialized: false,
            correction: 0.0,
        }
    }

    pub fn target_frames(&self) -> f64 {
        self.target_frames
    }

    pub fn correction(&self) -> f64 {
        self.correction
    }

    pub fn average_fill(&self) -> f64 {
        self.average
    }

    pub fn update(&mut self, queued_frames: f64, seconds: f64, since_last_packet: f64) -> f64 {
        let fill = queued_frames + since_last_packet.clamp(0.0, 0.02) * self.sample_rate;
        if !self.initialized {
            self.average = fill;
            self.initialized = true;
        }
        self.average += (fill - self.average) * (seconds / 1.5).min(1.0);
        let error = (self.average - self.target_frames) / self.sample_rate;
        self.integral = (self.integral + error * seconds).clamp(-2.0, 2.0);
        self.correction = (Self::KP * error + Self::KI * self.integral)
            .clamp(-Self::MAX_CORRECTION, Self::MAX_CORRECTION);
        self.correction
    }

    pub fn restart(&mut self) {
        self.initialized = false;
    }
}
