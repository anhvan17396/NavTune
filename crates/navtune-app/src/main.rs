//! NavTune for macOS: an equalizer for everything the Mac plays.

mod app_icon;
mod format;
mod gfx;
mod log;
mod mac;
mod screenshots;
mod state;
mod ui;

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use navtune_core::model::SettingsStore;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let [command, folder, options @ ..] = &args[..] {
        match command.as_str() {
            "--screenshots" => return ExitCode::from(screenshots::run(Path::new(folder), options) as u8),
            "--app-icon" => return ExitCode::from(app_icon::write(Path::new(folder)) as u8),
            _ => {}
        }
    }
    if let Some(folder) = std::env::var_os("NAVTUNE_DATA") {
        SettingsStore::set_folder(PathBuf::from(folder));
    }
    let report = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        log::error(format!("Crashed: {info}"));
        report(info);
    }));
    mac::run(args.iter().any(|arg| arg == "--preview"));
    ExitCode::SUCCESS
}
