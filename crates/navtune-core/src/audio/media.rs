//! What is playing on this Mac (Spotify, Music, YouTube in a browser…), and play / next / previous.
//!
//! macOS has no public API for this and only answers its own programs, so the reading is done by a small script
//! in `/usr/bin/osascript` (see now_playing.js). It pushes changes instead of being polled, and ends when its
//! input pipe closes, so it never outlives NavTune. If a macOS update breaks it, only the now-playing card and
//! the mini player's track info disappear.

use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use objc2::AllocAnyThread;
use objc2_foundation::{NSData, NSDataBase64DecodingOptions, NSString};
use serde::Deserialize;

const SCRIPT: &str = include_str!("now_playing.js");
/// Guards against corrupt or gigantic covers.
const MAX_ARTWORK: usize = 4 * 1024 * 1024;
/// The helper is restarted when it ends, but not forever if it can't run on this macOS version.
const MAX_FAILURES: u32 = 3;

#[derive(Debug, Clone, PartialEq)]
pub struct MediaInfo {
    pub title: String,
    pub artist: String,
    /// Display name of the playing app.
    pub source: String,
    /// Its bundle identifier.
    pub source_id: String,
    pub is_playing: bool,
    pub thumbnail: Option<Arc<Vec<u8>>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaCommand {
    TogglePlayPause,
    Next,
    Previous,
}

pub enum MediaEvent {
    /// The track or its state changed; `None` when nothing is loaded in any player.
    Changed(Option<MediaInfo>),
    /// The helper can't run; no more events will follow.
    Unavailable(String),
}

pub type MediaCallback = Arc<dyn Fn(MediaEvent) + Send + Sync>;

struct Shared {
    stopping: AtomicBool,
    helper: Mutex<Option<Helper>>,
}

struct Helper {
    process: Child,
    input: ChildStdin,
}

/// Watches the system's now-playing info on a background thread until dropped.
pub struct MediaWatcher {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

impl MediaWatcher {
    /// `on_event` runs on the background thread.
    pub fn start(on_event: MediaCallback) -> Self {
        let shared = Arc::new(Shared { stopping: AtomicBool::new(false), helper: Mutex::new(None) });
        let background = shared.clone();
        let thread =
            thread::Builder::new().name("NavTune now playing".into()).spawn(move || watch(&background, &on_event)).ok();
        Self { shared, thread }
    }

    pub fn send(&self, command: MediaCommand) {
        let line: &[u8] = match command {
            MediaCommand::TogglePlayPause => b"toggle\n",
            MediaCommand::Next => b"next\n",
            MediaCommand::Previous => b"previous\n",
        };
        if let Some(helper) = self.shared.helper.lock().unwrap().as_mut() {
            // A failed write means the helper just ended; the watcher thread restarts it.
            let _ = helper.input.write_all(line);
        }
    }
}

impl Drop for MediaWatcher {
    fn drop(&mut self) {
        self.shared.stopping.store(true, Ordering::Release);
        if let Some(mut helper) = self.shared.helper.lock().unwrap().take() {
            let _ = helper.process.kill();
            let _ = helper.process.wait();
        }
        if let Some(thread) = self.thread.take() {
            thread.thread().unpark();
            let _ = thread.join();
        }
    }
}

fn watch(shared: &Shared, on_event: &MediaCallback) {
    let mut failures = 0;
    while !shared.stopping.load(Ordering::Acquire) {
        let started = Instant::now();
        let error = run_helper(shared, on_event).err();
        if shared.stopping.load(Ordering::Acquire) {
            return;
        }
        on_event(MediaEvent::Changed(None));
        failures = if started.elapsed() > Duration::from_secs(60) { 1 } else { failures + 1 };
        if failures >= MAX_FAILURES {
            on_event(MediaEvent::Unavailable(error.unwrap_or_else(|| "the helper keeps ending".into())));
            return;
        }
        thread::park_timeout(Duration::from_secs(2 * failures as u64));
    }
}

/// Runs the helper once, until it ends.
fn run_helper(shared: &Shared, on_event: &MediaCallback) -> Result<(), String> {
    let mut process = Command::new("/usr/bin/osascript")
        .args(["-l", "JavaScript", "-e", SCRIPT])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| e.to_string())?;
    let (Some(input), Some(output)) = (process.stdin.take(), process.stdout.take()) else {
        return Err("no pipes".into());
    };
    {
        let mut helper = shared.helper.lock().unwrap();
        if shared.stopping.load(Ordering::Acquire) {
            let _ = process.kill();
            let _ = process.wait();
            return Ok(());
        }
        *helper = Some(Helper { process, input });
    }

