//! The interface, drawn from scratch every frame.

pub mod flyout;
mod graph;
pub mod icons;
pub mod mini_player;
pub mod pages;
mod preset_strip;
pub mod theme;
mod visualizers;
pub mod widgets;

/// Something the interface wants that only the window layer can do.
#[derive(Debug, Clone, PartialEq)]
pub enum UiAction {
    SavePreset,
    RenamePreset { id: String, name: String },
    ImportPresets,
    ExportPresets,
    ConfirmSoundReset,
    ToggleLaunchAtLogin,
    OpenPrivacySettings,
    OpenSoundSettings,
    OpenLogFolder,
    OpenWebsite,
    OpenMainWindow,
    ToggleMiniPlayer,
    CloseMiniPlayer,
    Quit,
}
