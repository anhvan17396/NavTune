//! One processing chain: a process tap (which silences the original audio while it is read), the DSP,
//! and a private aggregate device that plays the result on the output device.
//! Several chains can play to the same device; macOS mixes them.

use std::cell::UnsafeCell;
use std::ptr::{self, NonNull, addr_of, addr_of_mut};
use std::slice;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use block2::RcBlock;
use objc2::AllocAnyThread;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_core_audio::{
    AudioConvertHostTimeToNanos, AudioDeviceCreateIOProcIDWithBlock, AudioDeviceDestroyIOProcID, AudioDeviceIOProcID,
    AudioDeviceStart, AudioDeviceStop, AudioHardwareCreateAggregateDevice, AudioHardwareCreateProcessTap,
    AudioHardwareDestroyAggregateDevice, AudioHardwareDestroyProcessTap, AudioObjectID, CATapDescription,
    CATapMuteBehavior, kAudioAggregateDeviceIsPrivateKey, kAudioAggregateDeviceIsStackedKey,
    kAudioAggregateDeviceMainSubDeviceKey, kAudioAggregateDeviceNameKey, kAudioAggregateDeviceSubDeviceListKey,
    kAudioAggregateDeviceTapAutoStartKey, kAudioAggregateDeviceTapListKey, kAudioAggregateDeviceUIDKey,
    kAudioDevicePropertyBufferFrameSize, kAudioDevicePropertyLatency, kAudioObjectPropertyScopeOutput,
    kAudioSubDeviceUIDKey, kAudioSubTapDriftCompensationKey, kAudioSubTapUIDKey,
};
use objc2_core_audio_types::{AudioBuffer, AudioBufferList, AudioTimeStamp, AudioTimeStampFlags};
use objc2_core_foundation::CFDictionary;
use objc2_foundation::{NSArray, NSDictionary, NSNumber, NSString, NSUUID};
use uuid::Uuid;

use crate::audio::devices::{AudioDevice, nominal_sample_rate};
use crate::audio::hal::{self, AudioError, GLOBAL, ObjectId, UNKNOWN, check, set_tap_description};
use crate::audio::processes::own_process;
use crate::audio::processor::AudioProcessor;

/// Every aggregate device NavTune creates has a UID starting with this.
pub const AGGREGATE_PREFIX: &str = "vn.navtools.navtune.aggregate";

/// Samples the interleaved scratch buffer holds: 8192 stereo frames, twice the largest IO buffer macOS uses.
const SCRATCH_SAMPLES: usize = 16384;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TapSource {
    /// Every process except these (and NavTune itself).
    AllExcept(Vec<ObjectId>),
    /// Only these processes.
    Only(Vec<ObjectId>),
}

pub struct TapChain {
    processor: Arc<AudioProcessor>,
    /// Host ticks from capturing to playing, measured in the last IO cycle.
    host_latency: Arc<AtomicU64>,
    tap: ObjectId,
    aggregate: ObjectId,
    io_proc: AudioDeviceIOProcID,
    tap_uuid: Retained<NSUUID>,
    source: Option<TapSource>,
    playing: bool,
}

impl Default for TapChain {
    fn default() -> Self {
        Self::new()
    }
}

impl TapChain {
    pub fn new() -> Self {
        Self {
            processor: Arc::new(AudioProcessor::new()),
            host_latency: Arc::default(),
            tap: UNKNOWN,
            aggregate: UNKNOWN,
            io_proc: None,
            tap_uuid: NSUUID::new(),
            source: None,
            playing: false,
        }
    }

    pub fn processor(&self) -> &Arc<AudioProcessor> {
        &self.processor
    }

    pub fn source(&self) -> Option<&TapSource> {
        self.source.as_ref()
    }

    /// True once the tap and device exist, whether playing or paused.
    pub fn is_running(&self) -> bool {
        self.io_proc.is_some()
    }

    /// Time from an app playing a sample to it leaving the aggregate device, as measured in the last IO cycle.
    pub fn latency_ms(&self) -> Option<f64> {
        let ticks = self.host_latency.load(Ordering::Relaxed);
        if ticks == 0 {
            return None;
        }
        // SAFETY: pure arithmetic.
        let buffered = unsafe { AudioConvertHostTimeToNanos(ticks) } as f64 / 1e6;
        let rate = self.processor.sample_rate();
        let hardware: u32 =
            hal::read(self.aggregate, kAudioDevicePropertyLatency, kAudioObjectPropertyScopeOutput).unwrap_or(0);
        Some(buffered + hardware as f64 * 1000.0 / rate.max(1.0))
    }

