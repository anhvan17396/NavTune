//! A small log file for finding out what happened on someone's Mac: ~/Library/Logs/NavTune/navtune.log.
//! Only written when something changes, never while audio simply plays.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::Mutex;

const MAX_SIZE: u64 = 1_000_000;
static GATE: Mutex<()> = Mutex::new(());

pub fn folder() -> PathBuf {
    std::env::home_dir().unwrap_or_else(|| PathBuf::from(".")).join("Library/Logs/NavTune")
}

pub fn info(message: impl AsRef<str>) {
    write("INFO ", message.as_ref());
}

pub fn error(message: impl AsRef<str>) {
    write("ERROR", message.as_ref());
}

fn write(level: &str, message: &str) {
    let _guard = GATE.lock().unwrap();
    let folder = folder();
    let path = folder.join("navtune.log");
    let _ = fs::create_dir_all(&folder);
    if fs::metadata(&path).is_ok_and(|m| m.len() > MAX_SIZE) {
        let _ = fs::rename(&path, folder.join("navtune.log.old"));
    }
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(&path) {
        let _ = writeln!(file, "{} {level} {message}", timestamp());
    }
}

fn timestamp() -> String {
    let mut text = [0u8; 32];
    // SAFETY: `localtime_r` fills a zeroed struct; `strftime` writes at most `text.len()` bytes.
    let length = unsafe {
        let now = libc::time(std::ptr::null_mut());
        let mut local: libc::tm = std::mem::zeroed();
        libc::localtime_r(&now, &mut local);
        libc::strftime(text.as_mut_ptr().cast(), text.len(), c"%Y-%m-%d %H:%M:%S".as_ptr(), &local)
    };
    String::from_utf8_lossy(&text[..length]).into_owned()
}
