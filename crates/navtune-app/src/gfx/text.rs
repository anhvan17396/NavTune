//! Lays out and rasterizes text with Core Text. Each distinct piece of text is drawn once into a shared texture,
//! as a mask that any color can be poured through; text with emoji is kept as a picture instead.

use std::collections::HashMap;

use objc2_app_kit::{
    NSFont, NSFontWeight, NSFontWeightBold, NSFontWeightMedium, NSFontWeightRegular, NSFontWeightSemibold,
};
use objc2_core_foundation::{
    CFAttributedString, CFBoolean, CFDictionary, CFRange, CFRetained, CFString, CFType,
};
use objc2_core_graphics::{CGBitmapContextCreate, CGColorSpace, CGContext, CGImageAlphaInfo, CGImageByteOrderInfo};
use objc2_core_text::{
    CTFont, CTLine, CTLineTruncationType, CTTypesetter, kCTFontAttributeName,
    kCTForegroundColorFromContextAttributeName,
};

use crate::gfx::canvas::{FontSpec, TextAlign};
use crate::gfx::image::Pixels;
use crate::ui::theme::Color;

/// Space around the ink, since some glyphs reach outside their advance box.
pub const MARGIN: f32 = 2.0;
/// Line height of wrapped text, relative to the font size.
const LINE_SPACING: f32 = 1.34;
/// Entries kept before the measurements start over.
const MAX_ENTRIES: usize = 4000;

#[derive(Clone, PartialEq, Eq, Hash)]
struct ImageKey {
    text: Box<str>,
    spec: FontSpec,
    /// Width in tenths of a point that the text is cut or wrapped to; 0 when it fits on its line.
    limit: u32,
    align: TextAlign,
    scale: u32,
    /// Only for text with emoji, which can't be tinted afterwards.
    color: Option<[u8; 4]>,
}

/// Where a rasterized text is and how it sits in its layout box.
#[derive(Clone, Copy)]
pub struct TextImage {
    /// Mask: x and y in the glyph atlas in pixels. Picture: texture coordinates.
    pub place: [f32; 4],
    pub is_picture: bool,
    /// Size of the image in pixels.
    pub pixels: (f32, f32),
    /// Size of the layout in points, without the margin.
    pub size: (f32, f32),
}

pub enum Raster {
    Mask { width: usize, height: usize, alpha: Vec<u8> },
    Picture(Pixels),
}

#[derive(Clone, Copy)]
struct Measure {
    width: f32,
    ascent: f32,
    descent: f32,
    has_emoji: bool,
}

#[derive(Default)]
pub struct TextCache {
    fonts: HashMap<FontSpec, CFRetained<CTFont>>,
    measures: HashMap<(Box<str>, FontSpec), Measure>,
    images: HashMap<ImageKey, Option<TextImage>>,
}

impl TextCache {
    /// Call when the textures holding the images are replaced.
    pub fn forget_images(&mut self) {
        self.images.clear();
    }

    fn font(&mut self, spec: FontSpec) -> CFRetained<CTFont> {
        self.fonts
            .entry(FontSpec { wrap: false, ..spec })
            .or_insert_with(|| {
                // SAFETY: constant weights defined by AppKit.
                let weight: NSFontWeight = unsafe {
                    match spec.weight {
                        700.. => NSFontWeightBold,
                        600..=699 => NSFontWeightSemibold,
                        500..=599 => NSFontWeightMedium,
                        _ => NSFontWeightRegular,
                    }
                };
                let font = NSFont::systemFontOfSize_weight(spec.size() as f64, weight);
                // SAFETY: NSFont and CTFont are toll-free bridged.
                unsafe { CFRetained::retain(std::ptr::NonNull::from(&*font).cast::<CTFont>()) }
            })
            .clone()
    }

    fn attributed(&mut self, text: &str, spec: FontSpec) -> CFRetained<CFAttributedString> {
        let font = self.font(spec);
        // SAFETY: Core Text's own attribute names with values of the documented types.
        unsafe {
            let keys: [&CFString; 2] = [kCTFontAttributeName, kCTForegroundColorFromContextAttributeName];
            let values: [&CFType; 2] = [font.as_ref(), CFBoolean::new(true).as_ref()];
            let attributes = CFDictionary::<CFString, CFType>::from_slices(&keys, &values);
            CFAttributedString::new(None, Some(&CFString::from_str(text)), Some(attributes.as_opaque()))
                .expect("attributed string")
        }
    }

