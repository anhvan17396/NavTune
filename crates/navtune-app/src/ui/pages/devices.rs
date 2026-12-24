//! The devices page: where sound goes and how it gets there.

use navtune_core::audio::LatencyMode;
use navtune_core::model::tr;

use crate::format;
use crate::state::AppState;
use crate::ui::icons::Icon;
use crate::ui::theme::Color;
use crate::ui::widgets::{Rect, Ui};

const GAP: f32 = 14.0;
const ROW: f32 = 34.0;

pub fn draw(ui: &mut Ui, state: &mut AppState, x: f32, mut y: f32, w: f32) -> f32 {
    let theme = ui.theme;
    let left_width = (w - GAP) * 0.56;
    let right_width = w - GAP - left_width;
    let heading = |ui: &mut Ui, text: &str, card: Rect| {
        let r = Rect::new(card.x + 14.0, card.y + 10.0, card.w - 28.0, 24.0);
        ui.label(text, r, 13.5, 600, theme.text_primary);
    };

    // Which device to use.
    let height = ((state.devices.len() + 1) as f32 * ROW + 48.0).max(182.0);
    let card = Rect::new(x, y, left_width, height);
    ui.card(card);
    heading(ui, tr("Phát âm thanh qua", "Play sound through"), card);
    let preferred = state.config.preferred_device_id.clone();
    let mut row = Rect::new(card.x + 8.0, card.y + 40.0, card.w - 16.0, 32.0);
    let mut picked = None;
    let follow = tr("Theo thiết bị mặc định của macOS", "Follow the macOS default device");
    if draw_device(ui, row, preferred.is_none(), Icon::Settings, follow, "", false) {
        picked = Some(None);
    }
    for device in &state.devices {
        row.y += ROW;
        let is_selected = preferred.as_deref() == Some(&device.id);
        let has_sound = state.config.per_device_profiles && state.has_saved_sound(&device.id);
        let kind = format::connection(Some(device));
        if draw_device(ui, row, is_selected, Icon::for_device(Some(device)), &device.name, kind, has_sound) {
            picked = Some(Some(device.id.clone()));
        }
    }

    // What is used now.
    let card = Rect::new(x + left_width + GAP, y, right_width, height);
    ui.card(card);
    heading(ui, tr("Đang dùng", "In use"), card);
    let facts = [
        (tr("Thiết bị", "Device"), state.active_device_name().to_string()),
        (tr("Kết nối", "Connection"), format::connection(state.active_device.as_ref()).to_string()),
        (tr("Tần số", "Sample rate"), state.sample_rate_text()),
        (tr("Độ trễ thêm", "Added delay"), state.latency_text()),
        (tr("Trạng thái", "Status"), state.status_text().to_string()),
    ];
    for (i, (name, value)) in facts.iter().enumerate() {
        let line = Rect::new(card.x + 14.0, card.y + 42.0 + i as f32 * 26.0, 84.0, 22.0);
        ui.label(name, line, 12.0, 400, theme.text_secondary);
        let value_rect = Rect { x: card.x + 100.0, w: card.w - 114.0, ..line };
        ui.label(value, value_rect, 12.0, 500, theme.text_primary);
    }
    y += height + GAP;
    if let Some(device_id) = picked {
        state.set_preferred_device(device_id);
    }

    let card = Rect::new(x, y, left_width, 114.0);
    ui.card(card);
    heading(ui, tr("Nhớ cài đặt riêng cho từng thiết bị", "Remember settings per device"), card);
    if ui.switch(card.right() - 56.0, card.y + 11.0, state.config.per_device_profiles, true) {
        state.set_per_device_profiles(!state.config.per_device_profiles);
    }
    let detail = tr(
        "Ví dụ: AirPods dùng preset “Tăng Bass”, loa ngoài dùng “Gốc”. NavTune tự đổi khi anh kết nối thiết bị khác.",
        "For example: AirPods on “Bass Boost”, speakers on “Flat”. NavTune switches when you change devices.",
    );
    ui.paragraph(detail, Rect::new(card.x + 14.0, card.y + 46.0, card.w - 28.0, 60.0), 12.0, theme.text_secondary);

    let card = Rect::new(x + left_width + GAP, y, right_width, 114.0);
    ui.card(card);
    heading(ui, tr("Độ trễ xử lý", "Processing delay"), card);
    let modes = [
        (LatencyMode::Low, tr("Thấp", "Low"), tr("Cho chơi game, xem phim.", "For games and movies.")),
        (LatencyMode::Balanced, tr("Cân bằng", "Balanced"), tr(
            "Hợp với hầu hết thiết bị.",
            "Suits most devices.",
        )),
        (LatencyMode::Safe, tr("An toàn", "Safe"), tr(
            "Nếu nghe rè, lụp bụp khi máy chạy nặng.",
            "If sound crackles while the Mac is busy.",
        )),
    ];
    let current = modes.iter().position(|(mode, ..)| *mode == state.config.latency).unwrap_or(1);
    let segments = Rect::new(card.x + 14.0, card.y + 44.0, card.w - 28.0, 32.0);
    if let Some(i) = ui.segmented(segments, &modes.map(|(_, title, _)| title), current, true) {
        state.set_latency(modes[i].0);
    }
    let hint = Rect::new(card.x + 14.0, card.y + 84.0, card.w - 28.0, 20.0);
    ui.label(modes[current].2, hint, 11.0, 400, theme.text_muted);
    y += card.h + GAP;

    if state.active_device.as_ref().is_some_and(|d| d.is_bluetooth()) {
        let text = tr(
            "Bluetooth: Mac nén âm thanh bằng AAC hoặc SBC, NavTune không thay đổi được chuẩn này. NavTune chỉnh âm trước khi nén nên nghe rõ, ấm và chắc hơn, nhưng không khôi phục chi tiết đã mất do nén.",
            "Bluetooth: Macs compress audio with AAC or SBC, which NavTune can't change. NavTune shapes the sound before compression, so it is clearer and fuller, but it can't restore lost detail.",
        );
        let card = Rect::new(x, y, w, 62.0);
        ui.card(card);
        ui.paragraph(text, Rect::new(x + 14.0, y + 14.0, w - 28.0, 36.0), 12.0, theme.text_secondary);
        y += card.h + GAP;
    }
    y - GAP
}

