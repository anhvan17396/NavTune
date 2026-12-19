use std::collections::HashMap;
use std::path::Path;

use navtune_core::audio::com_audio::to_wide;
use windows::core::{Interface, PCWSTR};
use windows::Win32::Foundation::GENERIC_WRITE;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_BEZIER_SEGMENT, D2D1_FIGURE_BEGIN_FILLED,
    D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_CLOSED, D2D1_FIGURE_END_OPEN,
    D2D1_GRADIENT_STOP, D2D1_PIXEL_FORMAT, D2D_RECT_F, D2D_SIZE_U,
};

#[inline]
fn pt(x: f32, y: f32) -> Vector2 {
    Vector2 { X: x, Y: y }
}
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1Bitmap, ID2D1Brush, ID2D1Factory, ID2D1HwndRenderTarget,
    ID2D1LinearGradientBrush, ID2D1RenderTarget, ID2D1SolidColorBrush, ID2D1StrokeStyle,
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_BITMAP_BRUSH_PROPERTIES,
    D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, D2D1_BITMAP_PROPERTIES, D2D1_BRUSH_PROPERTIES,
    D2D1_CAP_STYLE_ROUND, D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ELLIPSE, D2D1_EXTEND_MODE_CLAMP,
    D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_GAMMA_2_2, D2D1_HWND_RENDER_TARGET_PROPERTIES,
    D2D1_LINE_JOIN_ROUND, D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES, D2D1_PRESENT_OPTIONS_NONE,
    D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES, D2D1_RENDER_TARGET_PROPERTIES, D2D1_ROUNDED_RECT,
    D2D1_STROKE_STYLE_PROPERTIES,
};
use windows_numerics::{Matrix3x2, Vector2};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat, IDWriteTextLayout,
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
    DWRITE_FONT_WEIGHT, DWRITE_FONT_WEIGHT_BOLD, DWRITE_FONT_WEIGHT_NORMAL,
    DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_MEASURING_MODE_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_PARAGRAPH_ALIGNMENT_FAR, DWRITE_PARAGRAPH_ALIGNMENT_NEAR, DWRITE_TEXT_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_TRIMMING,
    DWRITE_TRIMMING_GRANULARITY_CHARACTER, DWRITE_WORD_WRAPPING_NO_WRAP, DWRITE_WORD_WRAPPING_WRAP,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_ContainerFormatPng, GUID_WICPixelFormat32bppPBGRA,
    IWICImagingFactory, WICBitmapCacheOnLoad, WICBitmapDitherTypeNone,
    WICBitmapInterpolationModeFant, WICBitmapPaletteTypeCustom, WICDecodeMetadataCacheOnLoad,
    WICBitmapEncoderNoCache, WICRect,
};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::UI::Shell::{SHGetFileInfoW, SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON};
use windows::Win32::UI::WindowsAndMessaging::DestroyIcon;

use crate::ui::theme::Color;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TextAlign {
    Left,
    Center,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum VAlign {
    Top,
    Center,
    Bottom,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FontSpec {
    pub size_tenth: u16,
    pub weight: u16, // 400, 600, 700
    pub is_icon: bool,
    pub wrap: bool,
}

impl FontSpec {
    pub fn ui(size: f32, weight: u16) -> Self {
        Self {
            size_tenth: (size * 10.0).round() as u16,
            weight,
            is_icon: false,
            wrap: false,
        }
    }

    pub fn ui_wrap(size: f32, weight: u16) -> Self {
        Self {
            size_tenth: (size * 10.0).round() as u16,
            weight,
            is_icon: false,
            wrap: true,
        }
    }

    pub fn icon(size: f32) -> Self {
        Self {
            size_tenth: (size * 10.0).round() as u16,
            weight: 400,
            is_icon: true,
            wrap: false,
        }
    }
}

/// Shared Direct2D / DirectWrite / WIC factories — lazily created when the first window opens,
/// and dropped completely when all windows close to tray!
pub struct D2dShared {
    pub d2d: ID2D1Factory,
    pub dwrite: IDWriteFactory,
    pub wic: IWICImagingFactory,
    pub round_stroke: ID2D1StrokeStyle,
    icon_font: String,
    ui_font: String,
    formats: HashMap<FontSpec, IDWriteTextFormat>,
}

impl D2dShared {
    pub fn new() -> windows::core::Result<Self> {
        let d2d: ID2D1Factory = unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)? };
        let dwrite: IDWriteFactory = unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)? };
        let wic: IWICImagingFactory =
            unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)? };

        let stroke_props = D2D1_STROKE_STYLE_PROPERTIES {
            startCap: D2D1_CAP_STYLE_ROUND,
            endCap: D2D1_CAP_STYLE_ROUND,
            dashCap: D2D1_CAP_STYLE_ROUND,
            lineJoin: D2D1_LINE_JOIN_ROUND,
            miterLimit: 10.0,
            ..Default::default()
        };
        let round_stroke = unsafe { d2d.CreateStrokeStyle(&stroke_props, None)? };

        let icon_font = if has_font(&dwrite, "Segoe Fluent Icons") {
            "Segoe Fluent Icons".to_string()
        } else {
            "Segoe MDL2 Assets".to_string()
        };
        let ui_font = if has_font(&dwrite, "Segoe UI Variable Text") {
            "Segoe UI Variable Text".to_string()
        } else {
            "Segoe UI".to_string()
        };

        Ok(Self {
            d2d,
            dwrite,
            wic,
            round_stroke,
            icon_font,
            ui_font,
            formats: HashMap::new(),
        })
    }

    pub fn format(&mut self, spec: FontSpec) -> &IDWriteTextFormat {
        let ui_font = self.ui_font.clone();
        let icon_font = self.icon_font.clone();
        let dwrite = self.dwrite.clone();
        self.formats.entry(spec).or_insert_with(|| {
            let family = if spec.is_icon { &icon_font } else { &ui_font };
            let family_w = to_wide(family);
            let locale = to_wide("en-us");
            let weight = match spec.weight {
                700.. => DWRITE_FONT_WEIGHT_BOLD,
                600..=699 => DWRITE_FONT_WEIGHT_SEMI_BOLD,
                _ => DWRITE_FONT_WEIGHT_NORMAL,
            };
            let fmt = unsafe {
                dwrite
                    .CreateTextFormat(
                        PCWSTR(family_w.as_ptr()),
                        None,
                        DWRITE_FONT_WEIGHT(weight.0),
                        DWRITE_FONT_STYLE_NORMAL,
                        DWRITE_FONT_STRETCH_NORMAL,
                        spec.size_tenth as f32 / 10.0,
                        PCWSTR(locale.as_ptr()),
                    )
                    .expect("CreateTextFormat")
            };
            unsafe {
                let _ = fmt.SetWordWrapping(if spec.wrap {
                    DWRITE_WORD_WRAPPING_WRAP
                } else {
                    DWRITE_WORD_WRAPPING_NO_WRAP
                });
                if !spec.wrap && !spec.is_icon {
                    if let Ok(ellipsis) = dwrite.CreateEllipsisTrimmingSign(&fmt) {
                        let trimming = DWRITE_TRIMMING {
                            granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                            delimiter: 0,
                            delimiterCount: 0,
                        };
                        let _ = fmt.SetTrimming(&trimming, &ellipsis);
                    }
                }
            }
            fmt
        })
    }

    pub fn create_hwnd_target(
        &self,
        hwnd: windows::Win32::Foundation::HWND,
        width: u32,
        height: u32,
        dpi: f32,
    ) -> windows::core::Result<ID2D1HwndRenderTarget> {
        let rt_props = D2D1_RENDER_TARGET_PROPERTIES {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: dpi,
            dpiY: dpi,
            ..Default::default()
        };
        let hwnd_props = D2D1_HWND_RENDER_TARGET_PROPERTIES {
            hwnd,
            pixelSize: D2D_SIZE_U {
                width: width.max(1),
                height: height.max(1),
            },
            presentOptions: D2D1_PRESENT_OPTIONS_NONE,
        };
        unsafe { self.d2d.CreateHwndRenderTarget(&rt_props, &hwnd_props) }
    }

    pub fn render_to_png<F>(
        &mut self,
        path: &Path,
        logical_w: f32,
        logical_h: f32,
        scale: f32,
        draw: F,
    ) -> windows::core::Result<()>
    where
        F: FnOnce(&mut D2dCanvas<'_>),
    {
        let pw = (logical_w * scale).ceil() as u32;
        let ph = (logical_h * scale).ceil() as u32;
        let wic_bmp = unsafe {
            self.wic
                .CreateBitmap(pw, ph, &GUID_WICPixelFormat32bppPBGRA, WICBitmapCacheOnLoad)?
        };
        let rt_props = D2D1_RENDER_TARGET_PROPERTIES {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0 * scale,
            dpiY: 96.0 * scale,
            ..Default::default()
        };
        let rt = unsafe { self.d2d.CreateWicBitmapRenderTarget(&wic_bmp, &rt_props)? };
        let mut icon_cache = HashMap::new();
        let mut art_cache = AlbumArtCache::default();
        {
            let mut canvas = D2dCanvas::new(rt.clone(), self, &mut icon_cache, &mut art_cache)?;
            unsafe {
                canvas.rt.BeginDraw();
                canvas.rt.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            }
            draw(&mut canvas);
            unsafe {
                canvas.rt.EndDraw(None, None)?;
            }
        }

        // Encode to PNG
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let stream = unsafe { self.wic.CreateStream()? };
        let path_w = to_wide(&path.to_string_lossy());
        unsafe {
            stream.InitializeFromFilename(PCWSTR(path_w.as_ptr()), GENERIC_WRITE.0)?;
            let encoder = self.wic.CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null())?;
            encoder.Initialize(&stream, WICBitmapEncoderNoCache)?;
            let mut frame = None;
            encoder.CreateNewFrame(&mut frame, std::ptr::null_mut())?;
            let frame = frame.unwrap();
            frame.Initialize(None)?;
            frame.SetSize(pw, ph)?;
            let mut fmt = GUID_WICPixelFormat32bppPBGRA;
            frame.SetPixelFormat(&mut fmt)?;
            frame.WriteSource(&wic_bmp, std::ptr::null())?;
            frame.Commit()?;
            encoder.Commit()?;
        }
        Ok(())
    }
}