    fn line(&mut self, text: &str, spec: FontSpec) -> CFRetained<CTLine> {
        let attributed = self.attributed(text, spec);
        // SAFETY: a valid attributed string.
        unsafe { CTLine::with_attributed_string(&attributed) }
    }

    fn measure_line(&mut self, text: &str, spec: FontSpec) -> Measure {
        let key = (Box::from(text), FontSpec { wrap: false, ..spec });
        if let Some(known) = self.measures.get(&key) {
            return *known;
        }
        if self.measures.len() > MAX_ENTRIES {
            self.measures.clear();
        }
        let line = self.line(text, spec);
        let (width, ascent, descent) = line_metrics(&line);
        let measure = Measure { width, ascent, descent, has_emoji: text.chars().any(is_emoji) };
        self.measures.insert(key, measure);
        measure
    }

    /// Size of the text on one line, or wrapped to `max_width` if the font spec says so.
    pub fn measure(&mut self, text: &str, spec: FontSpec, max_width: f32) -> (f32, f32) {
        if text.is_empty() {
            return (0.0, 0.0);
        }
        let single = self.measure_line(text, spec);
        if spec.wrap && (single.width > max_width || text.contains('\n')) {
            let lines = self.wrap(text, spec, max_width);
            let width = lines.iter().map(|l| line_metrics(l).0).fold(0.0, f32::max);
            (width.ceil(), (lines.len() as f32 * line_height(spec)).ceil())
        } else {
            (single.width.ceil().min(max_width), line_height(spec).ceil())
        }
    }

    fn wrap(&mut self, text: &str, spec: FontSpec, max_width: f32) -> Vec<CFRetained<CTLine>> {
        let attributed = self.attributed(text, spec);
        let length = attributed.length();
        // SAFETY: every range lies within the string.
        unsafe {
            let typesetter = CTTypesetter::with_attributed_string(&attributed);
            let mut lines = Vec::new();
            let mut start = 0;
            while start < length {
                let count = typesetter.suggest_line_break(start, max_width.max(1.0) as f64).max(1);
                lines.push(typesetter.line(CFRange { location: start, length: count }));
                start += count;
            }
            lines
        }
    }

    /// Finds the image of a text, calling `store` to put a new one into a texture.
    #[allow(clippy::too_many_arguments)]
    pub fn image(
        &mut self,
        text: &str,
        spec: FontSpec,
        max_width: f32,
        align: TextAlign,
        scale: f32,
        color: Color,
        store: impl FnOnce(Raster) -> Option<[f32; 4]>,
    ) -> Option<TextImage> {
        let measure = self.measure_line(text, spec);
        let wraps = spec.wrap && (measure.width > max_width || text.contains('\n'));
        // Rounding up a hair keeps text that was measured for this very box from being cut.
        let fits = measure.width <= max_width + 0.5;
        let limited = wraps || !fits;
        let key = ImageKey {
            text: Box::from(text),
            spec,
            limit: if limited { (max_width * 10.0) as u32 } else { 0 },
            align: if wraps { align } else { TextAlign::Left },
            scale: (scale * 100.0) as u32,
            color: measure.has_emoji.then(|| color.with_alpha(1.0).to_bytes()),
        };
        if let Some(known) = self.images.get(&key) {
            return *known;
        }
        if self.images.len() > MAX_ENTRIES {
            self.images.clear();
        }

        let (lines, spacing) = if wraps {
            (self.wrap(text, spec, max_width), line_height(spec))
        } else {
            let line = self.line(text, spec);
            (vec![if fits { line } else { self.truncate(&line, spec, max_width) }], measure.ascent + measure.descent)
        };
        let widths: Vec<f32> = lines.iter().map(|l| line_metrics(l).0).collect();
        let width = if wraps { max_width } else { widths.iter().copied().fold(0.0, f32::max) };
        let height = spacing * lines.len() as f32;
        // Center the letters within lines that are spaced further apart than they are tall.
        let first_baseline = (spacing - measure.ascent - measure.descent) * 0.5 + measure.ascent;
        let placed: Vec<(f32, f32)> = widths
            .iter()
            .enumerate()
            .map(|(i, w)| {
                let x = match key.align {
                    TextAlign::Left => 0.0,
                    TextAlign::Center => (width - w) * 0.5,
                    TextAlign::Right => width - w,
                };
                (x.max(0.0), first_baseline + i as f32 * spacing)
            })
            .collect();

        let raster = rasterize(&lines, &placed, (width, height), scale, measure.has_emoji.then_some(color));
        let pixels = match &raster {
            Raster::Mask { width, height, .. } => (*width as f32, *height as f32),
            Raster::Picture(p) => (p.width as f32, p.height as f32),
        };
        let image = store(raster).map(|place| TextImage {
            place,
            is_picture: measure.has_emoji,
            pixels,
            size: (width, height),
        });
        self.images.insert(key, image);
        image
    }