    pub fn start(
        &mut self,
        source: TapSource,
        output: &AudioDevice,
        buffer_frames: Option<u32>,
        playing: bool,
    ) -> Result<(), AudioError> {
        self.stop();
        let result = self.start_unchecked(source, output, buffer_frames, playing);
        if result.is_err() {
            self.stop();
        }
        result
    }

    fn start_unchecked(
        &mut self,
        source: TapSource,
        output: &AudioDevice,
        buffer_frames: Option<u32>,
        playing: bool,
    ) -> Result<(), AudioError> {
        self.tap_uuid = NSUUID::new();
        let description = self.describe(&source);
        // SAFETY: valid description and out pointer.
        check(
            unsafe { AudioHardwareCreateProcessTap(Some(&description), &mut self.tap) },
            ("Tạo bộ bắt âm thanh hệ thống", "Creating the system audio tap"),
        )?;
        self.source = Some(source);
        let tap = dictionary(&[
            (kAudioSubTapUIDKey, &self.tap_uuid.UUIDString()),
            (kAudioSubTapDriftCompensationKey, &NSNumber::new_bool(true)),
        ]);
        self.create_device(output, &[tap])?;
        self.create_io(buffer_frames)?;
        if playing { self.resume() } else { Ok(()) }
    }

    fn create_device(
        &mut self,
        output: &AudioDevice,
        taps: &[Retained<NSDictionary<NSString, AnyObject>>],
    ) -> Result<(), AudioError> {
        let device_uid = NSString::from_str(&output.id);
        let sub_device = dictionary(&[(kAudioSubDeviceUIDKey, &device_uid)]);
        let aggregate = dictionary(&[
            (kAudioAggregateDeviceNameKey, &NSString::from_str("NavTune")),
            (kAudioAggregateDeviceUIDKey, &aggregate_uid("")),
            (kAudioAggregateDeviceMainSubDeviceKey, &device_uid),
            (kAudioAggregateDeviceIsPrivateKey, &NSNumber::new_bool(true)),
            (kAudioAggregateDeviceIsStackedKey, &NSNumber::new_bool(false)),
            (kAudioAggregateDeviceTapAutoStartKey, &NSNumber::new_bool(true)),
            (kAudioAggregateDeviceSubDeviceListKey, &NSArray::from_retained_slice(&[sub_device])),
            (kAudioAggregateDeviceTapListKey, &NSArray::from_retained_slice(taps)),
        ]);
        create_aggregate(&aggregate, &mut self.aggregate, (
            "Tạo thiết bị âm thanh trung gian",
            "Creating the aggregate device",
        ))
    }

    fn create_io(&mut self, buffer_frames: Option<u32>) -> Result<(), AudioError> {
        if let Some(frames) = buffer_frames {
            // Best effort: devices clamp or refuse sizes they can't do and keep their own.
            hal::write(self.aggregate, kAudioDevicePropertyBufferFrameSize, GLOBAL, frames);
        }
        let rate = nominal_sample_rate(self.aggregate);
        self.processor.prepare(if rate > 0.0 { rate } else { 48000.0 });
        self.host_latency.store(0, Ordering::Relaxed);

        let renderer = Renderer::new(self.processor.clone());
        let host_latency = self.host_latency.clone();
        let block = RcBlock::new(
            move |_now, input, captured: NonNull<AudioTimeStamp>, output, played: NonNull<AudioTimeStamp>| {
                // SAFETY: the HAL's pointers are valid for the call, and it never runs a block concurrently with itself.
                unsafe {
                    if let Some(ticks) = ticks_between(captured.as_ref(), played.as_ref()) {
                        host_latency.store(ticks, Ordering::Relaxed);
                    }
                    renderer.render(input, output);
                }
            },
        );
        // No dispatch queue: the HAL calls the block directly on its real-time thread. It keeps its own reference
        // until it is done with the block, so the renderer can't go away under a cycle that is still running.
        // SAFETY: a live device, a valid block and out pointer.
        check(
            unsafe {
                AudioDeviceCreateIOProcIDWithBlock(
                    NonNull::from(&mut self.io_proc),
                    self.aggregate,
                    None,
                    RcBlock::as_ptr(&block),
                )
            },
            ("Khởi tạo xử lý âm thanh", "Setting up audio processing"),
        )
    }

