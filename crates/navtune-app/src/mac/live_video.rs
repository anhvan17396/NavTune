//! Live pictures of the window that plays, for the mini player.
//!
//! macOS only shows windows to apps that may record the screen, so this asks for that permission.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use block2::RcBlock;
use dispatch2::DispatchQueue;
use navtune_core::audio::MediaInfo;
use objc2::rc::Retained;
use objc2::runtime::{NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{AnyThread, DefinedClass, define_class, msg_send};
use objc2_core_foundation::{CFRetained, CGSize};
use objc2_core_graphics::{CGPreflightScreenCaptureAccess, CGRequestScreenCaptureAccess, kCGColorSpaceSRGB};
use objc2_core_media::{CMSampleBuffer, CMTime};
use objc2_core_video::{CVImageBuffer, CVPixelBufferGetIOSurface, kCVPixelFormatType_32BGRA};
use objc2_foundation::NSError;
use objc2_io_surface::IOSurfaceRef;
use objc2_screen_capture_kit::{
    SCContentFilter, SCShareableContent, SCStream, SCStreamConfiguration, SCStreamDelegate, SCStreamErrorCode,
    SCStreamOutput, SCStreamOutputType, SCWindow,
};

use super::shell::Shell;
use crate::log;
use crate::state::VideoIssue;

/// How often to look whether the window is still there and still the right one.
const LOOK_INTERVAL: Duration = Duration::from_secs(2);
/// How long a window that is not on the screen may stay silent.
const PATIENCE: Duration = Duration::from_millis(1500);
/// Enough for the largest mini player.
const MAX_WIDTH: f64 = 1280.0;
const MIN_WINDOW: CGSize = CGSize { width: 220.0, height: 160.0 };
/// A window of the playing app is enough; the name of a video site alone is not.
const MIN_SCORE: i32 = 30;

const BROWSERS: [&str; 11] = [
    "com.apple.safari",
    "com.brave.browser",
    "com.coccoc.coccoc",
    "com.google.chrome",
    "com.microsoft.edgemac",
    "com.openai.atlas",
    "com.operasoftware.opera",
    "com.vivaldi.vivaldi",
    "company.thebrowser.browser",
    "company.thebrowser.dia",
    "org.mozilla.firefox",
];
const PLAYERS: [&str; 8] = [
    "com.apple.music",
    "com.apple.quicktimeplayerx",
    "com.apple.tv",
    "com.colliderli.iina",
    "com.movist.movistpro",
    "com.spotify.client",
    "io.mpv",
    "org.videolan.vlc",
];
const SITES: [&str; 7] = ["youtube", "twitch", "netflix", "bilibili", "tiktok", "zing mp3", "spotify"];

fn on_main(act: impl FnOnce(&Shell) + Send + 'static) {
    DispatchQueue::main().exec_async(move || {
        if let Some(shell) = Shell::get() {
            act(&shell);
        }
    });
}

/// Something that may move to another thread although its type doesn't say so.
struct Portable<T>(T);

// SAFETY: only used for `SCWindow`, which never changes, and for pictures that nobody writes to any more.
unsafe impl<T> Send for Portable<T> {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    YouTube,
    Browser,
    Other,
}

struct Description {
    id: u32,
    title: String,
    app_id: String,
    is_on_screen: bool,
}

impl Description {
    fn kind(&self) -> Kind {
        match BROWSERS.contains(&self.app_id.as_str()) {
            true if self.title.contains("youtube") => Kind::YouTube,
            true => Kind::Browser,
            false => Kind::Other,
        }
    }

    /// How likely this window shows what plays.
    fn score(&self, media: Option<&MediaInfo>) -> i32 {
        let mut score = 0;
        if let Some(media) = media {
            let start = media.title.chars().take(18).collect::<String>().trim().to_lowercase();
            if start.chars().count() >= 4 && self.title.contains(&start) {
                score += 120;
            }
            if !media.source_id.is_empty() && self.app_id == media.source_id.to_lowercase() {
                score += 45;
            }
        }
        if SITES.iter().any(|site| self.title.contains(site)) {
            score += 25;
        }
        if PLAYERS.contains(&self.app_id.as_str()) {
            score += 20;
        }
        if !self.is_on_screen {
            score -= 35;
        }
        score
    }
}

/// A window that could be shown.
pub struct Candidate {
    about: Description,
    window: Portable<Retained<SCWindow>>,
}

impl Candidate {
    fn new(window: Retained<SCWindow>) -> Option<Self> {
        // SAFETY: only reads properties.
        let about = unsafe {
            let app = window.owningApplication()?;
            let size = window.frame().size;
            let is_own = app.processID() == std::process::id() as i32;
            if is_own || window.windowLayer() != 0 || size.width < MIN_WINDOW.width || size.height < MIN_WINDOW.height
            {
                return None;
            }
            Description {
                id: window.windowID(),
                title: window.title()?.to_string().to_lowercase(),
                app_id: app.bundleIdentifier().to_string().to_lowercase(),
                is_on_screen: window.isOnScreen(),
            }
        };
        (!about.title.is_empty()).then_some(Self { about, window: Portable(window) })
    }
}

/// A picture that stays unchanged while this exists.
pub struct Frame(Portable<CFRetained<CVImageBuffer>>);

impl Frame {
    pub fn surface(&self) -> Option<CFRetained<IOSurfaceRef>> {
        CVPixelBufferGetIOSurface(Some(&self.0.0))
    }
}

/// Holds the newest picture until the main thread takes it.
type Mailbox = Arc<Mutex<Option<Frame>>>;

struct ReceiverIvars {
    window_id: u32,
    mailbox: Mailbox,
}

define_class!(
    /// Gets pictures and bad news from ScreenCaptureKit, on threads of its own.
    // SAFETY: NSObject has no requirements for subclasses, and `Receiver` does not implement `Drop`.
    #[unsafe(super(NSObject))]
    #[ivars = ReceiverIvars]
    struct Receiver;

    unsafe impl NSObjectProtocol for Receiver {}

    // SAFETY: the signature matches the protocol.
    unsafe impl SCStreamOutput for Receiver {
        #[unsafe(method(stream:didOutputSampleBuffer:ofType:))]
        fn did_output(&self, _stream: &SCStream, sample: &CMSampleBuffer, _kind: SCStreamOutputType) {
            // SAFETY: only reads the buffer. Without a picture nothing has changed in the window.
            let Some(picture) = (unsafe { sample.image_buffer() }) else { return };
            let frame = Frame(Portable(picture));
            let is_first = self.ivars().mailbox.lock().unwrap().replace(frame).is_none();
            if is_first {
                on_main(Shell::video_frame_arrived);
            }
        }
    }

    // SAFETY: the signature matches the protocol.
    unsafe impl SCStreamDelegate for Receiver {
        #[unsafe(method(stream:didStopWithError:))]
        fn did_stop(&self, _stream: &SCStream, error: &NSError) {
            report(self.ivars().window_id, error);
        }
    }
);

/// Tells the shell that a stream ended without being asked to.
fn report(window_id: u32, error: &NSError) {
    let is_by_user = error.code() == SCStreamErrorCode::UserStopped.0;
    let text = format!("{} ({})", error.localizedDescription(), error.code());
    on_main(move |shell| shell.video_stopped(window_id, is_by_user, &text));
}

struct Source {
    id: u32,
    kind: Kind,
    /// In points.
    size: CGSize,
    is_on_screen: bool,
    stream: Retained<SCStream>,
    mailbox: Mailbox,
    last_frame: Instant,
}

impl Drop for Source {
    fn drop(&mut self) {
        // SAFETY: stopping twice is only an error message, which nobody asked for.
        unsafe { self.stream.stopCaptureWithCompletionHandler(None) };
    }
}

pub struct LiveVideo {
    source: Option<Source>,
    /// Being drawn, so its memory must not get the next picture yet.
    shown: Option<Frame>,
    issue: Option<VideoIssue>,
    /// `None` while macOS puts together the list of windows.
    next_look: Option<Instant>,
}

impl LiveVideo {
    /// Asks the user for the permission the first time. If they change their mind in System Settings,
    /// that only counts after a restart.
    pub fn new() -> Self {
        let is_allowed = CGPreflightScreenCaptureAccess() || CGRequestScreenCaptureAccess();
        Self {
            source: None,
            shown: None,
            issue: (!is_allowed).then_some(VideoIssue::NoPermission),
            next_look: is_allowed.then(Instant::now),
        }
    }

    pub fn next_look(&self) -> Option<Instant> {
        self.next_look
    }

    /// Asks for the list of windows when it is time to. The answer goes to `Shell::video_windows_listed`.
    pub fn look(&mut self) {
        if self.next_look.is_none_or(|due| due > Instant::now()) {
            return;
        }
        self.next_look = None;
        let handler = RcBlock::new(|content: *mut SCShareableContent, error: *mut NSError| {
            // SAFETY: ScreenCaptureKit passes valid objects or null.
            let answer = match unsafe { (content.as_ref(), error.as_ref()) } {
                (Some(content), _) => {
                    // SAFETY: only reads the list.
                    let windows = unsafe { content.windows() };
                    Ok(windows.iter().filter_map(Candidate::new).collect::<Vec<_>>())
                }
                (None, Some(error)) if error.code() == SCStreamErrorCode::UserDeclined.0 => {
                    Err(VideoIssue::NoPermission)
                }
                (None, error) => {
                    log::error(format!("macOS did not list the windows: {error:?}"));
                    Err(VideoIssue::Failed)
                }
            };
            on_main(|shell| shell.video_windows_listed(answer));
        });
        // SAFETY: the handler may run on any thread.
        unsafe {
            SCShareableContent::getShareableContentExcludingDesktopWindows_onScreenWindowsOnly_completionHandler(
                true, false, &handler,
            );
        }
    }

    /// Picks the window that shows what plays.
    pub fn choose(&mut self, answer: Result<Vec<Candidate>, VideoIssue>, media: Option<&MediaInfo>) {
        self.next_look = Some(Instant::now() + LOOK_INTERVAL);
        let candidates = match answer {
            Ok(candidates) => candidates,
            Err(issue) => {
                self.give_up(issue);
                return;
            }
        };
        let current = self.source.as_ref().map(|source| source.id);
        let best = candidates
            .into_iter()
            .map(|candidate| (candidate.about.score(media), candidate))
            // Between equals, stay with the one that is shown.
            .max_by_key(|(score, candidate)| (*score, Some(candidate.about.id) == current));
        let Some((_, best)) = best.filter(|(score, _)| *score >= MIN_SCORE) else {
            self.give_up(VideoIssue::NoWindow);
            return;
        };
        match &mut self.source {
            Some(source) if source.id == best.about.id => {
                (source.kind, source.is_on_screen) = (best.about.kind(), best.about.is_on_screen);
                // SAFETY: only reads the window's description.
                let filter = unsafe {
                    SCContentFilter::initWithDesktopIndependentWindow(SCContentFilter::alloc(), &best.window.0)
                };
                let (size, config) = configuration(&filter);
                if size != source.size {
                    source.size = size;
                    // SAFETY: the stream is running, or it reports that it isn't.
                    unsafe { source.stream.updateConfiguration_completionHandler(&config, None) };
                }
            }
            _ => {
                (self.source, self.shown) = (None, None);
                self.source = Some(open(&best));
            }
        }
        let is_hidden = self.source.as_ref().is_some_and(|s| !s.is_on_screen && s.last_frame.elapsed() > PATIENCE);
        self.issue = match self.issue {
            _ if is_hidden => Some(VideoIssue::Hidden),
            // Until a picture arrives.
            Some(VideoIssue::Failed) => Some(VideoIssue::Failed),
            _ => None,
        };
    }

    fn give_up(&mut self, issue: VideoIssue) {
        (self.source, self.shown, self.issue) = (None, None, Some(issue));
    }

    /// The stream ended without being asked to, such as when its window was closed. The next look starts over.
    pub fn stopped(&mut self, window_id: u32, reason: &str) {
        if self.source.as_ref().is_some_and(|source| source.id == window_id) {
            if self.issue != Some(VideoIssue::Failed) {
                log::error(format!("The live video stopped: {reason}"));
            }
            self.give_up(VideoIssue::Failed);
        }
    }

    /// The newest picture, if there is one that hasn't been shown.
    pub fn take_frame(&mut self) -> Option<&Frame> {
        let source = self.source.as_mut()?;
        let frame = source.mailbox.lock().unwrap().take()?;
        source.last_frame = Instant::now();
        self.issue = None;
        self.shown = Some(frame);
        self.shown.as_ref()
    }

    pub fn has_picture(&self) -> bool {
        self.shown.is_some()
    }

    pub fn issue(&self) -> Option<VideoIssue> {
        self.issue
    }

    /// The part of the window to show, from 0 to 1. `crop` leaves out what surrounds the video in a browser.
    pub fn area(&self, crop: bool) -> [f32; 4] {
        match &self.source {
            Some(source) if crop => video_area(source.kind, source.size.width as f32, source.size.height as f32),
            _ => [0.0, 0.0, 1.0, 1.0],
        }
    }
}

/// Tabs and the address bar are above the video; on YouTube there is also the page's own bar, and text below.
fn video_area(kind: Kind, width: f32, height: f32) -> [f32; 4] {
    let (top, bottom) = match kind {
        Kind::Other => (0.0, height),
        Kind::Browser => ((height * 0.10).clamp(56.0, 128.0), height),
        Kind::YouTube => {
            let top = (height * 0.145).clamp(72.0, 175.0);
            let video = ((height - top) * 0.84).min(width * 9.0 / 16.0).max(120.0);
            (top, (top + video).min(height))
        }
    };
    if top >= bottom { [0.0, 0.0, 1.0, 1.0] } else { [0.0, top / height, 1.0, bottom / height] }
}

/// Returns the window's size in points, and how to take pictures of it.
fn configuration(filter: &SCContentFilter) -> (CGSize, Retained<SCStreamConfiguration>) {
    // SAFETY: plain values; the color space's name is a constant.
    unsafe {
        let size = filter.contentRect().size;
        let scale = (filter.pointPixelScale() as f64).min(MAX_WIDTH / size.width.max(1.0));
        let config = SCStreamConfiguration::new();
        config.setWidth((size.width * scale).round().max(2.0) as usize);
        config.setHeight((size.height * scale).round().max(2.0) as usize);
        config.setMinimumFrameInterval(CMTime::new(1, 60));
        config.setPixelFormat(kCVPixelFormatType_32BGRA);
        config.setColorSpaceName(kCGColorSpaceSRGB);
        // One is drawn, one waits, and macOS works on the others.
        config.setQueueDepth(4);
        config.setShowsCursor(false);
        config.setIgnoreShadowsSingleWindow(true);
        (size, config)
    }
}

fn open(candidate: &Candidate) -> Source {
    let (about, mailbox) = (&candidate.about, Mailbox::default());
    let window_id = about.id;
    let receiver = Receiver::alloc().set_ivars(ReceiverIvars { window_id, mailbox: mailbox.clone() });
    // SAFETY: NSObject's initializer. The stream keeps its delegate and output while it needs them.
    let (size, stream) = unsafe {
        let receiver: Retained<Receiver> = msg_send![super(receiver), init];
        let filter =
            SCContentFilter::initWithDesktopIndependentWindow(SCContentFilter::alloc(), &candidate.window.0);
        let (size, config) = configuration(&filter);
        let stream = SCStream::initWithFilter_configuration_delegate(
            SCStream::alloc(),
            &filter,
            &config,
            Some(ProtocolObject::from_ref(&*receiver)),
        );
        let output = ProtocolObject::from_ref(&*receiver);
        let kind = SCStreamOutputType::Screen;
        if let Err(error) = stream.addStreamOutput_type_sampleHandlerQueue_error(output, kind, None) {
            report(window_id, &error);
        }
        let started = RcBlock::new(move |error: *mut NSError| {
            if let Some(error) = error.as_ref() {
                report(window_id, error);
            }
        });
        stream.startCaptureWithCompletionHandler(Some(&started));
        (size, stream)
    };
    Source {
        id: window_id,
        kind: about.kind(),
        size,
        is_on_screen: about.is_on_screen,
        stream,
        mailbox,
        last_frame: Instant::now(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(title: &str, app_id: &str) -> Description {
        Description { id: 1, title: title.to_lowercase(), app_id: app_id.to_lowercase(), is_on_screen: true }
    }

    fn song(title: &str, source_id: &str) -> MediaInfo {
        MediaInfo {
            title: title.into(),
            artist: String::new(),
            source: String::new(),
            source_id: source_id.into(),
            is_playing: true,
            thumbnail: None,
        }
    }

    #[test]
    fn the_window_with_the_songs_title_wins() {
        let media = song("Nơi Này Có Anh | Official Music Video", "com.google.Chrome");
        let video = window("Nơi Này Có Anh | Official Music Video - YouTube", "com.google.Chrome");
        let mail = window("Inbox", "com.google.Chrome");
        let other = window("Notes", "com.apple.Notes");
        assert!(video.score(Some(&media)) > mail.score(Some(&media)));
        assert!(mail.score(Some(&media)) >= MIN_SCORE);
        assert!(other.score(Some(&media)) < MIN_SCORE);
    }

    #[test]
    fn a_video_site_alone_is_not_enough() {
        assert!(window("YouTube", "com.apple.Safari").score(None) < MIN_SCORE);
        let media = song("", "");
        assert!(window("YouTube", "com.apple.Safari").score(Some(&media)) < MIN_SCORE);
    }

    #[test]
    fn a_hidden_window_loses_to_a_visible_one() {
        let media = song("Song", "com.google.Chrome");
        let hidden = Description { is_on_screen: false, ..window("New Tab", "com.google.Chrome") };
        assert!(hidden.score(Some(&media)) < window("New Tab", "com.google.Chrome").score(Some(&media)));
        let playing = Description { is_on_screen: false, ..window("Song - YouTube", "com.google.Chrome") };
        assert!(playing.score(Some(&media)) >= MIN_SCORE);
    }

    #[test]
    fn cropping_keeps_a_wide_picture_inside_the_window() {
        assert_eq!(video_area(Kind::Other, 900.0, 600.0), [0.0, 0.0, 1.0, 1.0]);
        for (width, height) in [(1440.0, 900.0), (500.0, 900.0), (2560.0, 1300.0), (300.0, 170.0), (220.0, 60.0)] {
            for kind in [Kind::YouTube, Kind::Browser] {
                let [x0, y0, x1, y1] = video_area(kind, width, height);
                assert_eq!((x0, x1), (0.0, 1.0));
                assert!((0.0..1.0).contains(&y0) && y0 < y1 && y1 <= 1.0, "{kind:?} {width}×{height}");
            }
        }
        let [_, y0, _, y1] = video_area(Kind::YouTube, 1440.0, 1000.0);
        assert!(1440.0 / ((y1 - y0) * 1000.0) >= 16.0 / 9.0 - 0.001);
    }
}
