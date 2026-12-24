//! The main menu, the menu behind the menu bar icon, and dropdown menus.

use std::cell::Cell;

use navtune_core::model::tr;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject, NSObjectProtocol, Sel};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSControlStateValueOff, NSControlStateValueOn, NSEventModifierFlags, NSMenu, NSMenuItem, NSView,
};
use objc2_foundation::{NSPoint, NSString};

use super::delegate::Delegate;
use crate::state::AppState;
use crate::ui::widgets::{Choice, Rect};

/// What the items of the main menu and of the menu bar icon do. Stored as the item's tag.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    OpenWindow,
    OpenSettings,
    ToggleMini,
    ToggleOn,
    ToggleOriginal,
    ToggleAutoPreset,
    PlayPause,
    PreviousTrack,
    NextTrack,
}

impl Command {
    const ALL: [Self; 9] = [
        Self::OpenWindow,
        Self::OpenSettings,
        Self::ToggleMini,
        Self::ToggleOn,
        Self::ToggleOriginal,
        Self::ToggleAutoPreset,
        Self::PlayPause,
        Self::PreviousTrack,
        Self::NextTrack,
    ];

    /// `None` for the items that belong to macOS.
    pub fn of(item: &NSMenuItem) -> Option<Self> {
        (item.action() == Some(sel!(runCommand:))).then(|| Self::ALL[item.tag() as usize])
    }

    fn title(self) -> &'static str {
        match self {
            Self::OpenWindow => tr("Mở NavTune", "Open NavTune"),
            Self::OpenSettings => tr("Cài đặt…", "Settings…"),
            Self::ToggleMini => tr("Màn hình nhỏ phát nhạc", "Floating mini player"),
            Self::ToggleOn => tr("Bật NavTune", "NavTune on"),
            Self::ToggleOriginal => tr("Nghe bản gốc (so sánh)", "Original sound (compare)"),
            Self::ToggleAutoPreset => tr("Tự chọn preset theo nội dung", "Auto preset by content"),
            Self::PlayPause => tr("Phát / Tạm dừng", "Play / Pause"),
            Self::PreviousTrack => tr("Bài trước", "Previous track"),
            Self::NextTrack => tr("Bài tiếp theo", "Next track"),
        }
    }
}

fn item(title: &str, action: Option<Sel>, key: &str, mtm: MainThreadMarker) -> Retained<NSMenuItem> {
    let (title, key) = (NSString::from_str(title), NSString::from_str(key));
    // SAFETY: every action used here takes the sender as its only argument.
    unsafe { NSMenuItem::initWithTitle_action_keyEquivalent(NSMenuItem::alloc(mtm), &title, action, &key) }
}

fn command_item(command: Command, key: &str, target: &Delegate) -> Retained<NSMenuItem> {
    let item = item(command.title(), Some(sel!(runCommand:)), key, target.mtm());
    item.setTag(command as isize);
    // SAFETY: the delegate lives as long as the app.
    unsafe { item.setTarget(Some(target)) };
    item
}

fn submenu(menu: &NSMenu, title: &str, items: &[Retained<NSMenuItem>], mtm: MainThreadMarker) -> Retained<NSMenu> {
    let title = NSString::from_str(title);
    let child = NSMenu::initWithTitle(NSMenu::alloc(mtm), &title);
    for item in items {
        child.addItem(item);
    }
    let parent = NSMenuItem::new(mtm);
    parent.setTitle(&title);
    parent.setSubmenu(Some(&child));
    menu.addItem(&parent);
    child
}