    let mut result = Ok(());
    let mut current: Option<MediaInfo> = None;
    for line in BufReader::new(output).lines().map_while(Result::ok) {
        match serde_json::from_str::<Message>(&line) {
            Ok(Message { error: Some(error), .. }) => result = Err(error),
            Ok(message) => {
                let next = message.into_info(current.as_ref());
                if next != current {
                    current = next.clone();
                    on_event(MediaEvent::Changed(next));
                }
            }
            Err(error) => result = Err(format!("unexpected answer: {error}")),
        }
    }
    if let Some(mut helper) = shared.helper.lock().unwrap().take() {
        drop(helper.input);
        let _ = helper.process.wait();
    }
    result
}

/// One line from the helper. Artwork is only sent when it changes.
#[derive(Default, Deserialize)]
#[serde(default)]
struct Message {
    title: String,
    artist: String,
    app: String,
    source: String,
    playing: bool,
    artwork: Option<String>,
    error: Option<String>,
}

impl Message {
    fn into_info(self, previous: Option<&MediaInfo>) -> Option<MediaInfo> {
        if self.title.is_empty() {
            return None;
        }
        let same_track =
            previous.filter(|p| p.title == self.title && p.artist == self.artist && p.source_id == self.app);
        let thumbnail = match self.artwork {
            Some(base64) => decode_artwork(&base64),
            None => same_track.and_then(|p| p.thumbnail.clone()),
        };
        Some(MediaInfo {
            source: if self.source.is_empty() { self.app.clone() } else { self.source },
            title: self.title,
            artist: self.artist,
            source_id: self.app,
            is_playing: self.playing,
            thumbnail,
        })
    }
}

fn decode_artwork(base64: &str) -> Option<Arc<Vec<u8>>> {
    if base64.len() > MAX_ARTWORK / 3 * 4 {
        return None;
    }
    let data = NSData::initWithBase64EncodedString_options(
        NSData::alloc(),
        &NSString::from_str(base64),
        NSDataBase64DecodingOptions::empty(),
    )?;
    (!data.is_empty()).then(|| Arc::new(data.to_vec()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(json: &str, previous: Option<&MediaInfo>) -> Option<MediaInfo> {
        serde_json::from_str::<Message>(json).unwrap().into_info(previous)
    }

    #[test]
    fn artwork_is_kept_while_the_track_stays_the_same() {
        let first = info(
            r#"{"title":"A","artist":"B","app":"com.spotify.client","source":"Spotify","playing":true,"artwork":"AQID"}"#,
            None,
        )
        .unwrap();
        assert_eq!(first.thumbnail.as_deref(), Some(&vec![1, 2, 3]));

        let paused =
            info(r#"{"title":"A","artist":"B","app":"com.spotify.client","playing":false}"#, Some(&first)).unwrap();
        assert!(!paused.is_playing);
        assert_eq!(paused.thumbnail, first.thumbnail);

        let next = info(r#"{"title":"C","artist":"B","app":"com.spotify.client","playing":true}"#, Some(&paused));
        assert_eq!(next.unwrap().thumbnail, None);
    }

    #[test]
    fn nothing_loaded_means_no_info() {
        assert_eq!(info("{}", None), None);
    }
}
