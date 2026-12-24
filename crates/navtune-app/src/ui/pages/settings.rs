//! The settings page.

use navtune_core::model::{AppLanguage, tr};

use crate::gfx::FontSpec;
use crate::state::{AppState, VERSION};
use crate::ui::UiAction;
use crate::ui::icons::Icon;
use crate::ui::mini_player::VISUALIZERS;
use crate::ui::theme::{Color, ThemeStyle};
use crate::ui::widgets::{ButtonStyle, Choice, Id, Rect, Ui};

const ROW: f32 = 44.0;

/// A titled card with one setting per row.
struct Section {
    card: Rect,
    next_row: f32,
}

impl Section {
    fn new(ui: &mut Ui, title: &str, x: f32, y: f32, w: f32, rows: usize) -> Self {
        let color = ui.theme.text_secondary;
        ui.label(title, Rect::new(x + 2.0, y, 300.0, 20.0), 12.5, 600, color);
        let card = Rect::new(x, y + 24.0, w, rows as f32 * ROW);
        ui.card(card);
        Self { card, next_row: card.y }
    }

    /// Returns the row, for a control at its right end.
    fn row(&mut self, ui: &mut Ui, title: &str) -> Rect {
        let r = Rect::new(self.card.x + 16.0, self.next_row, self.card.w - 32.0, ROW);
        self.next_row += ROW;
        if r.y > self.card.y {
            ui.separator(r.x, r.right(), r.y);
        }
        let color = ui.theme.text_primary;
        ui.label(title, Rect { w: r.w - 60.0, ..r }, 13.0, 400, color);
        r
    }

    fn switch(&mut self, ui: &mut Ui, title: &str, is_on: bool) -> bool {
        let r = self.row(ui, title);
        ui.switch(r.right() - 42.0, r.y + 11.0, is_on, true)
    }

    /// `choices` are pairs of id and title.
    fn menu(&mut self, ui: &mut Ui, title: &str, id: Id, choices: &[(&str, &str)], current: &str) -> Option<String> {
        let r = self.row(ui, title);
        let label = choices.iter().find(|(id, _)| *id == current).or(choices.first()).map_or("", |c| c.1);
        ui.dropdown(id, Rect::new(r.right() - 210.0, r.y + 7.0, 210.0, 30.0), label, true, || {
            choices.iter().map(|(id, title)| Choice::new(*id, *title, *id == current)).collect()
        })
    }

    fn end(self) -> f32 {
        self.card.bottom() + 12.0
    }
}

