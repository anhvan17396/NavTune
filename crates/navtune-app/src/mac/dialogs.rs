//! Questions in windows of their own. Each one waits for the answer.

use std::path::PathBuf;

use navtune_core::model::tr;
use objc2::rc::Retained;
use objc2::{MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSAlert, NSAlertFirstButtonReturn, NSApplication, NSModalResponseOK, NSOpenPanel, NSSavePanel, NSTextField,
};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_foundation::{NSArray, NSString, NSURL};

fn alert(title: &str, text: &str, confirm: &str, mtm: MainThreadMarker) -> Retained<NSAlert> {
    NSApplication::sharedApplication(mtm).activate();
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(title));
    alert.setInformativeText(&NSString::from_str(text));
    alert.addButtonWithTitle(&NSString::from_str(confirm));
    alert
}

pub fn confirm(title: &str, text: &str, confirm: &str, mtm: MainThreadMarker) -> bool {
    let alert = alert(title, text, confirm, mtm);
    alert.addButtonWithTitle(&NSString::from_str(tr("Huỷ", "Cancel")));
    alert.runModal() == NSAlertFirstButtonReturn
}

pub fn show_error(title: &str, text: &str, mtm: MainThreadMarker) {
    alert(title, text, "OK", mtm).runModal();
}

/// Returns `None` if the user cancels.
pub fn ask_name(title: &str, text: &str, name: &str, mtm: MainThreadMarker) -> Option<String> {
    let alert = alert(title, text, tr("Lưu", "Save"), mtm);
    alert.addButtonWithTitle(&NSString::from_str(tr("Huỷ", "Cancel")));
    let frame = CGRect { origin: CGPoint { x: 0.0, y: 0.0 }, size: CGSize { width: 260.0, height: 24.0 } };
    let field = NSTextField::initWithFrame(NSTextField::alloc(mtm), frame);
    field.setStringValue(&NSString::from_str(name));
    field.setPlaceholderString(Some(&NSString::from_str(tr("Preset của tôi", "My preset"))));
    alert.setAccessoryView(Some(&field));
    alert.window().setInitialFirstResponder(Some(&field));
    (alert.runModal() == NSAlertFirstButtonReturn).then(|| field.stringValue().to_string())
}

fn json_only(panel: &NSSavePanel) {
    // The replacement needs another framework and does the same for a single extension.
    #[allow(deprecated)]
    panel.setAllowedFileTypes(Some(&NSArray::from_retained_slice(&[NSString::from_str("json")])));
}

fn path_of(url: Option<Retained<NSURL>>) -> Option<PathBuf> {
    url?.path().map(|path| PathBuf::from(path.to_string()))
}

pub fn pick_presets_file(mtm: MainThreadMarker) -> Option<PathBuf> {
    NSApplication::sharedApplication(mtm).activate();
    let panel = NSOpenPanel::openPanel(mtm);
    panel.setMessage(Some(&NSString::from_str(tr("Chọn file preset (.json)", "Choose a preset file (.json)"))));
    json_only(&panel);
    (panel.runModal() == NSModalResponseOK).then(|| path_of(panel.URL()))?
}

pub fn pick_place_for_presets(mtm: MainThreadMarker) -> Option<PathBuf> {
    NSApplication::sharedApplication(mtm).activate();
    let panel = NSSavePanel::savePanel(mtm);
    panel.setNameFieldStringValue(&NSString::from_str("NavTune-presets.json"));
    json_only(&panel);
    (panel.runModal() == NSModalResponseOK).then(|| path_of(panel.URL()))?
}