fn has_font(dwrite: &IDWriteFactory, name: &str) -> bool {
    let mut coll = None;
    if unsafe { dwrite.GetSystemFontCollection(&mut coll, false) }.is_err() {
        return false;
    }
    let Some(coll) = coll else { return false };
    let wide = to_wide(name);
    let mut idx = 0u32;
    let mut exists = windows::core::BOOL(0);
    unsafe {
        coll.FindFamilyName(PCWSTR(wide.as_ptr()), &mut idx, &mut exists).is_ok() && exists.as_bool()
    }
}

#[derive(Default)]
pub struct AlbumArtCache {
    pub revision: u64,
    pub cover: Option<ID2D1Bitmap>,
    pub blurred: Option<ID2D1Bitmap>,
    pub palette: Option<[Color; 3]>,
}

impl AlbumArtCache {
    pub fn clear(&mut self) {
        self.revision = 0;
        self.cover = None;
        self.blurred = None;
        self.palette = None;
    }
}

pub struct D2dCanvas<'a> {
    pub rt: ID2D1RenderTarget,
    pub shared: &'a mut D2dShared,
    solid: ID2D1SolidColorBrush,
    icon_cache: &'a mut HashMap<String, Option<ID2D1Bitmap>>,
    pub art_cache: &'a mut AlbumArtCache,
}

impl<'a> D2dCanvas<'a> {
    pub fn new(
        rt: ID2D1RenderTarget,
        shared: &'a mut D2dShared,
        icon_cache: &'a mut HashMap<String, Option<ID2D1Bitmap>>,
        art_cache: &'a mut AlbumArtCache,
    ) -> windows::core::Result<Self> {
        let solid = unsafe { rt.CreateSolidColorBrush(&Color::WHITE.to_d2d(), None)? };
        Ok(Self {
            rt,
            shared,
            solid,
            icon_cache,
            art_cache,
        })
    }

    #[inline]
    fn brush(&self, color: Color) -> &ID2D1SolidColorBrush {
        unsafe {
            self.solid.SetColor(&color.to_d2d());
        }
        &self.solid
    }

    pub fn clear(&self, color: Color) {
        unsafe {
            self.rt.Clear(Some(&color.to_d2d()));
        }
    }

