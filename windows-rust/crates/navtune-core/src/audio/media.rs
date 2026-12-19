use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession, GlobalSystemMediaTransportControlsSessionManager,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus,
};
use windows::Storage::Streams::DataReader;

use crate::audio::com_audio::ensure_com;

#[derive(Debug, Clone)]
pub struct MediaInfo {
    pub title: String,
    pub artist: String,
    pub source: String,
    pub source_id: String,
    pub is_playing: bool,
    pub thumbnail: Option<Arc<Vec<u8>>>,
}

impl MediaInfo {
    pub fn track_key(&self) -> (&str, &str, &str) {
        (&self.source_id, &self.title, &self.artist)
    }
}

#[derive(Debug, Clone, Copy)]
pub enum MediaCommand {
    TogglePlayPause,
    Next,
    Previous,
    Stop,
}

pub type MediaCallback = Arc<dyn Fn(Option<MediaInfo>) + Send + Sync>;

/// Lightweight background watcher for Windows SMTC (Spotify, Chrome/YouTube, Edge, Apple Music...).
/// Only downloads thumbnail bytes when the track changes; supports non-blocking media controls.
pub struct MediaWatcher {
    tx: mpsc::Sender<MediaCommand>,
    fast_poll: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl MediaWatcher {
    pub fn start(on_change: MediaCallback) -> Self {
        let (tx, rx) = mpsc::channel::<MediaCommand>();
        let fast_poll = Arc::new(AtomicBool::new(false));
        let fast_poll_bg = fast_poll.clone();

        let handle = thread::Builder::new()
            .name("NavTune SMTC media".into())
            .spawn(move || run_media_loop(rx, fast_poll_bg, on_change))
            .ok();

        Self {
            tx,
            fast_poll,
            handle,
        }
    }

    pub fn set_fast_poll(&self, fast: bool) {
        self.fast_poll.store(fast, Ordering::Relaxed);
    }

    pub fn send(&self, cmd: MediaCommand) {
        let _ = self.tx.send(cmd);
    }
}

impl Drop for MediaWatcher {
    fn drop(&mut self) {
        let _ = self.tx.send(MediaCommand::Stop);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

fn run_media_loop(
    rx: mpsc::Receiver<MediaCommand>,
    fast_poll: Arc<AtomicBool>,
    on_change: MediaCallback,
) {
    ensure_com();

    let mut manager: Option<GlobalSystemMediaTransportControlsSessionManager> = None;
    let mut last_key: Option<(String, String, String)> = None;
    let mut last_playing: Option<bool> = None;
    let mut last_thumb: Option<Arc<Vec<u8>>> = None;
    let mut had_media = false;

    loop {
        if manager.is_none() {
            if let Ok(op) = GlobalSystemMediaTransportControlsSessionManager::RequestAsync() {
                if let Ok(m) = op.get() {
                    manager = Some(m);
                }
            }
        }

        if let Some(ref mgr) = manager {
            if let Some((session, is_playing)) = pick_best_session(mgr) {
                if let Some((source_id, title, artist, thumb_ref)) = read_session_props(&session) {
                    if !title.is_empty() {
                        let key = (source_id.clone(), title.clone(), artist.clone());
                        let track_changed = last_key.as_ref() != Some(&key);
                        let state_changed = last_playing != Some(is_playing);

                        if track_changed {
                            last_thumb = thumb_ref.and_then(|r| read_thumbnail_bytes(&r)).map(Arc::new);
                        }
                        if track_changed || state_changed || !had_media {
                            last_key = Some(key);
                            last_playing = Some(is_playing);
                            had_media = true;
                            on_change(Some(MediaInfo {
                                title,
                                artist,
                                source: friendly_source_name(&source_id),
                                source_id,
                                is_playing,
                                thumbnail: last_thumb.clone(),
                            }));
                        }
                    } else if had_media {
                        had_media = false;
                        last_key = None;
                        last_playing = None;
                        last_thumb = None;
                        on_change(None);
                    }
                }
            } else if had_media {
                had_media = false;
                last_key = None;
                last_playing = None;
                last_thumb = None;
                on_change(None);
            }
        }

        let wait_ms = if fast_poll.load(Ordering::Relaxed) { 550 } else { 1100 };
        match rx.recv_timeout(Duration::from_millis(wait_ms)) {
            Ok(MediaCommand::Stop) | Err(mpsc::RecvTimeoutError::Disconnected) => return,
            Ok(cmd) => {
                if let Some(ref mgr) = manager {
                    if let Some((session, _)) = pick_best_session(mgr) {
                        match cmd {
                            MediaCommand::TogglePlayPause => {
                                if let Ok(op) = session.TryTogglePlayPauseAsync() {
                                    let _ = op.get();
                                }
                            }
                            MediaCommand::Next => {
                                if let Ok(op) = session.TrySkipNextAsync() {
                                    let _ = op.get();
                                }
                            }
                            MediaCommand::Previous => {
                                if let Ok(op) = session.TrySkipPreviousAsync() {
                                    let _ = op.get();
                                }
                            }
                            MediaCommand::Stop => return,
                        }
                        // Brief pause so SMTC updates immediately on next iteration
                        thread::sleep(Duration::from_millis(120));
                    }
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
    }
}

fn pick_best_session(
    mgr: &GlobalSystemMediaTransportControlsSessionManager,
) -> Option<(GlobalSystemMediaTransportControlsSession, bool)> {
    // Prefer any session that is actively Playing right now
    if let Ok(sessions) = mgr.GetSessions() {
        let count = sessions.Size().unwrap_or(0);
        for i in 0..count {
            if let Ok(s) = sessions.GetAt(i) {
                if let Ok(info) = s.GetPlaybackInfo() {
                    if info.PlaybackStatus().ok()
                        == Some(GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing)
                    {
                        return Some((s, true));
                    }
                }
            }
        }
    }
    // Otherwise fall back to Windows' current session (e.g. Paused)
    let cur = mgr.GetCurrentSession().ok()?;
    let status = cur.GetPlaybackInfo().ok()?.PlaybackStatus().ok()?;
    if status == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Closed {
        return None;
    }
    let playing = status == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing;
    Some((cur, playing))
}

fn read_session_props(
    session: &GlobalSystemMediaTransportControlsSession,
) -> Option<(
    String,
    String,
    String,
    Option<windows::Storage::Streams::IRandomAccessStreamReference>,
)> {
    let source_id = session.SourceAppUserModelId().ok()?.to_string();
    let props = session.TryGetMediaPropertiesAsync().ok()?.get().ok()?;
    let title = props.Title().map(|s| s.to_string()).unwrap_or_default().trim().to_string();
    let artist = props.Artist().map(|s| s.to_string()).unwrap_or_default().trim().to_string();
    let thumb = props.Thumbnail().ok();
    Some((source_id, title, artist, thumb))
}

fn read_thumbnail_bytes(
    thumb_ref: &windows::Storage::Streams::IRandomAccessStreamReference,
) -> Option<Vec<u8>> {
    let stream = thumb_ref.OpenReadAsync().ok()?.get().ok()?;
    let size = stream.Size().ok()?;
    // Guard against corrupt or gigantic thumbnails (> 4 MB)
    if size == 0 || size > 4 * 1024 * 1024 {
        return None;
    }
    let reader = DataReader::CreateDataReader(&stream).ok()?;
    let loaded = reader.LoadAsync(size as u32).ok()?.get().ok()?;
    if loaded == 0 {
        return None;
    }
    let mut bytes = vec![0u8; loaded as usize];
    reader.ReadBytes(&mut bytes).ok()?;
    Some(bytes)
}

pub fn friendly_source_name(app_id: &str) -> String {
    let lower = app_id.to_ascii_lowercase();
    if lower.contains("spotify") {
        "Spotify".to_string()
    } else if lower.contains("chrome") {
        "Chrome".to_string()
    } else if lower.contains("msedge") || lower.contains("edge") {
        "Edge".to_string()
    } else if lower.contains("firefox") {
        "Firefox".to_string()
    } else if lower.contains("brave") {
        "Brave".to_string()
    } else if lower.contains("coccoc") {
        "Cốc Cốc".to_string()
    } else if lower.contains("opera") {
        "Opera".to_string()
    } else if lower.contains("applemusic") || lower.contains("itunes") {
        "Apple Music".to_string()
    } else if lower.contains("tidal") {
        "TIDAL".to_string()
    } else if lower.contains("vlc") {
        "VLC".to_string()
    } else if lower.contains("foobar") {
        "foobar2000".to_string()
    } else if lower.contains("zune") || lower.contains("mediaplayer") {
        "Media Player".to_string()
    } else {
        // Strip path/package suffix cleanly
        let clean = app_id
            .rsplit(['\\', '/', '!'])
            .next()
            .unwrap_or(app_id)
            .strip_suffix(".exe")
            .unwrap_or(app_id);
        let clean = clean.split('_').next().unwrap_or(clean);
        if clean.is_empty() {
            "Media".to_string()
        } else {
            clean.to_string()
        }
    }
}