    fn truncate(&mut self, line: &CTLine, spec: FontSpec, max_width: f32) -> CFRetained<CTLine> {
        let ellipsis = self.line("…", spec);
        // SAFETY: valid lines.
        unsafe {
            line.truncated_line(max_width as f64, CTLineTruncationType::End, Some(&ellipsis)).unwrap_or(ellipsis)
        }
    }
}

fn line_height(spec: FontSpec) -> f32 {
    spec.size() * LINE_SPACING
}

fn line_metrics(line: &CTLine) -> (f32, f32, f32) {
    let (mut ascent, mut descent, mut leading) = (0.0, 0.0, 0.0);
    // SAFETY: out pointers to live values.
    let width = unsafe { line.typographic_bounds(&mut ascent, &mut descent, &mut leading) };
    (width as f32, ascent as f32, descent as f32)
}

/// Characters that macOS draws in color. Digits and signs that only become emoji with a selector are left out.
fn is_emoji(c: char) -> bool {
    matches!(c as u32, 0x1F000..=0x1FAFF | 0x2600..=0x27BF | 0x2B00..=0x2BFF | 0xFE0F | 0x231A..=0x231B | 0x23E9..=0x23FA)
}

fn rasterize(
    lines: &[CFRetained<CTLine>],
    placed: &[(f32, f32)],
    size: (f32, f32),
    scale: f32,
    color: Option<Color>,
) -> Raster {
    let width = ((size.0 + MARGIN * 2.0) * scale).ceil().max(1.0) as usize;
    let height = ((size.1 + MARGIN * 2.0) * scale).ceil().max(1.0) as usize;
    let bytes_per_pixel = if color.is_some() { 4 } else { 1 };
    let mut data = vec![0u8; width * height * bytes_per_pixel];
    let (space, info) = match color {
        Some(_) => (
            CGColorSpace::new_device_rgb(),
            CGImageAlphaInfo::PremultipliedFirst.0 | CGImageByteOrderInfo::Order32Little.0,
        ),
        None => (None, CGImageAlphaInfo::Only.0),
    };
    // SAFETY: `data` outlives the context and is as large as the size and row length say.
    let context = unsafe {
        CGBitmapContextCreate(
            data.as_mut_ptr().cast(),
            width,
            height,
            8,
            width * bytes_per_pixel,
            space.as_deref(),
            info,
        )
    };
    if let Some(context) = context {
        let context = Some(&*context);
        CGContext::set_should_smooth_fonts(context, false);
        match color {
            Some(c) => CGContext::set_rgb_fill_color(context, c.r as f64, c.g as f64, c.b as f64, 1.0),
            None => CGContext::set_gray_fill_color(context, 1.0, 1.0),
        }
        CGContext::scale_ctm(context, scale as f64, scale as f64);
        // Core Graphics counts from the bottom, the layout from the top.
        let top = height as f32 / scale - MARGIN;
        for (line, (x, baseline)) in lines.iter().zip(placed) {
            // Whole pixels keep the letters' horizontal strokes sharp.
            let y = ((top - baseline) * scale).round() / scale;
            CGContext::set_text_position(context, (MARGIN + x) as f64, y as f64);
            // SAFETY: a live context.
            unsafe { line.draw(context.unwrap()) };
        }
    }
    match color {
        Some(_) => Raster::Picture(Pixels { width, height, bgra: data }),
        None => Raster::Mask { width, height, alpha: data },
    }
}