    pub fn push_clip(&self, x: f32, y: f32, w: f32, h: f32) {
        let r = D2D_RECT_F {
            left: x,
            top: y,
            right: x + w,
            bottom: y + h,
        };
        unsafe {
            self.rt.PushAxisAlignedClip(&r, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        }
    }

    pub fn pop_clip(&self) {
        unsafe {
            self.rt.PopAxisAlignedClip();
        }
    }

    pub fn fill_rect(&self, x: f32, y: f32, w: f32, h: f32, color: Color) {
        if color.a <= 0.0 || w <= 0.0 || h <= 0.0 {
            return;
        }
        let r = D2D_RECT_F {
            left: x,
            top: y,
            right: x + w,
            bottom: y + h,
        };
        unsafe {
            self.rt.FillRectangle(&r, self.brush(color));
        }
    }

    pub fn fill_rrect(&self, x: f32, y: f32, w: f32, h: f32, radius: f32, color: Color) {
        if color.a <= 0.0 || w <= 0.0 || h <= 0.0 {
            return;
        }
        let rr = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: x,
                top: y,
                right: x + w,
                bottom: y + h,
            },
            radiusX: radius,
            radiusY: radius,
        };
        unsafe {
            self.rt.FillRoundedRectangle(&rr, self.brush(color));
        }
    }

    pub fn stroke_rrect(&self, x: f32, y: f32, w: f32, h: f32, radius: f32, color: Color, width: f32) {
        if color.a <= 0.0 || w <= 0.0 || h <= 0.0 {
            return;
        }
        let half = width * 0.5;
        let rr = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: x + half,
                top: y + half,
                right: x + w - half,
                bottom: y + h - half,
            },
            radiusX: radius,
            radiusY: radius,
        };
        unsafe {
            self.rt.DrawRoundedRectangle(&rr, self.brush(color), width, None);
        }
    }

    pub fn make_linear_gradient(
        &self,
        p0: (f32, f32),
        p1: (f32, f32),
        stops: &[(f32, Color)],
    ) -> Option<ID2D1LinearGradientBrush> {
        let d2d_stops: Vec<D2D1_GRADIENT_STOP> = stops
            .iter()
            .map(|&(pos, col)| D2D1_GRADIENT_STOP {
                position: pos,
                color: col.to_d2d(),
            })
            .collect();
        unsafe {
            let collection = self
                .rt
                .CreateGradientStopCollection(&d2d_stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)
                .ok()?;
            let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                startPoint: pt(p0.0, p0.1),
                endPoint: pt(p1.0, p1.1),
            };
            self.rt.CreateLinearGradientBrush(&props, None, &collection).ok()
        }
    }

    pub fn fill_grad_rrect(
        &self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        radius: f32,
        p0: (f32, f32),
        p1: (f32, f32),
        stops: &[(f32, Color)],
    ) {
        let Some(grad) = self.make_linear_gradient(p0, p1, stops) else {
            return;
        };
        let rr = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: x,
                top: y,
                right: x + w,
                bottom: y + h,
            },
            radiusX: radius,
            radiusY: radius,
        };
        let brush: ID2D1Brush = grad.cast().unwrap();
        unsafe {
            self.rt.FillRoundedRectangle(&rr, &brush);
        }
    }

    pub fn fill_brand_rrect(&self, x: f32, y: f32, w: f32, h: f32, radius: f32) {
        self.fill_grad_rrect(
            x,
            y,
            w,
            h,
            radius,
            (x, y),
            (x + w, y + h),
            &[
                (0.0, Color::BRAND_CYAN),
                (0.5, Color::BRAND_INDIGO),
                (1.0, Color::BRAND_PURPLE),
            ],
        );
    }

    pub fn draw_line(&self, x0: f32, y0: f32, x1: f32, y1: f32, color: Color, width: f32) {
        if color.a <= 0.0 {
            return;
        }
        unsafe {
            self.rt.DrawLine(
                pt(x0, y0),
                pt(x1, y1),
                self.brush(color),
                width,
                Some(&self.shared.round_stroke),
            );
        }
    }

    pub fn draw_grad_line(
        &self,
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        stops: &[(f32, Color)],
        width: f32,
    ) {
        let Some(grad) = self.make_linear_gradient((x0, y0), (x1, y1), stops) else {
            return;
        };
        let brush: ID2D1Brush = grad.cast().unwrap();
        unsafe {
            self.rt.DrawLine(
                pt(x0, y0),
                pt(x1, y1),
                &brush,
                width,
                Some(&self.shared.round_stroke),
            );
        }
    }

    pub fn fill_circle(&self, cx: f32, cy: f32, r: f32, color: Color) {
        if color.a <= 0.0 || r <= 0.0 {
            return;
        }
        let ell = D2D1_ELLIPSE {
            point: pt(cx, cy),
            radiusX: r,
            radiusY: r,
        };
        unsafe {
            self.rt.FillEllipse(&ell, self.brush(color));
        }
    }

    pub fn fill_brand_circle(&self, cx: f32, cy: f32, r: f32) {
        let Some(grad) = self.make_linear_gradient(
            (cx - r, cy - r),
            (cx + r, cy + r),
            &[
                (0.0, Color::BRAND_CYAN),
                (0.5, Color::BRAND_INDIGO),
                (1.0, Color::BRAND_PURPLE),
            ],
        ) else {
            return;
        };
        let ell = D2D1_ELLIPSE {
            point: pt(cx, cy),
            radiusX: r,
            radiusY: r,
        };
        let brush: ID2D1Brush = grad.cast().unwrap();
        unsafe {
            self.rt.FillEllipse(&ell, &brush);
        }
    }

    pub fn stroke_circle(&self, cx: f32, cy: f32, r: f32, color: Color, width: f32) {
        if color.a <= 0.0 || r <= 0.0 {
            return;
        }
        let ell = D2D1_ELLIPSE {
            point: pt(cx, cy),
            radiusX: r,
            radiusY: r,
        };
        unsafe {
            self.rt.DrawEllipse(&ell, self.brush(color), width, None);
        }
    }

    pub fn draw_polyline(&self, points: &[(f32, f32)], color: Color, width: f32) {
        if points.len() < 2 || color.a <= 0.0 {
            return;
        }
        let Ok(geo) = (unsafe { self.shared.d2d.CreatePathGeometry() }) else {
            return;
        };
        let Ok(sink) = (unsafe { geo.Open() }) else { return };
        unsafe {
            sink.BeginFigure(pt(points[0].0, points[0].1), D2D1_FIGURE_BEGIN_HOLLOW);
            for &(x, y) in &points[1..] {
                sink.AddLine(pt(x, y));
            }
            sink.EndFigure(D2D1_FIGURE_END_OPEN);
            let _ = sink.Close();
            self.rt
                .DrawGeometry(&geo, self.brush(color), width, Some(&self.shared.round_stroke));
        }
    }

    pub fn draw_grad_polyline(
        &self,
        points: &[(f32, f32)],
        p0: (f32, f32),
        p1: (f32, f32),
        stops: &[(f32, Color)],
        width: f32,
    ) {
        if points.len() < 2 {
            return;
        }
        let Some(grad) = self.make_linear_gradient(p0, p1, stops) else {
            return;
        };
        let Ok(geo) = (unsafe { self.shared.d2d.CreatePathGeometry() }) else {
            return;
        };
        let Ok(sink) = (unsafe { geo.Open() }) else { return };
        let brush: ID2D1Brush = grad.cast().unwrap();
        unsafe {
            sink.BeginFigure(pt(points[0].0, points[0].1), D2D1_FIGURE_BEGIN_HOLLOW);
            for &(x, y) in &points[1..] {
                sink.AddLine(pt(x, y));
            }
            sink.EndFigure(D2D1_FIGURE_END_OPEN);
            let _ = sink.Close();
            self.rt
                .DrawGeometry(&geo, &brush, width, Some(&self.shared.round_stroke));
        }
    }

    pub fn fill_area_under_curve(
        &self,
        points: &[(f32, f32)],
        baseline_y: f32,
        p0: (f32, f32),
        p1: (f32, f32),
        stops: &[(f32, Color)],
    ) {
        if points.len() < 2 {
            return;
        }
        let Some(grad) = self.make_linear_gradient(p0, p1, stops) else {
            return;
        };
        let Ok(geo) = (unsafe { self.shared.d2d.CreatePathGeometry() }) else {
            return;
        };
        let Ok(sink) = (unsafe { geo.Open() }) else { return };
        let brush: ID2D1Brush = grad.cast().unwrap();
        unsafe {
            sink.BeginFigure(pt(points[0].0, baseline_y), D2D1_FIGURE_BEGIN_FILLED);
            for &(x, y) in points {
                sink.AddLine(pt(x, y));
            }
            sink.AddLine(pt(points.last().unwrap().0, baseline_y));
            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
            let _ = sink.Close();
            self.rt.FillGeometry(&geo, &brush, None);
        }
    }

    pub fn fill_smooth_spectrum(
        &self,
        points: &[(f32, f32)],
        left_x: f32,
        right_x: f32,
        bottom_y: f32,
        top_y: f32,
    ) {
        if points.len() < 2 {
            return;
        }
        let Some(grad) = self.make_linear_gradient(
            (left_x, top_y),
            (left_x, bottom_y),
            &[
                (0.0, Color::rgba(34, 211, 238, 145)),
                (0.55, Color::rgba(99, 102, 241, 88)),
                (1.0, Color::rgba(168, 85, 247, 18)),
            ],
        ) else {
            return;
        };
        let Ok(geo) = (unsafe { self.shared.d2d.CreatePathGeometry() }) else {
            return;
        };
        let Ok(sink) = (unsafe { geo.Open() }) else { return };
        let brush: ID2D1Brush = grad.cast().unwrap();
        unsafe {
            sink.BeginFigure(pt(left_x, bottom_y), D2D1_FIGURE_BEGIN_FILLED);
            sink.AddLine(pt(points[0].0, points[0].1));
            for i in 0..(points.len() - 1) {
                let p0 = points[i];
                let p1 = points[i + 1];
                let mx = (p0.0 + p1.0) * 0.5;
                let my = (p0.1 + p1.1) * 0.5;
                // Cubic approx of quadratic Bezier with control p0 to mid
                sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                    point1: pt(p0.0 + (mx - p0.0) * 0.66, p0.1),
                    point2: pt(mx - (mx - p0.0) * 0.33, my),
                    point3: pt(mx, my),
                });
            }
            let last = *points.last().unwrap();
            sink.AddLine(pt(last.0, last.1));
            sink.AddLine(pt(right_x, bottom_y));
            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
            let _ = sink.Close();
            self.rt.FillGeometry(&geo, &brush, None);
        }
    }

    pub fn draw_text(
        &mut self,
        text: &str,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        spec: FontSpec,
        color: Color,
        h_align: TextAlign,
        v_align: VAlign,
    ) {
        if text.is_empty() || w <= 0.5 || h <= 0.5 || color.a <= 0.0 {
            return;
        }
        let fmt = self.shared.format(spec).clone();
        unsafe {
            let _ = fmt.SetTextAlignment(match h_align {
                TextAlign::Left => DWRITE_TEXT_ALIGNMENT_LEADING,
                TextAlign::Center => DWRITE_TEXT_ALIGNMENT_CENTER,
                TextAlign::Right => DWRITE_TEXT_ALIGNMENT_TRAILING,
            });
            let _ = fmt.SetParagraphAlignment(match v_align {
                VAlign::Top => DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
                VAlign::Center => DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
                VAlign::Bottom => DWRITE_PARAGRAPH_ALIGNMENT_FAR,
            });
        }
        let wide: Vec<u16> = text.encode_utf16().collect();
        let rect = D2D_RECT_F {
            left: x,
            top: y,
            right: x + w,
            bottom: y + h,
        };
        unsafe {
            self.rt.DrawText(
                &wide,
                &fmt,
                &rect,
                self.brush(color),
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }
    }

    pub fn draw_glyph(&mut self, glyph: &str, x: f32, y: f32, w: f32, h: f32, size: f32, color: Color) {
        if crate::ui::icons::draw_vector_icon(self, glyph, x, y, w, h, size, color) {
            return;
        }
        self.draw_text(
            glyph,
            x,
            y,
            w,
            h,
            FontSpec::icon(size),
            color,
            TextAlign::Center,
            VAlign::Center,
        );
    }

    /// Draws an elevated frosted-glass card with soft ambient drop shadow, crisp border,
    /// and a delicate luminous specular sheen along the top rim.
    pub fn draw_glass_card(
        &self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        radius: f32,
        fill: Color,
        border: Color,
        dark: bool,
    ) {
        // Soft ambient drop shadow
        let shadow_col = if dark {
            Color::rgba(0, 0, 0, 56)
        } else {
            Color::rgba(15, 23, 42, 18)
        };
        self.fill_rrect(x, y + 3.0, w, h, radius, shadow_col);
        // Frosted glass body
        self.fill_rrect(x, y, w, h, radius, fill);
        // Crisp outer rim
        self.stroke_rrect(x, y, w, h, radius, border, 1.0);
        // Subtle 1px top-edge specular sheen
        if w > radius * 2.0 + 16.0 {
            let sheen = if dark {
                Color::rgba(255, 255, 255, 36)
            } else {
                Color::rgba(255, 255, 255, 210)
            };
            self.draw_grad_line(
                x + radius,
                y + 1.0,
                x + w - radius,
                y + 1.0,
                &[
                    (0.0, sheen.with_alpha(0.0)),
                    (0.28, sheen),
                    (0.72, sheen),
                    (1.0, sheen.with_alpha(0.0)),
                ],
                1.0,
            );
        }
    }

    pub fn measure_text(&mut self, text: &str, spec: FontSpec, max_w: f32) -> (f32, f32) {
        if text.is_empty() {
            return (0.0, 0.0);
        }
        let fmt = self.shared.format(spec).clone();
        let wide: Vec<u16> = text.encode_utf16().collect();
        let Ok(layout): windows::core::Result<IDWriteTextLayout> = (unsafe {
            self.shared
                .dwrite
                .CreateTextLayout(&wide, &fmt, max_w.max(1.0), 4096.0)
        }) else {
            return (0.0, 0.0);
        };
        let mut metrics = Default::default();
        if unsafe { layout.GetMetrics(&mut metrics) }.is_ok() {
            (metrics.widthIncludingTrailingWhitespace.ceil(), metrics.height.ceil())
        } else {
            (0.0, 0.0)
        }
    }

    /// Flagship NavTune glossy aurora soundwave emblem (resolution-independent Direct2D vector).
    pub fn draw_brand_icon(&self, x: f32, y: f32, size: f32, enabled: bool) {
        let radius = size * 0.255;

        // Soft colored ambient glow shadow underneath when enabled
        if enabled {
            self.fill_radial_glow(
                x + size * 0.5,
                y + size * 0.62,
                size * 0.62,
                size * 0.55,
                Color::rgba(124, 58, 237, 88),
                Color::rgba(124, 58, 237, 0),
            );
            // Rich multi-stop aurora gradient squircle
            self.fill_grad_rrect(
                x,
                y,
                size,
                size,
                radius,
                (x + size * 0.08, y),
                (x + size * 0.92, y + size),
                &[
                    (0.0, Color::rgb(6, 214, 240)),
                    (0.42, Color::rgb(79, 70, 229)),
                    (0.78, Color::rgb(168, 52, 235)),
                    (1.0, Color::rgb(236, 72, 153)),
                ],
            );
            // Soft top-left specular glass highlight strictly clipped to the exact squircle radius
            self.fill_grad_rrect(
                x,
                y,
                size,
                size,
                radius,
                (x + size * 0.10, y),
                (x + size * 0.68, y + size * 0.62),
                &[
                    (0.0, Color::rgba(255, 255, 255, 84)),
                    (0.45, Color::rgba(255, 255, 255, 22)),
                    (1.0, Color::rgba(255, 255, 255, 0)),
                ],
            );
        } else {
            self.fill_grad_rrect(
                x,
                y,
                size,
                size,
                radius,
                (x, y),
                (x + size, y + size),
                &[
                    (0.0, Color::rgb(122, 128, 146)),
                    (1.0, Color::rgb(68, 72, 86)),
                ],
            );
        }

        // Crisp translucent glass inner rim
        self.stroke_rrect(
            x + 0.5,
            y + 0.5,
            size - 1.0,
            size - 1.0,
            radius - 0.5,
            Color::rgba(255, 255, 255, if enabled { 72 } else { 36 }),
            1.0,
        );

        // Sculpted harmonic soundwave pill bars
        let small = size < 38.0;
        let bars: &[f32] = if small {
            &[0.36, 0.66, 0.44]
        } else {
            &[0.26, 0.54, 0.72, 0.48, 0.30]
        };
        let n = bars.len() as f32;
        let bar_w = size * if small { 0.145 } else { 0.098 };
        let gap = size * if small { 0.105 } else { 0.068 };
        let total_w = n * bar_w + (n - 1.0) * gap;
        let start_x = x + (size - total_w) * 0.5;
        let cy = y + size * 0.51;

        for (i, &ratio) in bars.iter().enumerate() {
            let bh = size * ratio;
            let bx = start_x + i as f32 * (bar_w + gap);
            let by = cy - bh * 0.5;
            // Subtle drop shadow behind each pill for crisp depth
            self.fill_rrect(
                bx,
                by + size * 0.025,
                bar_w,
                bh,
                bar_w * 0.5,
                Color::rgba(12, 10, 42, 64),
            );
            // Luminous white-to-ice sculpted pill
            self.fill_grad_rrect(
                bx,
                by,
                bar_w,
                bh,
                bar_w * 0.5,
                (bx, by),
                (bx, by + bh),
                &[
                    (0.0, Color::WHITE),
                    (1.0, Color::rgb(220, 240, 255)),
                ],
            );
        }
    }

    /// Extracts and caches an app's native Windows HICON as a Direct2D bitmap.
    pub fn draw_app_icon(&mut self, exe_path: Option<&str>, x: f32, y: f32, size: f32, alpha: f32) -> bool {
        let Some(path) = exe_path else {
            return false;
        };
        if !self.icon_cache.contains_key(path) {
            let bmp = load_exe_icon_bitmap(&self.rt, &self.shared.wic, path);
            self.icon_cache.insert(path.to_string(), bmp);
        }
        if let Some(Some(bmp)) = self.icon_cache.get(path) {
            let dst = D2D_RECT_F {
                left: x,
                top: y,
                right: x + size,
                bottom: y + size,
            };
            unsafe {
                self.rt.DrawBitmap(
                    bmp,
                    Some(&dst),
                    alpha,
                    windows::Win32::Graphics::Direct2D::D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                    None,
                );
            }
            return true;
        }
        false
    }

    /// Ensures the album art bitmaps (sharp cover + tiny blurred ambient backdrop + 3-color palette)
    /// are decoded and cached for the current media revision.
    pub fn sync_album_art(&mut self, revision: u64, thumb_bytes: Option<&[u8]>) -> Option<[Color; 3]> {
        if self.art_cache.revision == revision {
            return self.art_cache.palette;
        }
        self.art_cache.revision = revision;
        self.art_cache.cover = None;
        self.art_cache.blurred = None;
        self.art_cache.palette = None;

        if let Some(bytes) = thumb_bytes {
            if let Some((cover, blurred, pal)) = decode_album_art(&self.rt, &self.shared.wic, bytes) {
                self.art_cache.cover = Some(cover);
                self.art_cache.blurred = Some(blurred);
                self.art_cache.palette = Some(pal);
            }
        }
        self.art_cache.palette
    }

    pub fn fill_radial_glow(&self, cx: f32, cy: f32, rx: f32, ry: f32, inner: Color, outer: Color) {
        if inner.a <= 0.002 || rx <= 1.0 || ry <= 1.0 {
            return;
        }
        let stops = [
            D2D1_GRADIENT_STOP { position: 0.0, color: inner.to_d2d() },
            D2D1_GRADIENT_STOP { position: 0.45, color: inner.with_alpha(inner.a * 0.48).to_d2d() },
            D2D1_GRADIENT_STOP { position: 1.0, color: outer.to_d2d() },
        ];
        unsafe {
            let Ok(coll) = self
                .rt
                .CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)
            else {
                return;
            };
            let props = D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES {
                center: pt(cx, cy),
                gradientOriginOffset: pt(0.0, 0.0),
                radiusX: rx,
                radiusY: ry,
            };
            let Ok(brush) = self.rt.CreateRadialGradientBrush(&props, None, &coll) else {
                return;
            };
            let ell = D2D1_ELLIPSE {
                point: pt(cx, cy),
                radiusX: rx,
                radiusY: ry,
            };
            let base: ID2D1Brush = brush.cast().unwrap();
            self.rt.FillEllipse(&ell, &base);
        }
    }

    pub fn draw_rounded_bitmap(
        &self,
        bmp: &ID2D1Bitmap,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        radius: f32,
        opacity: f32,
    ) {
        if w <= 1.0 || h <= 1.0 || opacity <= 0.002 {
            return;
        }
        let sz = unsafe { bmp.GetSize() };
        if sz.width <= 0.0 || sz.height <= 0.0 {
            return;
        }
        let scale = (w / sz.width).max(h / sz.height);
        let draw_w = sz.width * scale;
        let draw_h = sz.height * scale;
        let ox = x + (w - draw_w) * 0.5;
        let oy = y + (h - draw_h) * 0.5;

        let bmp_props = D2D1_BITMAP_BRUSH_PROPERTIES {
            extendModeX: D2D1_EXTEND_MODE_CLAMP,
            extendModeY: D2D1_EXTEND_MODE_CLAMP,
            interpolationMode: D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
        };
        let brush_props = D2D1_BRUSH_PROPERTIES {
            opacity,
            transform: Matrix3x2 {
                M11: scale,
                M12: 0.0,
                M21: 0.0,
                M22: scale,
                M31: ox,
                M32: oy,
            },
        };
        unsafe {
            let Ok(brush) = self
                .rt
                .CreateBitmapBrush(bmp, Some(&bmp_props), Some(&brush_props))
            else {
                return;
            };
            let rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: x,
                    top: y,
                    right: x + w,
                    bottom: y + h,
                },
                radiusX: radius,
                radiusY: radius,
            };
            let base: ID2D1Brush = brush.cast().unwrap();
            self.rt.FillRoundedRectangle(&rr, &base);
        }
    }

    /// Draws the signature Dynamic Ambient Glow + Blurred Album Cover backdrop!
    pub fn draw_ambient_backdrop(
        &self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        radius: f32,
        palette: [Color; 3],
        bass: f32,
        dark: bool,
        intensity: f32,
    ) {
        if w <= 2.0 || h <= 2.0 || intensity <= 0.01 {
            return;
        }
        let b = bass.clamp(0.0, 1.0);
        self.push_clip(x, y, w, h);

        // 1. Softly blurred album cover (if available) with subtle bass zoom
        if let Some(ref blurred) = self.art_cache.blurred {
            let zoom = 1.08 + b * 0.06;
            let zw = w * zoom;
            let zh = h * zoom;
            let zx = x - (zw - w) * 0.5;
            let zy = y - (zh - h) * 0.5;
            let cover_alpha = (if dark { 0.38 } else { 0.18 }) * intensity + b * 0.06 * intensity;
            self.draw_rounded_bitmap(blurred, zx, zy, zw, zh, radius, cover_alpha.min(0.54));
        }

        // 2. Three sweeping ambient radial glow orbs reacting gently to bass energy
        let glow_mul = (if dark { 0.42 } else { 0.22 }) * intensity;
        let pulse = 1.0 + b * 0.20;
        let r1 = (w.max(h) * 0.56) * pulse;
        let r2 = (w.max(h) * 0.52) * (1.0 + b * 0.16);
        let r3 = (w.max(h) * 0.40) * (1.0 + b * 0.24);

        self.fill_radial_glow(
            x + w * 0.16,
            y + h * 0.12,
            r1,
            r1 * 0.82,
            palette[0].with_alpha((glow_mul + b * 0.14 * intensity).min(0.62)),
            palette[0].with_alpha(0.0),
        );
        self.fill_radial_glow(
            x + w * 0.88,
            y + h * 0.86,
            r2,
            r2 * 0.82,
            palette[2].with_alpha((glow_mul * 0.98 + b * 0.12 * intensity).min(0.60)),
            palette[2].with_alpha(0.0),
        );
        self.fill_radial_glow(
            x + w * 0.60,
            y + h * 0.26,
            r3,
            r3 * 0.78,
            palette[1].with_alpha((glow_mul * 0.68 + b * 0.10 * intensity).min(0.45)),
            palette[1].with_alpha(0.0),
        );

        self.pop_clip();
    }

    /// Draws the rounded album cover tile, falling back to a rich palette-matched music tile.
    pub fn draw_album_cover_tile(
        &mut self,
        x: f32,
        y: f32,
        size: f32,
        radius: f32,
        palette: [Color; 3],
        fallback_glyph: &str,
    ) {
        if let Some(bmp) = self.art_cache.cover.clone() {
            self.draw_rounded_bitmap(&bmp, x, y, size, size, radius, 1.0);
            self.stroke_rrect(x, y, size, size, radius, Color::rgba(255, 255, 255, 36), 1.0);
        } else {
            self.fill_grad_rrect(
                x,
                y,
                size,
                size,
                radius,
                (x, y),
                (x + size, y + size),
                &[(0.0, palette[0]), (0.55, palette[1]), (1.0, palette[2])],
            );
            self.draw_glyph(fallback_glyph, x, y, size, size, size * 0.44, Color::WHITE);
        }
    }

    /// Draws an animated spinning vinyl turntable disc with rotating circular album art,
    /// glossy grooves, stationary specular light sheen, metallic center spindle, and articulated tonearm!
    #[allow(clippy::too_many_arguments)]
    pub fn draw_spinning_vinyl_disc(
        &mut self,
        cx: f32,
        cy: f32,
        outer_r: f32,
        angle: f32,
        tonearm_pos: f32,
        bass: f32,
        palette: [Color; 3],
        dark: bool,
    ) {
        let b = bass.clamp(0.0, 1.0);
        let r = outer_r + b * 1.3;

        // 1. Multi-layer bass-reactive ambient glow + crisp drop shadow
        self.fill_radial_glow(
            cx,
            cy + 2.0,
            r * 1.48 + b * 8.0,
            r * 1.42 + b * 8.0,
            palette[0].with_alpha(if dark { 0.44 } else { 0.26 }),
            palette[0].with_alpha(0.0),
        );
        self.fill_circle(
            cx,
            cy + 3.2,
            r,
            Color::rgba(0, 0, 0, if dark { 118 } else { 48 }),
        );

        // 2. Glossy carbon-black vinyl disc rim + fine concentric record grooves
        self.fill_circle(cx, cy, r, Color::rgb(16, 18, 26));
        self.stroke_circle(cx, cy, r * 0.94, Color::rgba(255, 255, 255, 24), 0.75);
        self.stroke_circle(cx, cy, r * 0.87, Color::rgba(255, 255, 255, 16), 0.75);
        self.stroke_circle(
            cx,
            cy,
            r - 0.5,
            Color::rgba(255, 255, 255, if dark { 54 } else { 115 }),
            1.0,
        );

        // 3. Rotating circular album art label inside the vinyl record
        let art_r = r * 0.78;
        if let Some(bmp) = self.art_cache.cover.clone() {
            let sz = unsafe { bmp.GetSize() };
            if sz.width > 0.0 && sz.height > 0.0 {
                let scale = (art_r * 2.0) / sz.width.min(sz.height);
                let hw = sz.width * 0.5;
                let hh = sz.height * 0.5;
                let cos = angle.cos();
                let sin = angle.sin();
                let m11 = scale * cos;
                let m12 = scale * sin;
                let m21 = -scale * sin;
                let m22 = scale * cos;
                let m31 = cx - (hw * m11 + hh * m21);
                let m32 = cy - (hw * m12 + hh * m22);

                let bmp_props = D2D1_BITMAP_BRUSH_PROPERTIES {
                    extendModeX: D2D1_EXTEND_MODE_CLAMP,
                    extendModeY: D2D1_EXTEND_MODE_CLAMP,
                    interpolationMode: D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                };
                let brush_props = D2D1_BRUSH_PROPERTIES {
                    opacity: 1.0,
                    transform: Matrix3x2 {
                        M11: m11,
                        M12: m12,
                        M21: m21,
                        M22: m22,
                        M31: m31,
                        M32: m32,
                    },
                };
                unsafe {
                    if let Ok(brush) = self
                        .rt
                        .CreateBitmapBrush(&bmp, Some(&bmp_props), Some(&brush_props))
                    {
                        let ell = D2D1_ELLIPSE {
                            point: pt(cx, cy),
                            radiusX: art_r,
                            radiusY: art_r,
                        };
                        let base: ID2D1Brush = brush.cast().unwrap();
                        self.rt.FillEllipse(&ell, &base);
                    }
                }
            }
        } else {
            // Fallback colorful rotating disc
            let p0 = (cx - art_r * angle.cos(), cy - art_r * angle.sin());
            let p1 = (cx + art_r * angle.cos(), cy + art_r * angle.sin());
            if let Some(grad) = self.make_linear_gradient(p0, p1, &[(0.0, palette[0]), (0.5, palette[1]), (1.0, palette[2])]) {
                let ell = D2D1_ELLIPSE {
                    point: pt(cx, cy),
                    radiusX: art_r,
                    radiusY: art_r,
                };
                let base: ID2D1Brush = grad.cast().unwrap();
                unsafe {
                    self.rt.FillEllipse(&ell, &base);
                }
            }
            self.draw_glyph(
                crate::ui::theme::Glyphs::MUSIC,
                cx - art_r * 0.5,
                cy - art_r * 0.5,
                art_r,
                art_r,
                art_r * 0.62,
                Color::WHITE.with_alpha(0.92),
            );
        }

        // Crisp inner art rim + stationary top-left vinyl specular light gloss
        self.stroke_circle(cx, cy, art_r, Color::rgba(255, 255, 255, 42), 0.9);
        self.fill_radial_glow(
            cx - r * 0.32,
            cy - r * 0.36,
            r * 0.72,
            r * 0.54,
            Color::rgba(255, 255, 255, 68),
            Color::rgba(255, 255, 255, 0),
        );

        // 4. Precision metallic turntable center spindle
        let ring_r = (r * 0.21).max(5.5);
        let hole_r = (r * 0.11).max(3.0);
        self.fill_circle(cx, cy, ring_r, Color::rgba(16, 18, 26, 200));
        self.stroke_circle(cx, cy, ring_r, Color::rgba(255, 255, 255, 88), 1.0);
        self.fill_circle(cx, cy, hole_r, Color::rgb(235, 240, 250));

        // 5. Articulated miniature tonearm stylus (lowers onto vinyl when playing, lifts when paused!)
        let pivot_x = cx + outer_r * 0.88;
        let pivot_y = cy - outer_r * 0.80;
        let t = tonearm_pos.clamp(0.0, 1.0);
        let arm_angle = 1.92 - t * 0.34; // radians: ~110 deg (parked) -> ~90.5 deg (resting on groove)
        let arm_len = outer_r * 0.92;
        let tip_x = pivot_x + arm_angle.cos() * arm_len;
        let tip_y = pivot_y + arm_angle.sin() * arm_len;

        // Soft shadow under tonearm
        self.draw_line(
            pivot_x,
            pivot_y + 2.0,
            tip_x,
            tip_y + 2.0,
            Color::rgba(0, 0, 0, 82),
            2.4,
        );
        // Metallic silver tonearm shaft
        let arm_col = if dark {
            Color::rgb(225, 232, 246)
        } else {
            Color::rgb(68, 78, 102)
        };
        self.draw_line(pivot_x, pivot_y, tip_x, tip_y, arm_col, 1.9);
        // Cartridge head glow
        self.fill_circle(
            tip_x,
            tip_y,
            2.4,
            if t > 0.5 { palette[0].lerp(Color::WHITE, 0.45) } else { arm_col },
        );
        // Pivot base
        self.fill_circle(pivot_x, pivot_y, 3.8, Color::rgb(30, 34, 48));
        self.stroke_circle(pivot_x, pivot_y, 3.8, arm_col.with_alpha(0.85), 1.1);
        self.fill_circle(pivot_x, pivot_y, 1.4, Color::WHITE);
    }
}

