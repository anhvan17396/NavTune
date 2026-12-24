//! The app icon, drawn from the logo inside the app: `NavTune --app-icon <folder>.iconset`.
//! scripts/make_icon.sh turns the folder into Resources/AppIcon.icns.

use std::path::Path;

use crate::gfx::{Canvas, Gpu};
use crate::ui::theme::Color;

/// What an .iconset holds, each size also at twice the resolution.
const SIZES: [u32; 5] = [16, 32, 128, 256, 512];
/// Apple's grid: a margin of 100 around a body of 824 out of 1024 pixels, corners of 185, a shadow that falls 12 down.
const MARGIN: f32 = 100.0 / 1024.0;
const CORNER: f32 = 185.0 / 824.0;
const SHADOW_DROP: f32 = 12.0 / 1024.0;
const SHADOW_BLUR: f32 = 24.0 / 1024.0;

/// Returns the exit code.
pub fn write(folder: &Path) -> i32 {
    let mut gpu = match Gpu::new() {
        Ok(gpu) => gpu,
        Err(error) => {
            eprintln!("{error}");
            return 1;
        }
    };
    if let Err(error) = std::fs::create_dir_all(folder) {
        eprintln!("Can't create {}: {error}", folder.display());
        return 1;
    }
    for size in SIZES {
        for (pixels, suffix) in [(size, ""), (size * 2, "@2x")] {
            // The logo has fewer, thicker bars when it is small.
            let points = if pixels <= 32 { 32.0 } else { 64.0 };
            // Whole pixels, or the edges blur at small sizes.
            let margin = (pixels as f32 * MARGIN).floor() * points / pixels as f32;
            let scale = pixels as f32 / points;
            let picture = gpu.render_offscreen((points, points), scale, |canvas| draw(canvas, points, margin));
            let file = folder.join(format!("icon_{size}x{size}{suffix}.png"));
            if !picture.is_some_and(|picture| picture.write_png(&file)) {
                eprintln!("Can't write {}", file.display());
                return 1;
            }
        }
    }
    0
}

fn draw(canvas: &mut Canvas, size: f32, margin: f32) {
    let body = size - 2.0 * margin;
    let radius = body * CORNER;
    let (drop, blur) = (size * SHADOW_DROP, size * SHADOW_BLUR);
    canvas.fill_shadow(margin, margin + drop, body, body, radius, blur, Color::rgba(0, 0, 0, 84));
    canvas.draw_logo(margin, margin, body, radius, true);
}
