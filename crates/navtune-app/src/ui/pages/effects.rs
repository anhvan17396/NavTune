//! The effects page: seven sliders and one button that sets them all.

use navtune_core::model::tr;

use crate::format;
use crate::state::{AppState, Effect};
use crate::ui::icons::Icon;
use crate::ui::widgets::{ButtonStyle, Id, Rect, Ui};

const GAP: f32 = 12.0;
const HEIGHT: f32 = 126.0;

pub fn draw(ui: &mut Ui, state: &mut AppState, x: f32, y: f32, w: f32) -> f32 {
    let width = (w - GAP) * 0.5;
    let cell = |i: usize| {
        Rect::new(x + (i % 2) as f32 * (width + GAP), y + (i / 2) as f32 * (HEIGHT + GAP), width, HEIGHT)
    };
    let effects = [
        (Effect::Bass, Icon::Bass, "Bass", tr(
            "Tăng hoặc giảm âm trầm chắc lực, dưới khoảng 90 Hz.",
            "Boost or cut deep punchy lows, below about 90 Hz.",
        )),
        (Effect::Clarity, Icon::Effects, tr("Độ trong", "Clarity"), tr(
            "Làm tiếng sáng, thoáng và tách bạch chi tiết (trên 9 kHz).",
            "Brighter, airier, more detailed highs (above 9 kHz).",
        )),
        (Effect::Vocal, Icon::Microphone, tr("Giọng hát nổi bật", "Vocal presence"), tr(
            "Đưa giọng ca sĩ và lời thoại lên rõ nét, giảm ù đục dải trung trầm.",
            "Brings vocals and speech forward cleanly while reducing low-mid mud.",
        )),
        (Effect::Warmth, Icon::Warmth, tr("Độ ấm Analog", "Analog warmth"), tr(
            "Thêm hài âm đèn mượt mà và chiều sâu bass cho loa, tai nghe.",
            "Adds silky tube harmonics and perceived sub-bass depth.",
        )),
        (Effect::Width, Icon::Space, tr("Không gian 3D", "3D space"), tr(
            "Mở rộng âm trường stereo nhưng vẫn giữ bass tập trung, chắc gọn.",
            "Widens the stereo stage while keeping sub-bass tight and centered.",
        )),
        (Effect::Loudness, Icon::Dial, tr("Cân bằng âm lượng", "Volume leveler"), tr(
            "Cân bằng độ to theo cảm nhận tai người giữa các bài hát và video.",
            "Evens out quiet and loud tracks the way the ear hears them.",
        )),
        (Effect::Boost, Icon::Volume, tr("Tăng âm lượng", "Volume boost"), tr(
            "Khuếch đại to hơn mức máy với bộ giới hạn mềm, không vỡ tiếng.",
            "Louder than the system maximum, with a soft limiter against clipping.",
        )),
    ];
    for (i, (effect, icon, title, detail)) in effects.into_iter().enumerate() {
        draw_effect(ui, state, cell(i), effect, icon, title, detail);
    }
    draw_studio(ui, state, cell(effects.len()));
    cell(effects.len()).bottom()
}

fn draw_effect(
    ui: &mut Ui,
    state: &mut AppState,
    r: Rect,
    effect: Effect,
    icon: Icon,
    title: &str,
    detail: &str,
) {
    let theme = ui.theme;
    let enabled = state.is_on();
    let value = state.effect(effect);
    ui.card(r);
    ui.icon_badge(icon, r.x + 14.0, r.y + 12.0, 26.0);
    let color = if enabled { theme.text_primary } else { theme.text_muted };
    ui.label(title, Rect::new(r.x + 48.0, r.y + 12.0, r.w - 128.0, 26.0), 13.5, 600, color);
    let text = if effect.is_in_decibels() { format::decibels(value) } else { format::percent(value) };
    ui.pill(Rect::new(r.right() - 76.0, r.y + 14.0, 62.0, 22.0), &text);
    let slider = Rect::new(r.x + 12.0, r.y + 49.0, r.w - 24.0, 22.0);
    if let Some(value) = ui.slider(Id::Effect(effect), slider, value, effect.range(), enabled) {
        state.set_effect(effect, value);
    }
    ui.paragraph(detail, Rect::new(r.x + 14.0, r.y + 79.0, r.w - 28.0, 38.0), 11.5, theme.text_secondary);
}

fn draw_studio(ui: &mut Ui, state: &mut AppState, r: Rect) {
    let theme = ui.theme;
    let enabled = state.is_on();
    ui.card(r);
    ui.icon_badge(Icon::Tips, r.x + 14.0, r.y + 12.0, 26.0);
    let title = tr("Tối ưu nhanh 1 chạm", "1-click studio tuning");
    ui.label(title, Rect::new(r.x + 48.0, r.y + 12.0, r.w - 64.0, 26.0), 13.5, 600, theme.text_primary);
    let detail = tr(
        "Bộ hiệu ứng nghe nhạc giàu chi tiết: bass +2.5, độ trong +2, giọng hát 40%, độ ấm 35%, 3D 120%.",
        "A balanced studio profile: bass +2.5, clarity +2, vocals 40%, warmth 35%, 3D 120%.",
    );
    ui.paragraph(detail, Rect::new(r.x + 14.0, r.y + 45.0, r.w - 28.0, 36.0), 11.2, theme.text_secondary);
    let y = r.bottom() - 38.0;
    let enhance = Rect::new(r.x + 14.0, y, r.w - 126.0, 28.0);
    let label = tr("Âm thanh Studio", "Studio Enhance");
    if ui.button(enhance, label, Icon::Effects, ButtonStyle::Primary, enabled) {
        state.apply_studio_enhance();
    }
    let reset = Rect::new(r.right() - 104.0, y, 90.0, 28.0);
    if ui.button(reset, tr("Đặt lại", "Reset"), Icon::Reset, ButtonStyle::Secondary, enabled) {
        state.reset_effects();
    }
}