/// Returns the menu bar's menu and the part that lists the windows.
pub fn main_menu(target: &Delegate) -> (Retained<NSMenu>, Retained<NSMenu>) {
    let mtm = target.mtm();
    let menu = NSMenu::new(mtm);
    let line = || NSMenuItem::separatorItem(mtm);
    let shifted = |item: Retained<NSMenuItem>| {
        item.setKeyEquivalentModifierMask(NSEventModifierFlags::Command | NSEventModifierFlags::Shift);
        item
    };
    let app = [
        item(tr("Giới thiệu NavTune", "About NavTune"), Some(sel!(orderFrontStandardAboutPanel:)), "", mtm),
        line(),
        command_item(Command::OpenSettings, ",", target),
        line(),
        item(tr("Ẩn NavTune", "Hide NavTune"), Some(sel!(hide:)), "h", mtm),
        line(),
        item(tr("Thoát NavTune", "Quit NavTune"), Some(sel!(terminate:)), "q", mtm),
    ];
    submenu(&menu, "NavTune", &app, mtm);
    // Text fields in dialogs get their shortcuts from here.
    let edit = [
        item(tr("Hoàn tác", "Undo"), Some(sel!(undo:)), "z", mtm),
        shifted(item(tr("Làm lại", "Redo"), Some(sel!(redo:)), "z", mtm)),
        line(),
        item(tr("Cắt", "Cut"), Some(sel!(cut:)), "x", mtm),
        item(tr("Sao chép", "Copy"), Some(sel!(copy:)), "c", mtm),
        item(tr("Dán", "Paste"), Some(sel!(paste:)), "v", mtm),
        item(tr("Chọn tất cả", "Select All"), Some(sel!(selectAll:)), "a", mtm),
    ];
    submenu(&menu, tr("Sửa", "Edit"), &edit, mtm);
    let sound = [
        command_item(Command::ToggleOn, "", target),
        command_item(Command::ToggleOriginal, "b", target),
        command_item(Command::ToggleAutoPreset, "", target),
        line(),
        command_item(Command::PlayPause, "", target),
        command_item(Command::PreviousTrack, "\u{F702}", target),
        command_item(Command::NextTrack, "\u{F703}", target),
    ];
    submenu(&menu, tr("Âm thanh", "Sound"), &sound, mtm);
    let window = [
        item(tr("Thu nhỏ", "Minimize"), Some(sel!(performMiniaturize:)), "m", mtm),
        item(tr("Đóng", "Close"), Some(sel!(performClose:)), "w", mtm),
        line(),
        shifted(command_item(Command::ToggleMini, "m", target)),
        command_item(Command::OpenWindow, "0", target),
    ];
    let windows = submenu(&menu, tr("Cửa sổ", "Window"), &window, mtm);
    (menu, windows)
}

/// The menu for a right click on the menu bar icon.
pub fn status_menu(target: &Delegate, state: &AppState) -> Retained<NSMenu> {
    let mtm = target.mtm();
    let menu = NSMenu::new(mtm);
    menu.addItem(&command_item(Command::OpenWindow, "", target));
    menu.addItem(&command_item(Command::ToggleMini, "", target));
    menu.addItem(&NSMenuItem::separatorItem(mtm));
    menu.addItem(&command_item(Command::ToggleOn, "", target));
    menu.addItem(&command_item(Command::ToggleOriginal, "", target));
    let presets: Vec<_> = state
        .all_presets()
        .map(|preset| {
            let item = item(preset.display_name(), Some(sel!(applyPreset:)), "", mtm);
            item.setState(on_or_off(preset.id == state.sound.preset_id));
            let id = NSString::from_str(&preset.id);
            // SAFETY: `applyPreset:` expects a string, and the delegate lives as long as the app.
            unsafe {
                item.setRepresentedObject(Some(&id));
                item.setTarget(Some(target));
            }
            item
        })
        .collect();
    submenu(&menu, "Preset", &presets, mtm);
    menu.addItem(&command_item(Command::ToggleAutoPreset, "", target));
    menu.addItem(&NSMenuItem::separatorItem(mtm));
    menu.addItem(&item(tr("Thoát NavTune", "Quit NavTune"), Some(sel!(terminate:)), "", mtm));
    menu
}

pub fn on_or_off(is_on: bool) -> isize {
    if is_on { NSControlStateValueOn } else { NSControlStateValueOff }
}

define_class!(
    /// Remembers which item of a menu was clicked.
    // SAFETY: NSObject has no requirements for subclasses, and `Picker` does not implement `Drop`.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Cell<Option<usize>>]
    struct Picker;

    impl Picker {
        #[unsafe(method(pick:))]
        fn pick(&self, item: &NSMenuItem) {
            self.ivars().set(Some(item.tag() as usize));
        }
    }

    unsafe impl NSObjectProtocol for Picker {}
);

/// Opens a menu below `anchor` and waits. Returns the index of the clicked choice.
pub fn pick(choices: &[Choice], view: &NSView, anchor: Rect) -> Option<usize> {
    let mtm = view.mtm();
    let picker = Picker::alloc(mtm).set_ivars(Cell::new(None));
    // SAFETY: NSObject's initializer.
    let picker: Retained<Picker> = unsafe { msg_send![super(picker), init] };
    let menu = NSMenu::new(mtm);
    menu.setAutoenablesItems(false);
    menu.setMinimumWidth(anchor.w as f64);
    for (i, choice) in choices.iter().enumerate() {
        if choice.starts_group {
            menu.addItem(&NSMenuItem::separatorItem(mtm));
        }
        let item = item(&choice.label, Some(sel!(pick:)), "", mtm);
        item.setTag(i as isize);
        item.setState(on_or_off(choice.is_selected));
        let target: &AnyObject = &picker;
        // SAFETY: `picker` lives until the menu has closed.
        unsafe { item.setTarget(Some(target)) };
        menu.addItem(&item);
    }
    let place = NSPoint { x: anchor.x as f64, y: anchor.bottom() as f64 + 5.0 };
    menu.popUpMenuPositioningItem_atLocation_inView(None, place, Some(view));
    picker.ivars().get()
}
