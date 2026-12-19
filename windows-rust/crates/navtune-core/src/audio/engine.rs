use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, AtomicU8, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_FAILED, WAIT_OBJECT_0};
use windows::Win32::Media::Audio::{
    AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM,
    AUDCLNT_STREAMFLAGS_EVENTCALLBACK, AUDCLNT_STREAMFLAGS_LOOPBACK, AUDCLNT_STREAMFLAGS_RATEADJUST,
    AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, IAudioCaptureClient, IAudioClient,
    IAudioClockAdjustment, IAudioRenderClient,
};
use windows::Win32::System::Com::{CoTaskMemFree, CLSCTX_ALL};
use windows::Win32::System::Threading::{
    AvRevertMmThreadCharacteristics, AvSetMmThreadCharacteristicsW, CreateEventW, SetEvent,
    WaitForMultipleObjects,
};

use crate::audio::com_audio::{
    ensure_com, to_wide, AudioError, AudioFormat, AUDCLNT_E_DEVICE_INVALIDATED,
    AUDCLNT_S_BUFFER_EMPTY,
};
use crate::audio::devices::AudioDevices;
use crate::audio::frame_ring::{DriftController, FrameRing};
use crate::audio::processor::{AudioProcessor, MAX_CHANNELS};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum LatencyMode {
    Low,
    #[default]
    Balanced,
    Safe,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum EngineState {
    Off = 0,
    Running = 1,
    Standby = 2,
}

impl EngineState {
    fn from_u8(v: u8) -> Self {
        match v {
            1 => EngineState::Running,
            2 => EngineState::Standby,
            _ => EngineState::Off,
        }
    }
}

#[derive(Debug, Clone)]
pub struct EngineEvent {
    pub state: EngineState,
    pub error: Option<String>,
    pub run_id: u64,
}

#[derive(Debug, Clone)]
pub struct EngineInfo {
    pub capture: AudioFormat,
    pub sample_rate: u32,
    pub channels: usize,
    pub clock_adjusted: bool,
    pub latency_ms: f64,
}

pub type EngineCallback = Arc<dyn Fn(EngineEvent) + Send + Sync>;

struct RunHandles {
    stop_event: HANDLE,
    capture_event: HANDLE,
    render_event: HANDLE,
}

unsafe impl Send for RunHandles {}
unsafe impl Sync for RunHandles {}

impl Drop for RunHandles {
    fn drop(&mut self) {
        unsafe {
            if !self.stop_event.is_invalid() {
                let _ = CloseHandle(self.stop_event);
            }
            if !self.capture_event.is_invalid() {
                let _ = CloseHandle(self.capture_event);
            }
            if !self.render_event.is_invalid() {
                let _ = CloseHandle(self.render_event);
            }
        }
    }
}

struct Run {
    id: u64,
    handles: RunHandles,
    started: (Mutex<Option<Result<(), AudioError>>>, Condvar),
    abandoned: AtomicBool,
    state: AtomicU8,
    render_passes: AtomicI64,
    info: Mutex<Option<EngineInfo>>,
    queued_ms_bits: AtomicU64,
    drift_bits: AtomicU64,
    underruns: AtomicU64,
}

impl Run {
    fn new(id: u64) -> Result<Arc<Self>, AudioError> {
        let make_event = || -> Result<HANDLE, AudioError> {
            unsafe { CreateEventW(None, false, false, PCWSTR::null()) }
                .map_err(|e| AudioError::from_win("CreateEventW", e))
        };
        Ok(Arc::new(Self {
            id,
            handles: RunHandles {
                stop_event: make_event()?,
                capture_event: make_event()?,
                render_event: make_event()?,
            },
            started: (Mutex::new(None), Condvar::new()),
            abandoned: AtomicBool::new(false),
            state: AtomicU8::new(EngineState::Off as u8),
            render_passes: AtomicI64::new(0),
            info: Mutex::new(None),
            queued_ms_bits: AtomicU64::new(0),
            drift_bits: AtomicU64::new(0),
            underruns: AtomicU64::new(0),
        }))
    }
}

struct ActiveRun {
    run: Arc<Run>,
    thread: Option<JoinHandle<()>>,
}

pub struct AudioEngine {
    processor: Arc<AudioProcessor>,
    callback: Mutex<Option<EngineCallback>>,
    current: Mutex<Option<ActiveRun>>,
    run_counter: AtomicU64,
}

impl Default for AudioEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl AudioEngine {
    const STANDBY_DELAY: Duration = Duration::from_secs(10);
    const SIGNAL_THRESHOLD: f32 = 1e-4;
    const STALL_TIMEOUT: Duration = Duration::from_secs(2);

    pub fn new() -> Self {
        Self {
            processor: Arc::new(AudioProcessor::new()),
            callback: Mutex::new(None),
            current: Mutex::new(None),
            run_counter: AtomicU64::new(0),
        }
    }

    pub fn processor(&self) -> Arc<AudioProcessor> {
        self.processor.clone()
    }

    pub fn set_state_callback(&self, cb: EngineCallback) {
        *self.callback.lock().unwrap() = Some(cb);
    }

    pub fn run_id(&self) -> u64 {
        self.current
            .lock()
            .unwrap()
            .as_ref()
            .map(|r| r.run.id)
            .unwrap_or(0)
    }

    pub fn state(&self) -> EngineState {
        self.current
            .lock()
            .unwrap()
            .as_ref()
            .map(|r| EngineState::from_u8(r.run.state.load(Ordering::Acquire)))
            .unwrap_or(EngineState::Off)
    }

    pub fn info(&self) -> Option<EngineInfo> {
        self.current
            .lock()
            .unwrap()
            .as_ref()
            .and_then(|r| r.run.info.lock().unwrap().clone())
    }

    pub fn is_active(&self) -> bool {
        self.state() != EngineState::Off
    }

    pub fn is_processing(&self) -> bool {
        self.state() == EngineState::Running
    }

    pub fn start(
        &self,
        capture_device_id: &str,
        render_device_id: &str,
        latency: LatencyMode,
    ) -> Result<(), AudioError> {
        self.stop();
        let id = self.run_counter.fetch_add(1, Ordering::Relaxed) + 1;
        let run = Run::new(id)?;
        let cap_id = capture_device_id.to_string();
        let ren_id = render_device_id.to_string();
        let run_clone = run.clone();
        let processor = self.processor.clone();
        let callback = self.callback.lock().unwrap().clone();

        let thread = thread::Builder::new()
            .name("NavTune audio".into())
            .spawn(move || {
                run_thread(run_clone, processor, callback, cap_id, ren_id, latency);
            })
            .map_err(|e| AudioError::new(format!("spawn audio thread: {e}"), -1))?;

        *self.current.lock().unwrap() = Some(ActiveRun {
            run: run.clone(),
            thread: Some(thread),
        });

        let (lock, cv) = &run.started;
        let guard = lock.lock().unwrap();
        let (guard, timeout) = cv
            .wait_timeout_while(guard, Duration::from_secs(8), |res| res.is_none())
            .unwrap();
        if timeout.timed_out() && guard.is_none() {
            drop(guard);
            run.abandoned.store(true, Ordering::Release);
            unsafe {
                let _ = SetEvent(run.handles.stop_event);
            }
            *self.current.lock().unwrap() = None;
            return Err(AudioError::new(
                "Audio engine did not start in time",
                0x800705B4u32 as i32,
            ));
        }
        let result = guard.clone().unwrap_or(Ok(()));
        drop(guard);
        if let Err(err) = result {
            self.stop();
            return Err(err);
        }
        Ok(())
    }

    pub fn stop(&self) {
        let active = self.current.lock().unwrap().take();
        if let Some(mut active) = active {
            unsafe {
                let _ = SetEvent(active.run.handles.stop_event);
            }
            if let Some(handle) = active.thread.take() {
                // Join with a 3-second soft timeout so a hung driver can't freeze the UI
                let done = Arc::new(AtomicBool::new(false));
                let done2 = done.clone();
                let joiner = thread::spawn(move || {
                    let _ = handle.join();
                    done2.store(true, Ordering::Release);
                });
                let deadline = Instant::now() + Duration::from_secs(3);
                while !done.load(Ordering::Acquire) && Instant::now() < deadline {
                    thread::sleep(Duration::from_millis(10));
                }
                if done.load(Ordering::Acquire) {
                    let _ = joiner.join();
                } else {
                    active.run.abandoned.store(true, Ordering::Release);
                }
            }
        }
        self.processor.reset_levels();
    }
}

impl Drop for AudioEngine {
    fn drop(&mut self) {
        self.stop();
    }
}

struct Streams {
    capture_client: IAudioClient,
    render_client: IAudioClient,
    capture: IAudioCaptureClient,
    render: IAudioRenderClient,
    clock: Option<IAudioClockAdjustment>,
}

impl Drop for Streams {
    fn drop(&mut self) {
        unsafe {
            let _ = self.capture_client.Stop();
            let _ = self.render_client.Stop();
        }
    }
}

struct Setup {
    capture_fmt: AudioFormat,
    channels: usize,
    sample_rate: usize,
    render_buffer_frames: usize,
    render_target_frames: usize,
    ring_target_frames: usize,
    ring: FrameRing,
    in_scratch: Vec<f32>,
    out_scratch: Vec<f32>,
    scratch_frames: usize,
}

fn raise_event(run: &Run, cb: &Option<EngineCallback>, next: EngineState, error: Option<String>) {
    run.state.store(next as u8, Ordering::Release);
    if run.abandoned.load(Ordering::Acquire) {
        return;
    }
    if let Some(f) = cb {
        f(EngineEvent {
            state: next,
            error,
            run_id: run.id,
        });
    }
}

fn run_thread(
    run: Arc<Run>,
    processor: Arc<AudioProcessor>,
    callback: Option<EngineCallback>,
    capture_id: String,
    render_id: String,
    latency: LatencyMode,
) {
    ensure_com();
    let task_name = to_wide("Pro Audio");
    let mut task_index = 0u32;
    let mmcss = unsafe { AvSetMmThreadCharacteristicsW(PCWSTR(task_name.as_ptr()), &mut task_index) }.ok();

    let open_res = open_streams(&run, &processor, &capture_id, &render_id, latency);
    match open_res {
        Ok((streams, mut setup)) => {
            run.state.store(EngineState::Standby as u8, Ordering::Release);
            {
                let mut g = run.started.0.lock().unwrap();
                *g = Some(Ok(()));
                run.started.1.notify_all();
            }
            raise_event(&run, &callback, EngineState::Standby, None);
            if let Err(err) = audio_loop(&run, &processor, &callback, &streams, &mut setup) {
                raise_event(&run, &callback, EngineState::Off, Some(err.to_string()));
            }
        }
        Err(err) => {
            let mut g = run.started.0.lock().unwrap();
            *g = Some(Err(err));
            run.started.1.notify_all();
        }
    }

    run.state.store(EngineState::Off as u8, Ordering::Release);
    if let Some(h) = mmcss {
        unsafe {
            let _ = AvRevertMmThreadCharacteristics(h);
        }
    }
}

fn open_streams(
    run: &Run,
    processor: &AudioProcessor,
    capture_id: &str,
    render_id: &str,
    latency: LatencyMode,
) -> Result<(Streams, Setup), AudioError> {
    let enumerator = AudioDevices::create_enumerator()?;
    let cap_w = to_wide(capture_id);
    let ren_w = to_wide(render_id);
    let capture_device = unsafe { enumerator.GetDevice(PCWSTR(cap_w.as_ptr())) }
        .map_err(|e| AudioError::from_win("Opening the virtual device", e))?;
    let render_device = unsafe { enumerator.GetDevice(PCWSTR(ren_w.as_ptr())) }
        .map_err(|e| AudioError::from_win("Opening the output device", e))?;

    let capture_client: IAudioClient = unsafe { capture_device.Activate(CLSCTX_ALL, None) }
        .map_err(|e| AudioError::from_win("Activating the virtual device", e))?;
    let mix_ptr = unsafe { capture_client.GetMixFormat() }
        .map_err(|e| AudioError::from_win("Reading the virtual device format", e))?;
    let capture_fmt = unsafe { AudioFormat::from_ptr(mix_ptr) };
    let cap_init = unsafe {
        capture_client.Initialize(
            AUDCLNT_SHAREMODE_SHARED,
            AUDCLNT_STREAMFLAGS_LOOPBACK | AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
            2_000_000,
            0,
            mix_ptr,
            None,
        )
    };
    unsafe { CoTaskMemFree(Some(mix_ptr as *const _)) };
    cap_init.map_err(|e| AudioError::from_win("Starting system audio capture", e))?;
    unsafe { capture_client.SetEventHandle(run.handles.capture_event) }
        .map_err(|e| AudioError::from_win("Setting up capture events", e))?;
    let capture: IAudioCaptureClient = unsafe { capture_client.GetService() }
        .map_err(|e| AudioError::from_win("Getting the capture service", e))?;

    let channels = (capture_fmt.channels as usize).clamp(1, MAX_CHANNELS);
    let rate = capture_fmt.sample_rate as usize;
    if run.abandoned.load(Ordering::Acquire) {
        return Err(AudioError::new("Cancelled", -1));
    }
    processor.prepare(rate as f64);

    let (ring_ms, pad_ms) = match latency {
        LatencyMode::Low => (15usize, 20usize),
        LatencyMode::Safe => (50, 60),
        LatencyMode::Balanced => (25, 30),
    };
    let mask = if channels == capture_fmt.channels as usize && capture_fmt.channel_mask != 0 {
        capture_fmt.channel_mask
    } else {
        AudioFormat::default_channel_mask(channels)
    };
    let fmt_ext = AudioFormat::make_float_extensible(rate as u32, channels as u16, mask);
    let buffer_duration = (pad_ms * 2).max(40) as i64 * 10_000;
    let mut flags = AUDCLNT_STREAMFLAGS_EVENTCALLBACK
        | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
        | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY
        | AUDCLNT_STREAMFLAGS_RATEADJUST;

    let mut render_client: IAudioClient = unsafe { render_device.Activate(CLSCTX_ALL, None) }
        .map_err(|e| AudioError::from_win("Activating the output device", e))?;
    let init_res = unsafe {
        render_client.Initialize(
            AUDCLNT_SHAREMODE_SHARED,
            flags,
            buffer_duration,
            0,
            &fmt_ext.Format,
            None,
        )
    };
    if init_res.is_err() {
        // Fallback without RATEADJUST
        render_client = unsafe { render_device.Activate(CLSCTX_ALL, None) }
            .map_err(|e| AudioError::from_win("Activating the output device", e))?;
        flags &= !AUDCLNT_STREAMFLAGS_RATEADJUST;
        unsafe {
            render_client.Initialize(
                AUDCLNT_SHAREMODE_SHARED,
                flags,
                buffer_duration,
                0,
                &fmt_ext.Format,
                None,
            )
        }
        .map_err(|e| AudioError::from_win("Starting playback on the output device", e))?;
    }

    unsafe { render_client.SetEventHandle(run.handles.render_event) }
        .map_err(|e| AudioError::from_win("Setting up playback events", e))?;
    let buffer_frames = unsafe { render_client.GetBufferSize() }
        .map_err(|e| AudioError::from_win("Reading the playback buffer size", e))? as usize;
    let mut device_period = 0i64;
    let mut min_period = 0i64;
    let _ = unsafe { render_client.GetDevicePeriod(Some(&mut device_period), Some(&mut min_period)) };
    let render: IAudioRenderClient = unsafe { render_client.GetService() }
        .map_err(|e| AudioError::from_win("Getting the render service", e))?;
    let clock = if (flags & AUDCLNT_STREAMFLAGS_RATEADJUST) != 0 {
        unsafe { render_client.GetService::<IAudioClockAdjustment>() }.ok()
    } else {
        None
    };

    let period_frames = ((rate as i64 * device_period.max(30_000) / 10_000_000) as usize).max(64);
    let render_target = (rate * pad_ms / 1000).max(period_frames * 2).min(buffer_frames);
    let ring_target = rate * ring_ms / 1000;
    let scratch_frames = rate;

    unsafe { capture_client.Start() }
        .map_err(|e| AudioError::from_win("Starting system audio capture", e))?;

    let latency_ms = 1000.0 * (ring_target + render_target) as f64 / rate as f64 + 10.0;
    *run.info.lock().unwrap() = Some(EngineInfo {
        capture: capture_fmt,
        sample_rate: rate as u32,
        channels,
        clock_adjusted: clock.is_some(),
        latency_ms,
    });

    let setup = Setup {
        capture_fmt,
        channels,
        sample_rate: rate,
        render_buffer_frames: buffer_frames,
        render_target_frames: render_target,
        ring_target_frames: ring_target,
        ring: FrameRing::new(rate * 2, channels),
        in_scratch: vec![0.0; scratch_frames * channels],
        out_scratch: vec![0.0; scratch_frames * channels],
        scratch_frames,
    };

    let streams = Streams {
        capture_client,
        render_client,
        capture,
        render,
        clock,
    };
    Ok((streams, setup))
}

fn audio_loop(
    run: &Run,
    processor: &AudioProcessor,
    callback: &Option<EngineCallback>,
    streams: &Streams,
    setup: &mut Setup,
) -> Result<(), AudioError> {
    let handles = [
        run.handles.stop_event,
        run.handles.capture_event,
        run.handles.render_event,
    ];
    let mut last_signal: Option<Instant> = None;
    let mut last_packet = Instant::now();
    let mut last_render_event = Instant::now();
    let mut rendering = false;
    let mut drift = DriftController::new(setup.sample_rate as f64, setup.ring_target_frames as f64);
    let mut applied_correction: Option<f64> = None;
    let mut last_clock_update = Instant::now();

    loop {
        let count = if rendering { 3 } else { 2 };
        let timeout = if rendering { 200 } else { 1000 };
        let wait = unsafe { WaitForMultipleObjects(&handles[..count], false, timeout) };
        if wait == WAIT_OBJECT_0 || run.abandoned.load(Ordering::Acquire) {
            return Ok(());
        }
        if wait == WAIT_FAILED {
            return Err(AudioError::new("Waiting for audio events", -1));
        }

        // 1. Drain all ready capture packets
        loop {
            let packet = unsafe { streams.capture.GetNextPacketSize() }
                .map_err(|e| AudioError::from_win("Reading system audio", e))?;
            if packet == 0 {
                break;
            }
            let mut data_ptr: *mut u8 = std::ptr::null_mut();
            let mut frames = 0u32;
            let mut buf_flags = 0u32;
            let res = unsafe {
                streams
                    .capture
                    .GetBuffer(&mut data_ptr, &mut frames, &mut buf_flags, None, None)
            };
            if let Err(e) = res {
                if e.code().0 == AUDCLNT_S_BUFFER_EMPTY {
                    break;
                }
                return Err(AudioError::from_win("Reading system audio", e));
            }
            let silent = (buf_flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32) != 0;
            let total_frames = frames as usize;
            let mut offset = 0usize;
            let mut process_err: Option<AudioError> = None;

            while offset < total_frames {
                let n = (total_frames - offset).min(setup.scratch_frames);
                let len = n * setup.channels;
                let has_signal = if silent {
                    false
                } else {
                    let src_ptr = unsafe { data_ptr.add(offset * setup.capture_fmt.block_align as usize) };
                    convert_packet(
                        src_ptr,
                        &mut setup.in_scratch[..len],
                        n,
                        setup.capture_fmt,
                        setup.channels,
                    )
                };

                if !rendering {
                    if !has_signal {
                        offset += n;
                        continue;
                    }
                    if let Err(e) = start_rendering(&streams.render_client, &streams.render, setup) {
                        process_err = Some(e);
                        break;
                    }
                    drift.restart();
                    rendering = true;
                    last_render_event = Instant::now();
                    raise_event(run, callback, EngineState::Running, None);
                }

                let in_slice = if silent { None } else { Some(&setup.in_scratch[..len]) };
                let peak = processor.process(in_slice, &mut setup.out_scratch[..len], n, setup.channels);
                let now = Instant::now();
                last_packet = now;
                if peak > AudioEngine::SIGNAL_THRESHOLD {
                    last_signal = Some(now);
                }
                setup.ring.write(&setup.out_scratch[..len], n);
                offset += n;
            }

            let _ = unsafe { streams.capture.ReleaseBuffer(frames) };
            if let Some(e) = process_err {
                return Err(e);
            }
        }

        if !rendering {
            continue;
        }

        // 2. Top up output device
        if wait.0 == WAIT_OBJECT_0.0 + 2 {
            last_render_event = Instant::now();
        } else if last_render_event.elapsed() > AudioEngine::STALL_TIMEOUT {
            return Err(AudioError::new(
                "The output device stopped requesting audio",
                AUDCLNT_E_DEVICE_INVALIDATED,
            ));
        }

        let padding = unsafe { streams.render_client.GetCurrentPadding() }
            .map_err(|e| AudioError::from_win("Playing audio", e))? as usize;
        let want = setup
            .render_target_frames
            .saturating_sub(padding)
            .min(setup.render_buffer_frames.saturating_sub(padding));
        if want > 0 {
            let ptr = unsafe { streams.render.GetBuffer(want as u32) }
                .map_err(|e| AudioError::from_win("Playing audio", e))?;
            let out_slice = unsafe {
                std::slice::from_raw_parts_mut(ptr as *mut f32, want * setup.channels)
            };
            let got = setup.ring.read(out_slice, want, setup.ring_target_frames);
            let rel_flags = if got == 0 {
                AUDCLNT_BUFFERFLAGS_SILENT.0 as u32
            } else {
                0
            };
            let _ = unsafe { streams.render.ReleaseBuffer(want as u32, rel_flags) };
            run.render_passes.fetch_add(1, Ordering::Relaxed);

            // 3. Follow the virtual device's clock
            if !setup.ring.is_prebuffering() && got > 0 {
                let queued = setup.ring.count();
                if queued > setup.ring_target_frames + setup.sample_rate / 5 {
                    setup.ring.skip(queued - setup.ring_target_frames);
                    drift.restart();
                } else if let Some(ref adjust) = streams.clock {
                    let now = Instant::now();
                    let since_pkt = now.saturating_duration_since(last_packet).as_secs_f64();
                    let correction = drift.update(
                        queued as f64,
                        want as f64 / setup.sample_rate as f64,
                        since_pkt,
                    );
                    let need_update = match applied_correction {
                        None => true,
                        Some(prev) => {
                            (correction - prev).abs() > 2e-6
                                && now.saturating_duration_since(last_clock_update)
                                    > Duration::from_millis(100)
                        }
                    };
                    if need_update {
                        let new_rate = (setup.sample_rate as f64 * (1.0 + correction)) as f32;
                        let _ = unsafe { adjust.SetSampleRate(new_rate) };
                        applied_correction = Some(correction);
                        last_clock_update = now;
                    }
                } else if queued > setup.ring_target_frames * 2 + 64 {
                    setup.ring.skip((queued - setup.ring_target_frames).min(8));
                }
            }

            let q_ms = 1000.0 * setup.ring.count() as f64 / setup.sample_rate as f64;
            run.queued_ms_bits.store(q_ms.to_bits(), Ordering::Relaxed);
            run.drift_bits
                .store(applied_correction.unwrap_or(0.0).to_bits(), Ordering::Relaxed);
            run.underruns.store(setup.ring.underruns(), Ordering::Relaxed);
        }

        // 4. Standby when silent for 10 seconds
        let timed_out = match last_signal {
            None => true,
            Some(t) => t.elapsed() > AudioEngine::STANDBY_DELAY,
        };
        if timed_out {
            unsafe {
                let _ = streams.render_client.Stop();
                let _ = streams.render_client.Reset();
            }
            setup.ring.clear();
            processor.reset_levels();
            rendering = false;
            if let Some(ref adjust) = streams.clock {
                let _ = unsafe { adjust.SetSampleRate(setup.sample_rate as f32) };
            }
            applied_correction = None;
            raise_event(run, callback, EngineState::Standby, None);
        }
    }
}

fn start_rendering(
    client: &IAudioClient,
    render: &IAudioRenderClient,
    setup: &mut Setup,
) -> Result<(), AudioError> {
    let prefill = (setup.render_target_frames / 2).min(setup.render_buffer_frames);
    if prefill > 0 {
        if unsafe { render.GetBuffer(prefill as u32) }.is_ok() {
            let _ = unsafe { render.ReleaseBuffer(prefill as u32, AUDCLNT_BUFFERFLAGS_SILENT.0 as u32) };
        }
    }
    setup.ring.clear();
    unsafe { client.Start() }.map_err(|e| AudioError::from_win("Starting playback", e))
}

fn convert_packet(
    source: *const u8,
    destination: &mut [f32],
    frames: usize,
    fmt: AudioFormat,
    out_channels: usize,
) -> bool {
    let mut peak = 0.0f32;
    if fmt.is_float && fmt.bits_per_sample == 32 && fmt.channels as usize == out_channels {
        let count = frames * out_channels;
        let src = source as *const f32;
        for i in 0..count {
            let v = unsafe { std::ptr::read_unaligned(src.add(i)) };
            destination[i] = v;
            let a = v.abs();
            if a > peak {
                peak = a;
            }
        }
        return peak > AudioEngine::SIGNAL_THRESHOLD;
    }

    let container = (fmt.block_align as usize / (fmt.channels as usize).max(1)).max(1);
    for f in 0..frames {
        let frame_ptr = unsafe { source.add(f * fmt.block_align as usize) };
        for c in 0..out_channels {
            let p = unsafe { frame_ptr.add(c * container) };
            let v = read_sample(p, container, fmt.is_float);
            destination[f * out_channels + c] = v;
            let a = v.abs();
            if a > peak {
                peak = a;
            }
        }
    }
    peak > AudioEngine::SIGNAL_THRESHOLD
}

#[inline]
fn read_sample(p: *const u8, bytes: usize, is_float: bool) -> f32 {
    unsafe {
        if is_float {
            return if bytes == 8 {
                std::ptr::read_unaligned(p as *const f64) as f32
            } else {
                std::ptr::read_unaligned(p as *const f32)
            };
        }
        match bytes {
            2 => std::ptr::read_unaligned(p as *const i16) as f32 / 32768.0,
            3 => {
                let b0 = *p as i32;
                let b1 = *p.add(1) as i32;
                let b2 = *p.add(2) as i32;
                ((b0 << 8) | (b1 << 16) | (b2 << 24)) as f32 / 2_147_483_648.0
            }
            4 => std::ptr::read_unaligned(p as *const i32) as f32 / 2_147_483_648.0,
            _ => (*p as f32 - 128.0) / 128.0,
        }
    }
}