/// Returns true when clicked. A star marks devices with their own saved sound.
fn draw_device(ui: &mut Ui, r: Rect, is_selected: bool, icon: Icon, name: &str, kind: &str, has_sound: bool) -> bool {
    let theme = ui.theme;
    let hovered = ui.hover(r, true);
    if hovered {
        ui.fill_rrect(r.x, r.y, r.w, r.h, 7.0, theme.control_bg);
    }
    let (x, y) = (r.x + 14.0, r.center().1);
    if is_selected {
        ui.fill_brand_circle(x, y, 7.5);
        ui.fill_circle(x, y, 3.0, Color::WHITE);
    } else {
        ui.stroke_circle(x, y, 7.0, theme.border_strong, 1.5);
    }
    ui.icon(icon, Rect::new(r.x + 28.0, r.y, 20.0, r.h), 13.5, Color::BRAND_ACCENT);

    let mut right = r.right() - 6.0;
    if has_sound {
        ui.icon(Icon::StarFilled, Rect::new(right - 14.0, r.y, 14.0, r.h), 10.5, Color::BRAND_ACCENT);
        right -= 20.0;
    }
    let kind_width = ui.text_width(kind, 11.0, 400, 120.0);
    ui.label(kind, Rect::new(right - kind_width, r.y, kind_width + 2.0, r.h), 11.0, 400, theme.text_muted);
    let name_rect = Rect::new(r.x + 52.0, r.y, right - kind_width - r.x - 62.0, r.h);
    ui.label(name, name_rect, 12.5, if is_selected { 600 } else { 400 }, theme.text_primary);
    hovered && ui.input.pressed
}