fn decode_album_art(
    rt: &ID2D1RenderTarget,
    wic: &IWICImagingFactory,
    bytes: &[u8],
) -> Option<(ID2D1Bitmap, ID2D1Bitmap, [Color; 3])> {
    unsafe {
        let stream = wic.CreateStream().ok()?;
        stream.InitializeFromMemory(bytes).ok()?;
        let decoder = wic
            .CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnLoad)
            .ok()?;
        let frame = decoder.GetFrame(0).ok()?;
        let mut src_w = 0u32;
        let mut src_h = 0u32;
        frame.GetSize(&mut src_w, &mut src_h).ok()?;
        if src_w == 0 || src_h == 0 {
            return None;
        }

        // Center-crop to square so YouTube 16:9 thumbnails fill album tiles cleanly!
        let side = src_w.min(src_h);
        let crop_rect = WICRect {
            X: ((src_w - side) / 2) as i32,
            Y: ((src_h - side) / 2) as i32,
            Width: side as i32,
            Height: side as i32,
        };
        let clipper = wic.CreateBitmapClipper().ok()?;
        clipper.Initialize(&frame, &crop_rect).ok()?;

        // 1. Sharp 128x128 cover bitmap
        let cover_scaler = wic.CreateBitmapScaler().ok()?;
        cover_scaler
            .Initialize(&clipper, 128, 128, WICBitmapInterpolationModeFant)
            .ok()?;
        let cover_conv = wic.CreateFormatConverter().ok()?;
        cover_conv
            .Initialize(
                &cover_scaler,
                &GUID_WICPixelFormat32bppPBGRA,
                WICBitmapDitherTypeNone,
                None,
                0.0,
                WICBitmapPaletteTypeCustom,
            )
            .ok()?;
        let cover_bmp = rt.CreateBitmapFromWicBitmap(&cover_conv, None).ok()?;

        // 2. Tiny 48x48 downsampled buffer for dominant palette + Gaussian-like 3-pass box blur
        const BW: usize = 48;
        const BH: usize = 48;
        let blur_scaler = wic.CreateBitmapScaler().ok()?;
        blur_scaler
            .Initialize(&clipper, BW as u32, BH as u32, WICBitmapInterpolationModeFant)
            .ok()?;
        let blur_conv = wic.CreateFormatConverter().ok()?;
        blur_conv
            .Initialize(
                &blur_scaler,
                &GUID_WICPixelFormat32bppPBGRA,
                WICBitmapDitherTypeNone,
                None,
                0.0,
                WICBitmapPaletteTypeCustom,
            )
            .ok()?;
        let mut pixels = vec![0u8; BW * BH * 4];
        blur_conv
            .CopyPixels(std::ptr::null(), (BW * 4) as u32, &mut pixels)
            .ok()?;

        let palette = extract_vibrant_palette(&pixels, BW, BH);
        box_blur_bgra(&mut pixels, BW, BH, 4);

        let props = D2D1_BITMAP_PROPERTIES {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
        };
        let blurred_bmp = rt
            .CreateBitmap(
                D2D_SIZE_U {
                    width: BW as u32,
                    height: BH as u32,
                },
                Some(pixels.as_ptr() as *const _),
                (BW * 4) as u32,
                &props,
            )
            .ok()?;

        Some((cover_bmp, blurred_bmp, palette))
    }
}

