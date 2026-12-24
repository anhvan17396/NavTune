//! The guide shown on first run.

use navtune_core::model::{AppLanguage, L10n, tr};

use crate::gfx::{FontSpec, TextAlign};
use crate::state::AppState;
use crate::ui::icons::Icon;
use crate::ui::theme::Color;
use crate::ui::widgets::{ButtonStyle, Rect, Ui};

pub fn draw(ui: &mut Ui, state: &mut AppState) {
    let (theme, width, height) = (ui.theme, ui.width, ui.height);
    ui.fill_rect(0.0, 0.0, width, height, theme.smoke_bg);
    let (w, h) = (560.0, 502.0);
    let r = Rect::new((width - w) * 0.5, (height - h) * 0.5, w, h);
    ui.fill_shadow(r.x, r.y + 14.0, r.w, r.h, 16.0, 28.0, Color::rgba(0, 0, 0, 120));
    ui.panel(r, 16.0, theme.card_bg, theme.border_strong);

    let language = !L10n::is_vietnamese() as usize;
    let segments = Rect::new(r.right() - 196.0, r.y + 16.0, 180.0, 30.0);
    if let Some(i) = ui.segmented(segments, &["Tiếng Việt", "English"], language, true) {
        state.set_language([AppLanguage::Vietnamese, AppLanguage::English][i]);
    }

    let (center, top) = (r.center().0, r.y + 36.0);
    let accent = Color::BRAND_ACCENT;
    ui.fill_radial_glow(center, top + 44.0, 90.0, 84.0, accent.with_alpha(0.42), accent.with_alpha(0.0));
    ui.draw_brand_icon(center - 38.0, top, 76.0, true);
    let line = |y: f32, h: f32| Rect::new(r.x + 24.0, y, r.w - 48.0, h);
    let title = tr("Chào mừng đến với NavTune", "Welcome to NavTune");
    ui.text(title, line(top + 86.0, 34.0), FontSpec::ui(24.0, 700), theme.text_primary, TextAlign::Center);
    let subtitle =
        tr("Âm thanh hay hơn cho mọi thứ anh nghe trên Mac.", "Better sound for everything you hear on your Mac.");
    ui.text(subtitle, line(top + 120.0, 22.0), FontSpec::ui(13.0, 400), theme.text_secondary, TextAlign::Center);

    let features = [
        (
            Icon::Equalizer,
            tr("EQ đồ hoạ, EQ tham số và 24 preset", "Graphic and parametric EQ, 24 presets"),
            tr(
                "Bolero, V-Pop, Rock, EDM, Jazz… hoặc để NavTune tự chọn theo nội dung.",
                "Bolero, V-Pop, Rock, EDM, Jazz… or let NavTune pick by content.",
            ),
        ),
        (
            Icon::Effects,
            tr("Hiệu ứng thời gian thực", "Real-time effects"),
            tr(
                "Bass, độ trong, giọng hát, không gian 3D và tăng âm lượng không vỡ tiếng.",
                "Bass, clarity, vocals, 3D space and louder sound without clipping.",
            ),
        ),
        (
            Icon::Apps,
            tr("Riêng cho từng ứng dụng và thiết bị", "Per app and per device"),
            tr(
                "Chrome một kiểu, Spotify một kiểu; AirPods và loa nhớ cài đặt riêng.",
                "Chrome one way, Spotify another; AirPods and speakers keep their own.",
            ),
        ),
    ];
    let mut y = top + 160.0;
    for (icon, title, detail) in features {
        ui.icon_badge(icon, r.x + 44.0, y, 34.0);
        let text = Rect::new(r.x + 92.0, y - 1.0, r.w - 130.0, 19.0);
        ui.label(title, text, 13.5, 600, theme.text_primary);
        ui.label(detail, Rect { y: y + 18.0, h: 18.0, ..text }, 12.0, 400, theme.text_secondary);
        y += 49.0;
    }

    let note = Rect::new(r.x + 28.0, y + 4.0, r.w - 56.0, 72.0);
    ui.panel(note, 10.0, theme.inset_bg, theme.border);
    ui.icon(Icon::Shield, Rect::new(note.x + 12.0, note.y + 13.0, 20.0, 20.0), 16.0, accent);
    let text = tr(
        "Ở bước tiếp theo, macOS sẽ hỏi quyền ghi âm thanh hệ thống. Anh bấm “Cho phép” để NavTune nhận được âm thanh. Âm thanh chỉ xử lý trên máy, không ghi lại và không gửi đi đâu.",
        "Next, macOS will ask for system audio recording permission. Click “Allow” so NavTune can receive sound. Audio is processed only on your Mac, never recorded or sent anywhere.",
    );
    ui.paragraph(text, Rect::new(note.x + 42.0, note.y + 12.0, note.w - 56.0, 58.0), 12.0, theme.text_secondary);

    let start = Rect::new(center - 105.0, r.bottom() - 52.0, 210.0, 38.0);
    if ui.button(start, tr("Bắt đầu sử dụng", "Get started"), None, ButtonStyle::Primary, true) {
        state.complete_onboarding();
    }
}
