//! Pictures: album art, app icons and PNG files.

use std::fs;
use std::path::Path;

use objc2::rc::Retained;
use objc2_app_kit::{NSGraphicsContext, NSImage, NSWorkspace};
use objc2_core_foundation::{CFData, CFRetained, CFString, CFURL, CGPoint, CGRect, CGSize};
use objc2_core_graphics::{
    CGBitmapContextCreate, CGBitmapContextCreateImage, CGColorSpace, CGContext, CGImage, CGImageAlphaInfo,
    CGImageByteOrderInfo, CGInterpolationQuality, kCGColorSpaceSRGB,
};
use objc2_foundation::NSString;
use objc2_image_io::{CGImageDestination, CGImageSource};

use crate::gfx::gpu::{Gpu, Texture};
use crate::ui::theme::Color;

/// Side of the sharp cover, enough for the largest place it is shown in.
const COVER_SIZE: usize = 320;
/// Side of the tiny copy the blurred backdrop and the colors come from.
const BLUR_SIZE: usize = 48;

/// Premultiplied BGRA, rows from top to bottom without gaps.
pub struct Pixels {
    pub width: usize,
    pub height: usize,
    pub bgra: Vec<u8>,
}

impl Pixels {
    /// Draws into a new picture. The context counts from the bottom left, as Core Graphics does.
    pub fn draw(width: usize, height: usize, body: impl FnOnce(&CGContext)) -> Option<Self> {
        let mut bgra = vec![0u8; width * height * 4];
        // SAFETY: a constant name defined by Core Graphics.
        let space = CGColorSpace::with_name(Some(unsafe { kCGColorSpaceSRGB }));
        // SAFETY: `bgra` outlives the context and has `height` rows of `width * 4` bytes.
        let context = unsafe {
            CGBitmapContextCreate(
                bgra.as_mut_ptr().cast(),
                width,
                height,
                8,
                width * 4,
                space.as_deref(),
                CGImageAlphaInfo::PremultipliedFirst.0 | CGImageByteOrderInfo::Order32Little.0,
            )
        }?;
        CGContext::set_interpolation_quality(Some(&context), CGInterpolationQuality::High);
        body(&context);
        drop(context);
        Some(Self { width, height, bgra })
    }

    pub fn write_png(&self, path: &Path) -> bool {
        let mut bgra = self.bgra.clone();
        // SAFETY: a constant name defined by Core Graphics; the buffer outlives the context.
        unsafe {
            let space = CGColorSpace::with_name(Some(kCGColorSpaceSRGB));
            let Some(context) = CGBitmapContextCreate(
                bgra.as_mut_ptr().cast(),
                self.width,
                self.height,
                8,
                self.width * 4,
                space.as_deref(),
                CGImageAlphaInfo::PremultipliedFirst.0 | CGImageByteOrderInfo::Order32Little.0,
            ) else {
                return false;
            };
            let url = CFURL::from_file_path(path);
            let destination = url.as_deref().and_then(|url| {
                CGImageDestination::with_url(url, &CFString::from_static_str("public.png"), 1, None)
            });
            match (CGBitmapContextCreateImage(Some(&context)), destination) {
                (Some(image), Some(destination)) => {
                    destination.add_image(&image, None);
                    destination.finalize()
                }
                _ => false,
            }
        }
    }
}

/// The current track's cover: sharp, blurred for backdrops, and its three main colors.
#[derive(Default)]
pub struct AlbumArt {
    revision: Option<u64>,
    pub cover: Option<Texture>,
    pub backdrop: Option<Texture>,
    pub palette: Option<[Color; 3]>,
}

impl Gpu {
    /// Decodes the cover when `revision` changes.
    pub fn sync_album_art(&mut self, revision: u64, file: Option<&[u8]>) -> Option<[Color; 3]> {
        if self.art.revision != Some(revision) {
            self.art = AlbumArt { revision: Some(revision), ..Default::default() };
            if let Some(image) = file.and_then(decode) {
                if let (Some(cover), Some(mut small)) = (square(&image, COVER_SIZE), square(&image, BLUR_SIZE)) {
                    self.art.palette = Some(vibrant_palette(&small));
                    blur(&mut small, 4);
                    self.art.cover = self.upload_picture(&cover);
                    self.art.backdrop = self.upload_picture(&small);
                }
            }
        }
        self.art.palette
    }
}

fn decode(file: &[u8]) -> Option<CFRetained<CGImage>> {
    let data = CFData::from_bytes(file);
    // SAFETY: valid data; Image I/O copes with broken files by returning nothing.
    unsafe { CGImageSource::with_data(&data, None)?.image_at_index(0, None) }
}

/// The middle of the picture, so that wide video thumbnails fill square tiles.
fn square(image: &CGImage, side: usize) -> Option<Pixels> {
    let (width, height) = (CGImage::width(Some(image)) as f64, CGImage::height(Some(image)) as f64);
    if width < 1.0 || height < 1.0 {
        return None;
    }
    let scale = side as f64 / width.min(height);
    let size = CGSize { width: width * scale, height: height * scale };
    let origin = CGPoint { x: (side as f64 - size.width) * 0.5, y: (side as f64 - size.height) * 0.5 };
    Pixels::draw(side, side, |context| {
        CGContext::draw_image(Some(context), CGRect { origin, size }, Some(image));
    })
}