fn extract_vibrant_palette(bgra: &[u8], w: usize, h: usize) -> [Color; 3] {
    // Sample 3 spatial zones (upper-left, middle, lower-right) weighted by saturation so dull grays don't dominate
    let zones = [
        (0, w * 2 / 3, 0, h * 2 / 3),
        (w / 6, w * 5 / 6, h / 6, h * 5 / 6),
        (w / 3, w, h / 3, h),
    ];
    let defaults = [Color::BRAND_CYAN, Color::BRAND_INDIGO, Color::BRAND_PURPLE];
    let mut out = defaults;

    for (zi, &(x0, x1, y0, y1)) in zones.iter().enumerate() {
        let mut sr = 0.0f32;
        let mut sg = 0.0f32;
        let mut sb = 0.0f32;
        let mut sw = 0.0f32;
        for y in y0..y1 {
            for x in x0..x1 {
                let idx = (y * w + x) * 4;
                let a = bgra[idx + 3] as f32 / 255.0;
                if a < 0.2 {
                    continue;
                }
                let b = (bgra[idx] as f32 / 255.0) / a;
                let g = (bgra[idx + 1] as f32 / 255.0) / a;
                let r = (bgra[idx + 2] as f32 / 255.0) / a;
                let maxc = r.max(g).max(b);
                let minc = r.min(g).min(b);
                let sat = if maxc > 0.01 { (maxc - minc) / maxc } else { 0.0 };
                let lum = 0.299 * r + 0.587 * g + 0.114 * b;
                // Favor vivid midtones
                let weight = 0.12 + sat * sat * 2.8 * (1.0 - (lum - 0.5).abs() * 1.4).max(0.15);
                sr += r * weight;
                sg += g * weight;
                sb += b * weight;
                sw += weight;
            }
        }
        if sw > 0.1 {
            out[zi] = enhance_ambient_color(sr / sw, sg / sw, sb / sw);
        }
    }
    out
}