    /// Stops the IO without tearing anything down. While paused the tap isn't read,
    /// so the original audio plays untouched and the output device can go idle.
    pub fn pause(&mut self) {
        if self.playing {
            // SAFETY: a live device and IOProc.
            unsafe { AudioDeviceStop(self.aggregate, self.io_proc) };
            self.playing = false;
        }
    }

    pub fn resume(&mut self) -> Result<(), AudioError> {
        if self.playing || self.io_proc.is_none() {
            return Ok(());
        }
        // SAFETY: a live device and IOProc.
        check(
            unsafe { AudioDeviceStart(self.aggregate, self.io_proc) },
            ("Bắt đầu phát âm thanh", "Starting playback"),
        )?;
        self.playing = true;
        Ok(())
    }

    /// Changes which processes are tapped without interrupting playback. Returns false if macOS refuses.
    pub fn update_source(&mut self, source: TapSource) -> bool {
        if !self.is_running() {
            return false;
        }
        if self.source.as_ref() == Some(&source) {
            return true;
        }
        let ok = set_tap_description(self.tap, &self.describe(&source)) == 0;
        if ok {
            self.source = Some(source);
        }
        ok
    }

    pub fn stop(&mut self) {
        // SAFETY: each object is destroyed once, in the reverse order of creation.
        unsafe {
            if self.io_proc.is_some() {
                if self.playing {
                    AudioDeviceStop(self.aggregate, self.io_proc);
                }
                AudioDeviceDestroyIOProcID(self.aggregate, self.io_proc);
            }
            if self.aggregate != UNKNOWN {
                AudioHardwareDestroyAggregateDevice(self.aggregate);
            }
            if self.tap != UNKNOWN {
                AudioHardwareDestroyProcessTap(self.tap);
            }
        }
        self.io_proc = None;
        self.playing = false;
        self.aggregate = UNKNOWN;
        self.tap = UNKNOWN;
        self.source = None;
    }

    fn describe(&self, source: &TapSource) -> Retained<CATapDescription> {
        // SAFETY: plain initializers and setters.
        unsafe {
            let description = match source {
                TapSource::AllExcept(excluded) => {
                    // Without this NavTune's own output would be fed back into the tap.
                    let mut ids = excluded.clone();
                    ids.extend(own_process());
                    CATapDescription::initStereoGlobalTapButExcludeProcesses(
                        CATapDescription::alloc(),
                        &object_ids(&ids),
                    )
                }
                TapSource::Only(ids) => {
                    CATapDescription::initStereoMixdownOfProcesses(CATapDescription::alloc(), &object_ids(ids))
                }
            };
            description.setUUID(&self.tap_uuid);
            description.setName(&NSString::from_str("NavTune Tap"));
            description.setPrivate(true);
            // Muted only while NavTune reads the tap, so the original audio comes back if we stop or crash.
            description.setMuteBehavior(CATapMuteBehavior::MutedWhenTapped);
            description
        }
    }
}

impl Drop for TapChain {
    fn drop(&mut self) {
        self.stop();
    }
}

// MARK: - Shared with the mute tap

pub(crate) fn object_ids(ids: &[ObjectId]) -> Retained<NSArray<NSNumber>> {
    NSArray::from_retained_slice(&ids.iter().map(|&id| NSNumber::new_u32(id)).collect::<Vec<_>>())
}

pub(crate) fn aggregate_uid(kind: &str) -> Retained<NSString> {
    NSString::from_str(&format!("{AGGREGATE_PREFIX}{kind}.{}", Uuid::new_v4()))
}

pub(crate) fn dictionary(entries: &[(&std::ffi::CStr, &AnyObject)]) -> Retained<NSDictionary<NSString, AnyObject>> {
    let keys: Vec<Retained<NSString>> =
        entries.iter().map(|(key, _)| NSString::from_str(&key.to_string_lossy())).collect();
    let keys: Vec<&NSString> = keys.iter().map(|k| &**k).collect();
    let values: Vec<&AnyObject> = entries.iter().map(|(_, value)| *value).collect();
    NSDictionary::from_slices(&keys, &values)
}