pub fn draw(ui: &mut Ui, state: &mut AppState, x: f32, mut y: f32, w: f32) -> (f32, Option<UiAction>) {
    let theme = ui.theme;
    let mut action = None;

    let mut section = Section::new(ui, tr("Chung", "General"), x, y, w, 4);
    let languages = AppLanguage::ALL.map(|l| (l.code(), l.title()));
    let current = AppLanguage::parse(&state.config.language).code();
    if let Some(code) = section.menu(ui, tr("Ngôn ngữ", "Language"), Id::Language, &languages, current) {
        state.set_language(AppLanguage::parse(&code));
    }
    if section.switch(ui, tr("Khởi động cùng máy", "Launch at login"), state.launches_at_login) {
        action = Some(UiAction::ToggleLaunchAtLogin);
    }
    if section.switch(ui, tr("Hiện biểu tượng trên Dock", "Show in Dock"), state.config.show_in_dock) {
        state.set_show_in_dock(!state.config.show_in_dock);
    }
    let row = section.row(ui, tr("Quyền ghi âm thanh hệ thống", "System audio recording permission"));
    let button = Rect::new(row.right() - 210.0, row.y + 7.0, 210.0, 30.0);
    let label = tr("Mở Cài đặt quyền riêng tư", "Open Privacy Settings");
    if ui.button(button, label, None, ButtonStyle::Secondary, true) {
        action = Some(UiAction::OpenPrivacySettings);
    }
    y = section.end();

    let mini_button = Rect::new(x + w - 160.0, y - 3.0, 160.0, 26.0);
    let label = tr("Mở màn hình nhỏ", "Open mini player");
    if ui.button(mini_button, label, Icon::MiniPlayer, ButtonStyle::Ghost, true) {
        action = Some(UiAction::ToggleMiniPlayer);
    }
    let mut section = Section::new(ui, tr("Giao diện và phát nhạc", "Appearance and now playing"), x, y, w, 6);
    let styles = ThemeStyle::ALL.map(|s| (s.code(), s.title()));
    let title = tr("Phong cách giao diện", "Interface style");
    if let Some(code) = section.menu(ui, title, Id::Style, &styles, state.theme_style().code()) {
        state.set_theme_style(ThemeStyle::parse(&code));
    }
    let row = section.row(ui, tr("Kiểu màn hình nhỏ", "Mini player style"));
    let arts = [
        ("vinyl", tr("Đĩa than xoay", "Spinning vinyl")),
        ("card", tr("Ảnh bo góc", "Cover card")),
        ("video", tr("Video trực tiếp", "Live video")),
    ];
    let current = arts.iter().position(|(id, _)| *id == state.config.mini_art_style).unwrap_or(0);
    let segments = Rect::new(row.right() - 318.0, row.y + 7.0, 318.0, 30.0);
    if let Some(i) = ui.segmented(segments, &arts.map(|(_, title)| title), current, true) {
        state.set_mini_art_style(arts[i].0);
    }
    let visualizers = VISUALIZERS.map(|(id, vi, en)| (id, tr(vi, en)));
    let title = tr("Kiểu sóng nhạc trên màn hình nhỏ", "Mini player visualizer");
    let current = state.config.mini_visualizer_style.clone();
    if let Some(id) = section.menu(ui, title, Id::Visualizer, &visualizers, &current) {
        state.set_mini_visualizer(&id);
    }
    let title = tr("Màn hình nhỏ dạng dọc, sóng nhạc lớn hơn", "Portrait mini player with a larger visualizer");
    if section.switch(ui, title, state.config.mini_portrait) {
        state.set_mini_portrait(!state.config.mini_portrait);
    }
    let title = tr("Nền động: ảnh bìa mờ và màu theo bài hát", "Moving background: blurred cover and its colors");
    if section.switch(ui, title, state.config.dynamic_background) {
        state.set_dynamic_background(!state.config.dynamic_background);
    }
    let title = tr(
        "Tự hiện màn hình nhỏ khi Spotify, YouTube… phát nhạc",
        "Show the mini player when Spotify, YouTube… start playing",
    );
    if section.switch(ui, title, state.config.auto_mini_player) {
        state.set_auto_mini_player(!state.config.auto_mini_player);
    }
    y = section.end();

    let note = Rect::new(x, y, w, 50.0);
    ui.card(note);
    ui.icon(Icon::Shield, Rect::new(x + 14.0, y, 22.0, note.h), 16.5, Color::BRAND_ACCENT);
    let text = tr(
        "Âm thanh chỉ được xử lý ngay trên máy, không ghi lại và không gửi đi đâu. NavTune không cài driver và không cần quyền quản trị.",
        "Audio is processed only on this Mac, never recorded or sent anywhere. NavTune installs no driver and needs no administrator rights.",
    );
    let spec = FontSpec::ui_wrap(11.5, 400);
    ui.text(text, Rect::new(x + 46.0, y + 6.0, w - 62.0, 38.0), spec, theme.text_secondary, crate::gfx::TextAlign::Left);
    y = note.bottom() + 12.0;

    let title = tr("Dữ liệu và công cụ", "Data and tools");
    ui.label(title, Rect::new(x + 2.0, y, 300.0, 20.0), 12.5, 600, theme.text_secondary);
    let card = Rect::new(x, y + 24.0, w, 88.0);
    ui.card(card);
    let width = (w - 38.0) * 0.5;
    let cell = |i: usize| {
        Rect::new(x + 14.0 + (i % 2) as f32 * (width + 10.0), card.y + 10.0 + (i / 2) as f32 * 38.0, width, 30.0)
    };
    let buttons = [
        (tr("Xem lại hướng dẫn ban đầu", "Show the welcome guide again"), None),
        (tr("Mở cài đặt âm thanh của Mac", "Open Sound settings"), Some(UiAction::OpenSoundSettings)),
        (tr("Mở thư mục nhật ký", "Open the log folder"), Some(UiAction::OpenLogFolder)),
        (tr("Khôi phục âm thanh mặc định…", "Reset sound settings…"), Some(UiAction::ConfirmSoundReset)),
    ];
    for (i, (label, wanted)) in buttons.into_iter().enumerate() {
        if ui.button(cell(i), label, None, ButtonStyle::Secondary, true) {
            state.welcome_requested |= wanted.is_none();
            action = wanted;
        }
    }
    y = card.bottom() + 12.0;

    let card = Rect::new(x, y, w, 74.0);
    ui.card(card);
    ui.draw_brand_icon(x + 16.0, y + 13.0, 48.0, true);
    ui.label("NavTune", Rect::new(x + 78.0, y + 10.0, 200.0, 22.0), 16.5, 700, theme.text_primary);
    let version = format!("{} {VERSION}", tr("Phiên bản", "Version"));
    ui.label(&version, Rect::new(x + 78.0, y + 32.0, 320.0, 17.0), 12.0, 500, theme.text_secondary);
    let family = tr("Ứng dụng miễn phí thuộc hệ sinh thái navtools.vn.", "A free app from the navtools.vn family.");
    ui.label(family, Rect::new(x + 78.0, y + 49.0, 360.0, 15.0), 11.0, 400, theme.text_muted);
    let link = Rect::new(card.right() - 134.0, y + 21.0, 118.0, 32.0);
    if ui.button(link, "navtools.vn", Icon::Globe, ButtonStyle::Secondary, true) {
        action = Some(UiAction::OpenWebsite);
    }
    (card.bottom(), action)
}