fn enhance_ambient_color(r: f32, g: f32, b: f32) -> Color {
    // Convert RGB -> HSV, gently boost saturation and clamp value so glow stays luminous & tasteful
    let maxc = r.max(g).max(b);
    let minc = r.min(g).min(b);
    let d = maxc - minc;
    let h = if d < 1e-4 {
        240.0 // subtle indigo tint for pure grayscale covers
    } else if maxc == r {
        60.0 * (((g - b) / d).rem_euclid(6.0))
    } else if maxc == g {
        60.0 * ((b - r) / d + 2.0)
    } else {
        60.0 * ((r - g) / d + 4.0)
    };
    let s = if maxc > 1e-4 { d / maxc } else { 0.0 };
    let s_new = if d < 0.05 { 0.35 } else { (s * 1.25).clamp(0.45, 0.88) };
    let v_new = maxc.clamp(0.55, 0.92);

    let c = v_new * s_new;
    let x = c * (1.0 - ((h / 60.0).rem_euclid(2.0) - 1.0).abs());
    let m = v_new - c;
    let (rr, gg, bb) = if h < 60.0 {
        (c, x, 0.0)
    } else if h < 120.0 {
        (x, c, 0.0)
    } else if h < 180.0 {
        (0.0, c, x)
    } else if h < 240.0 {
        (0.0, x, c)
    } else if h < 300.0 {
        (x, 0.0, c)
    } else {
        (c, 0.0, x)
    };
    Color {
        r: (rr + m).clamp(0.0, 1.0),
        g: (gg + m).clamp(0.0, 1.0),
        b: (bb + m).clamp(0.0, 1.0),
        a: 1.0,
    }
}