pub(crate) fn create_aggregate(
    description: &NSDictionary<NSString, AnyObject>,
    out: &mut AudioObjectID,
    action: (&'static str, &'static str),
) -> Result<(), AudioError> {
    // SAFETY: NSDictionary and CFDictionary are toll-free bridged.
    let description = unsafe { &*ptr::from_ref(description).cast::<CFDictionary>() };
    check(unsafe { AudioHardwareCreateAggregateDevice(description, NonNull::from(out)) }, action)
}

// MARK: - Audio thread

/// What the IO block works with.
struct Renderer {
    processor: Arc<AudioProcessor>,
    /// Interleaved output of the processor. Touched only by the IO thread.
    mixed: UnsafeCell<Box<[f32]>>,
}

impl Renderer {
    fn new(processor: Arc<AudioProcessor>) -> Self {
        Self { processor, mixed: UnsafeCell::new(vec![0.0; SCRATCH_SAMPLES].into_boxed_slice()) }
    }

    /// Runs on the HAL's real-time thread: no allocation, no logging, no lock that anyone else holds for long.
    ///
    /// # Safety
    /// Both lists must be valid, and calls must not overlap.
    unsafe fn render(&self, input: NonNull<AudioBufferList>, output: NonNull<AudioBufferList>) {
        // SAFETY: as promised by the caller.
        let (captured, outputs, mixed) = unsafe {
            let list = output.as_ptr();
            let buffers = addr_of_mut!((*list).mBuffers).cast::<AudioBuffer>();
            let outputs = slice::from_raw_parts_mut(buffers, (*list).mNumberBuffers as usize);
            (last_input(input), outputs, &mut *self.mixed.get())
        };
        // Until the tap delivers, play silence. The cycle still counts: audio is flowing.
        let (samples, channels) = captured.map_or((None, 2), |(samples, channels)| (Some(samples), channels));
        let available = samples.map_or_else(|| frames_of(outputs), |samples| samples.len() / channels);
        let frames = available.min(mixed.len() / channels);
        let mixed = &mut mixed[..frames * channels];
        self.processor.process(samples.map(|samples| &samples[..mixed.len()]), mixed, frames, channels);

        let total: usize = outputs.iter().map(|b| b.mNumberChannels as usize).sum();
        let mut first = 0;
        for buffer in outputs {
            let stride = buffer.mNumberChannels as usize;
            // SAFETY: as promised by the caller.
            if let Some(data) = unsafe { samples_mut(buffer) } {
                write_output(mixed, channels, data, stride, first, total);
            }
            first += stride;
        }
    }
}

fn ticks_between(captured: &AudioTimeStamp, played: &AudioTimeStamp) -> Option<u64> {
    let valid = |time: &AudioTimeStamp| time.mFlags.contains(AudioTimeStampFlags::HostTimeValid);
    (valid(captured) && valid(played)).then(|| played.mHostTime.saturating_sub(captured.mHostTime))
}

fn frames_of(buffers: &[AudioBuffer]) -> usize {
    let frames = |b: &AudioBuffer| b.mDataByteSize as usize / size_of::<f32>() / b.mNumberChannels as usize;
    buffers.iter().filter(|b| b.mNumberChannels > 0).map(frames).max().unwrap_or(0)
}

/// Tap streams come after any hardware input streams of the aggregate device.
unsafe fn last_input<'a>(list: NonNull<AudioBufferList>) -> Option<(&'a [f32], usize)> {
    // SAFETY: the list holds `mNumberBuffers` buffers laid out one after another.
    unsafe {
        let list = list.as_ptr();
        let count = (*list).mNumberBuffers as usize;
        let buffer = &*addr_of!((*list).mBuffers).cast::<AudioBuffer>().add(count.checked_sub(1)?);
        let channels = buffer.mNumberChannels as usize;
        let samples = buffer.mDataByteSize as usize / size_of::<f32>();
        if buffer.mData.is_null() || channels == 0 || samples < channels {
            return None;
        }
        Some((slice::from_raw_parts(buffer.mData.cast(), samples), channels))
    }
}