/// The icon Finder shows for an app, `side` pixels wide.
pub fn app_icon(path: &str, side: usize) -> Option<Pixels> {
    // Links, such as the one to Safari, would get an arrow in the corner.
    let path = fs::canonicalize(path).ok()?;
    let icon: Retained<NSImage> =
        NSWorkspace::sharedWorkspace().iconForFile(&NSString::from_str(path.to_str()?));
    Pixels::draw(side, side, |context| {
        let context = NSGraphicsContext::graphicsContextWithCGContext_flipped(context, false);
        NSGraphicsContext::saveGraphicsState_class();
        NSGraphicsContext::setCurrentContext(Some(&context));
        icon.drawInRect(CGRect {
            origin: CGPoint { x: 0.0, y: 0.0 },
            size: CGSize { width: side as f64, height: side as f64 },
        });
        NSGraphicsContext::restoreGraphicsState_class();
    })
}

/// Colors for the ambient glow from three overlapping areas of the cover,
/// weighted by saturation so that gray areas don't dominate.
fn vibrant_palette(pixels: &Pixels) -> [Color; 3] {
    let (w, h) = (pixels.width, pixels.height);
    let zones =
        [(0, w * 2 / 3, 0, h * 2 / 3), (w / 6, w * 5 / 6, h / 6, h * 5 / 6), (w / 3, w, h / 3, h)];
    let mut palette = [Color::BRAND_CYAN, Color::BRAND_INDIGO, Color::BRAND_PURPLE];
    for (color, (x0, x1, y0, y1)) in palette.iter_mut().zip(zones) {
        let (mut red, mut green, mut blue, mut total) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
        for y in y0..y1 {
            for pixel in pixels.bgra[(y * w + x0) * 4..(y * w + x1) * 4].chunks_exact(4) {
                let alpha = pixel[3] as f32 / 255.0;
                if alpha < 0.2 {
                    continue;
                }
                let [b, g, r] = [0, 1, 2].map(|i| pixel[i] as f32 / 255.0 / alpha);
                let (high, low) = (r.max(g).max(b), r.min(g).min(b));
                let saturation = if high > 0.01 { (high - low) / high } else { 0.0 };
                let luminance = 0.299 * r + 0.587 * g + 0.114 * b;
                let weight =
                    0.12 + saturation * saturation * 2.8 * (1.0 - (luminance - 0.5).abs() * 1.4).max(0.15);
                red += r * weight;
                green += g * weight;
                blue += b * weight;
                total += weight;
            }
        }
        if total > 0.1 {
            *color = luminous(red / total, green / total, blue / total);
        }
    }
    palette
}

/// The same hue, saturated and bright enough to glow.
fn luminous(r: f32, g: f32, b: f32) -> Color {
    let (high, low) = (r.max(g).max(b), r.min(g).min(b));
    let range = high - low;
    let hue = if range < 1e-4 {
        240.0 // an indigo tint for grayscale covers
    } else if high == r {
        60.0 * ((g - b) / range).rem_euclid(6.0)
    } else if high == g {
        60.0 * ((b - r) / range + 2.0)
    } else {
        60.0 * ((r - g) / range + 4.0)
    };
    let saturation = if range < 0.05 { 0.35 } else { (range / high * 1.25).clamp(0.45, 0.88) };
    let value = high.clamp(0.55, 0.92);

    let chroma = value * saturation;
    let middle = chroma * (1.0 - ((hue / 60.0).rem_euclid(2.0) - 1.0).abs());
    let base = value - chroma;
    let (r, g, b) = match hue {
        h if h < 60.0 => (chroma, middle, 0.0),
        h if h < 120.0 => (middle, chroma, 0.0),
        h if h < 180.0 => (0.0, chroma, middle),
        h if h < 240.0 => (0.0, middle, chroma),
        h if h < 300.0 => (middle, 0.0, chroma),
        _ => (chroma, 0.0, middle),
    };
    Color { r: r + base, g: g + base, b: b + base, a: 1.0 }
}

/// Three box blurs in each direction, close to a Gaussian.
fn blur(pixels: &mut Pixels, radius: isize) {
    let (w, h) = (pixels.width as isize, pixels.height as isize);
    let window = (radius * 2 + 1) as u32;
    let mut source = pixels.bgra.clone();
    for _ in 0..3 {
        for (dx, dy) in [(1, 0), (0, 1)] {
            for y in 0..h {
                for x in 0..w {
                    let mut sum = [0u32; 4];
                    for offset in -radius..=radius {
                        let sx = (x + dx * offset).clamp(0, w - 1);
                        let sy = (y + dy * offset).clamp(0, h - 1);
                        let at = ((sy * w + sx) * 4) as usize;
                        for (total, byte) in sum.iter_mut().zip(&source[at..at + 4]) {
                            *total += *byte as u32;
                        }
                    }
                    let at = ((y * w + x) * 4) as usize;
                    for (byte, total) in pixels.bgra[at..at + 4].iter_mut().zip(sum) {
                        *byte = (total / window) as u8;
                    }
                }
            }
            source.copy_from_slice(&pixels.bgra);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn filled(bgra: [u8; 4]) -> Pixels {
        Pixels { width: 12, height: 12, bgra: bgra.repeat(144) }
    }

    #[test]
    fn palette_follows_the_cover() {
        for color in vibrant_palette(&filled([20, 30, 220, 255])) {
            assert!(color.r > color.g && color.r > color.b, "red cover gives reddish glow: {color:?}");
        }
        // Grayscale covers get a faint indigo instead of no color at all.
        for color in vibrant_palette(&filled([128, 128, 128, 255])) {
            assert!(color.b > color.r);
        }
    }

    #[test]
    fn blurring_an_even_picture_changes_nothing() {
        let mut pixels = filled([10, 20, 30, 255]);
        blur(&mut pixels, 4);
        assert_eq!(pixels.bgra, filled([10, 20, 30, 255]).bgra);
    }
}