/// Fast 3-pass separable box blur on tiny 48x48 PBGRA buffer (smooth Gaussian approximation, <0.2ms).
fn box_blur_bgra(buf: &mut [u8], w: usize, h: usize, radius: usize) {
    let mut tmp = vec![0u8; buf.len()];
    let r = radius as isize;
    let win = (radius * 2 + 1) as u32;

    for _ in 0..3 {
        // Horizontal pass
        for y in 0..h {
            for x in 0..w {
                let (mut b, mut g, mut cr, mut a) = (0u32, 0u32, 0u32, 0u32);
                for dx in -r..=r {
                    let sx = (x as isize + dx).clamp(0, (w - 1) as isize) as usize;
                    let idx = (y * w + sx) * 4;
                    b += buf[idx] as u32;
                    g += buf[idx + 1] as u32;
                    cr += buf[idx + 2] as u32;
                    a += buf[idx + 3] as u32;
                }
                let dst = (y * w + x) * 4;
                tmp[dst] = (b / win) as u8;
                tmp[dst + 1] = (g / win) as u8;
                tmp[dst + 2] = (cr / win) as u8;
                tmp[dst + 3] = (a / win) as u8;
            }
        }
        // Vertical pass
        for y in 0..h {
            for x in 0..w {
                let (mut b, mut g, mut cr, mut a) = (0u32, 0u32, 0u32, 0u32);
                for dy in -r..=r {
                    let sy = (y as isize + dy).clamp(0, (h - 1) as isize) as usize;
                    let idx = (sy * w + x) * 4;
                    b += tmp[idx] as u32;
                    g += tmp[idx + 1] as u32;
                    cr += tmp[idx + 2] as u32;
                    a += tmp[idx + 3] as u32;
                }
                let dst = (y * w + x) * 4;
                buf[dst] = (b / win) as u8;
                buf[dst + 1] = (g / win) as u8;
                buf[dst + 2] = (cr / win) as u8;
                buf[dst + 3] = (a / win) as u8;
            }
        }
    }
}