unsafe fn samples_mut(buffer: &mut AudioBuffer) -> Option<&mut [f32]> {
    if buffer.mData.is_null() || buffer.mNumberChannels == 0 {
        return None;
    }
    let samples = buffer.mDataByteSize as usize / size_of::<f32>();
    // SAFETY: `mData` holds `mDataByteSize` bytes of 32-bit float samples.
    Some(unsafe { slice::from_raw_parts_mut(buffer.mData.cast(), samples) })
}

/// Copies interleaved `mixed` into one output buffer whose channels start at `first` out of `total` on the device.
/// A mono device gets a mix of all channels; channels the source doesn't have, and frames beyond it, are silent.
fn write_output(mixed: &[f32], channels: usize, dst: &mut [f32], stride: usize, first: usize, total: usize) {
    let frames = mixed.len() / channels;
    let mut target = dst.chunks_exact_mut(stride);
    if total == 1 && channels > 1 {
        let scale = 1.0 / channels as f32;
        for (out, frame) in target.by_ref().zip(mixed.chunks_exact(channels)) {
            out[0] = frame.iter().sum::<f32>() * scale;
        }
    } else {
        for (out, frame) in target.by_ref().zip(mixed.chunks_exact(channels)) {
            for (c, sample) in out.iter_mut().enumerate() {
                *sample = frame.get(first + c).copied().unwrap_or(0.0);
            }
        }
    }
    let written = (frames * stride).min(dst.len());
    dst[written..].fill(0.0);
}

#[cfg(test)]
mod tests {
    use super::*;

    const STEREO: [f32; 6] = [0.1, 0.2, 0.3, 0.4, 0.5, 0.6];

    #[test]
    fn stereo_device_gets_both_channels() {
        let mut out = [9.0; 6];
        write_output(&STEREO, 2, &mut out, 2, 0, 2);
        assert_eq!(out, STEREO);
    }

    #[test]
    fn mono_device_gets_a_mix_instead_of_only_the_left_channel() {
        let mut out = [9.0; 3];
        write_output(&STEREO, 2, &mut out, 1, 0, 1);
        for (got, want) in out.iter().zip([0.15, 0.35, 0.55]) {
            assert!((got - want).abs() < 1e-6);
        }
    }

    #[test]
    fn separate_buffers_per_channel_get_their_own_channel() {
        let (mut left, mut right) = ([9.0; 3], [9.0; 3]);
        write_output(&STEREO, 2, &mut left, 1, 0, 2);
        write_output(&STEREO, 2, &mut right, 1, 1, 2);
        assert_eq!(left, [0.1, 0.3, 0.5]);
        assert_eq!(right, [0.2, 0.4, 0.6]);
    }

    #[test]
    fn extra_channels_and_frames_are_silent() {
        let mut out = [9.0; 16];
        write_output(&STEREO, 2, &mut out, 4, 0, 4);
        assert_eq!(out[..12], [0.1, 0.2, 0.0, 0.0, 0.3, 0.4, 0.0, 0.0, 0.5, 0.6, 0.0, 0.0]);
        assert_eq!(out[12..], [0.0; 4]);
    }

    /// Laid out like an `AudioBufferList` with N buffers.
    #[repr(C)]
    struct List<const N: usize> {
        count: u32,
        buffers: [AudioBuffer; N],
    }

    impl<const N: usize> List<N> {
        /// One buffer for each pair of channel count and samples. No samples: a stream that is switched off.
        fn new(streams: [(u32, usize, Option<&mut [f32]>); N]) -> Self {
            let buffers = streams.map(|(channels, samples, data)| AudioBuffer {
                mNumberChannels: channels,
                mDataByteSize: (samples * size_of::<f32>()) as u32,
                mData: data.map_or(ptr::null_mut(), |data| data.as_mut_ptr().cast()),
            });
            Self { count: N as u32, buffers }
        }

        fn pointer(&mut self) -> NonNull<AudioBufferList> {
            NonNull::from(self).cast()
        }
    }

    fn renderer() -> Renderer {
        let processor = AudioProcessor::new();
        processor.prepare(48000.0);
        Renderer::new(Arc::new(processor))
    }

    #[test]
    fn the_tap_is_played_and_a_microphone_before_it_is_not() {
        let renderer = renderer();
        let (mut microphone, mut tap, mut out) = ([0.7; 3], STEREO, [9.0; 6]);
        let mut input = List::new([(1, 3, Some(&mut microphone[..])), (2, 6, Some(&mut tap[..]))]);
        let mut output = List::new([(2, 6, Some(&mut out[..]))]);
        unsafe { renderer.render(input.pointer(), output.pointer()) };
        assert_eq!(out, STEREO);
        assert_eq!(renderer.processor.callback_count(), 1);
    }

    #[test]
    fn a_device_with_one_stream_per_channel_plays_both() {
        let renderer = renderer();
        let (mut tap, mut left, mut right) = (STEREO, [9.0; 3], [9.0; 3]);
        let mut input = List::new([(2, 6, Some(&mut tap[..]))]);
        let mut output = List::new([(1, 3, Some(&mut left[..])), (1, 3, Some(&mut right[..]))]);
        unsafe { renderer.render(input.pointer(), output.pointer()) };
        assert_eq!((left, right), ([0.1, 0.3, 0.5], [0.2, 0.4, 0.6]));
    }

    #[test]
    fn silence_plays_and_counts_until_the_tap_delivers() {
        let renderer = renderer();
        let mut out = [9.0; 6];
        let mut output = List::new([(2, 6, Some(&mut out[..]))]);
        unsafe { renderer.render(List::new([]).pointer(), output.pointer()) };
        assert_eq!(out, [0.0; 6]);

        out = [9.0; 6];
        unsafe { renderer.render(List::new([(2, 6, None)]).pointer(), output.pointer()) };
        assert_eq!(out, [0.0; 6]);
        assert_eq!(renderer.processor.callback_count(), 2, "or the engine would restart as if audio had stopped");
    }

    /// Everything but the tap, which needs the user's permission, on real hardware: the aggregate device, the block on
    /// the HAL's thread, pausing, and taking it all down. Without a tap it plays silence.
    /// `NAVTUNE_TEST_DEVICE=<uid> cargo test -p navtune-core --lib -- --ignored`
    #[test]
    #[ignore = "opens a real output device"]
    fn a_real_device_plays_silence() {
        let uid = std::env::var("NAVTUNE_TEST_DEVICE").expect("the UID of an output device");
        let device = crate::audio::devices::output_devices().into_iter().find(|d| d.id == uid).expect("that device");
        let wait = |ms| std::thread::sleep(std::time::Duration::from_millis(ms));

        for frames in [Some(256), None, Some(1024)] {
            let mut chain = TapChain::new();
            chain.create_device(&device, &[]).unwrap();
            chain.create_io(frames).unwrap();
            chain.resume().unwrap();
            wait(400);
            let played = chain.processor.callback_count();
            let actual: Option<u32> = hal::read(chain.aggregate, kAudioDevicePropertyBufferFrameSize, GLOBAL);
            println!("{frames:?} → {actual:?} frames, {played} cycles, {} Hz", chain.processor.sample_rate());
            assert!(played > 5, "audio flows");
            assert!(frames.is_none() || frames == actual);

            chain.pause();
            let paused = chain.processor.callback_count();
            wait(150);
            assert_eq!(chain.processor.callback_count(), paused, "nothing runs in standby");
            chain.resume().unwrap();
            wait(200);
            assert!(chain.processor.callback_count() > paused, "and it comes back");
        }
        // Take running chains down at different moments of a cycle.
        for round in 0..20 {
            let mut chain = TapChain::new();
            chain.create_device(&device, &[]).unwrap();
            chain.create_io(Some(256)).unwrap();
            chain.resume().unwrap();
            wait(20 + round);
        }
    }

    #[test]
    fn an_output_stream_that_is_switched_off_is_left_alone() {
        let renderer = renderer();
        let (mut tap, mut out) = (STEREO, [9.0; 6]);
        let mut input = List::new([(2, 6, Some(&mut tap[..]))]);
        let mut output = List::new([(2, 6, None), (2, 6, Some(&mut out[..]))]);
        unsafe { renderer.render(input.pointer(), output.pointer()) };
        assert_eq!(out, [0.0; 6], "channels 3 and 4 have nothing to play");
    }
}