fn load_exe_icon_bitmap(
    rt: &ID2D1RenderTarget,
    wic: &IWICImagingFactory,
    path: &str,
) -> Option<ID2D1Bitmap> {
    unsafe {
        let wide = to_wide(path);
        let mut shfi = SHFILEINFOW::default();
        let res = SHGetFileInfoW(
            PCWSTR(wide.as_ptr()),
            Default::default(),
            Some(&mut shfi),
            std::mem::size_of::<SHFILEINFOW>() as u32,
            SHGFI_ICON | SHGFI_LARGEICON,
        );
        if res == 0 || shfi.hIcon.is_invalid() {
            return None;
        }
        let hicon = shfi.hIcon;
        let bmp_res = (|| -> windows::core::Result<ID2D1Bitmap> {
            let wic_bmp = wic.CreateBitmapFromHICON(hicon)?;
            let converter = wic.CreateFormatConverter()?;
            converter.Initialize(
                &wic_bmp,
                &GUID_WICPixelFormat32bppPBGRA,
                WICBitmapDitherTypeNone,
                None,
                0.0,
                WICBitmapPaletteTypeCustom,
            )?;
            rt.CreateBitmapFromWicBitmap(&converter, None)
        })();
        let _ = DestroyIcon(hicon);
        bmp_res.ok()
    }
}
