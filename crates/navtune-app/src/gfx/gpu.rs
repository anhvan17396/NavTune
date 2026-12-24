//! The Metal side: device, pipeline, textures shared by all windows, and turning a list of shapes into pixels.
//! Created when the first window opens and dropped when the last one closes, so an idle NavTune holds no GPU memory.

use std::collections::HashMap;
use std::ptr::NonNull;

use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2_foundation::NSString;
use objc2_io_surface::IOSurfaceRef;
use objc2_metal::{
    MTLBlendFactor, MTLBlitCommandEncoder, MTLBuffer, MTLClearColor, MTLCommandBuffer,
    MTLCommandBufferStatus, MTLCommandEncoder, MTLCommandQueue, MTLCreateSystemDefaultDevice, MTLDevice, MTLLibrary, MTLLoadAction, MTLOrigin, MTLPixelFormat,
    MTLPrimitiveType, MTLRegion, MTLRenderCommandEncoder, MTLRenderPassDescriptor, MTLRenderPipelineDescriptor,
    MTLRenderPipelineState, MTLResourceOptions, MTLSize, MTLStoreAction, MTLTexture, MTLTextureDescriptor,
    MTLTextureUsage,
};

use crate::gfx::atlas::{Atlas, upload};
use crate::gfx::canvas::Canvas;
use crate::gfx::image::{AlbumArt, Pixels};
use crate::gfx::text::TextCache;
use crate::ui::theme::Color;

pub type Texture = Retained<ProtocolObject<dyn MTLTexture>>;
pub type Device = Retained<ProtocolObject<dyn MTLDevice>>;
type Buffer = Retained<ProtocolObject<dyn MTLBuffer>>;
type Commands = Retained<ProtocolObject<dyn MTLCommandBuffer>>;

pub const PIXEL_FORMAT: MTLPixelFormat = MTLPixelFormat::BGRA8Unorm;
const GLYPH_ATLAS: usize = 2048;

#[repr(u8)]
#[derive(Clone, Copy, PartialEq)]
pub enum ShapeKind {
    Rectangle,
    RoundedBox,
    RoundedOutline,
    Segment,
    Polyline,
    Polygon,
    Area,
    Glyphs,
}

#[repr(u8)]
#[derive(Clone, Copy, PartialEq)]
pub enum PaintKind {
    Solid,
    Linear,
    Radial,
    /// Icons and colored text, from the picture atlas.
    Picture,
    Cover,
    Backdrop,
    Video,
}

/// One shape. Matches `Instance` in shader.metal.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Instance {
    pub quad: [f32; 4],
    pub clip: [f32; 4],
    pub shape: [f32; 4],
    pub params: [f32; 4],
    pub axis: [f32; 4],
    pub colors: [[u16; 4]; 4],
    pub stops: [u16; 4],
    pub shape_kind: ShapeKind,
    pub paint_kind: PaintKind,
    pub count: u16,
    pub first: u32,
}

const _: () = assert!(size_of::<Instance>() == 128);

#[repr(C)]
struct View {
    size: [f32; 2],
    scale: f32,
    padding: f32,
}

/// The shapes of one frame.
#[derive(Default)]
pub struct Shapes {
    pub instances: Vec<Instance>,
    pub points: Vec<[f32; 2]>,
}

pub struct Gpu {
    device: Device,
    queue: Retained<ProtocolObject<dyn MTLCommandQueue>>,
    pipeline: Retained<ProtocolObject<dyn MTLRenderPipelineState>>,
    /// Shown where a picture hasn't been loaded.
    blank: Texture,
    pub(super) glyphs: Atlas,
    pub(super) pictures: Option<Atlas>,
    pub(super) text: TextCache,
    /// Places in the picture atlas by path and size; `None` when there is no icon to show.
    pub(super) icons: HashMap<(String, u32), Option<[f32; 4]>>,
    pub art: AlbumArt,
    video: Option<Texture>,
    shapes: Shapes,
    /// Memory of earlier frames, to be used again.
    frames: Vec<FrameMemory>,
}

/// What the GPU reads while it draws a frame.
struct FrameMemory {
    instances: Buffer,
    points: Buffer,
    /// Belongs to these until they are done.
    user: Commands,
}

impl Gpu {
    pub fn new() -> Result<Self, String> {
        let device = MTLCreateSystemDefaultDevice().ok_or("this Mac has no Metal device")?;
        let queue = device.newCommandQueue().ok_or("no command queue")?;
        let source = NSString::from_str(include_str!("shader.metal"));
        let library = device
            .newLibraryWithSource_options_error(&source, None)
            .map_err(|e| format!("shader: {}", e.localizedDescription()))?;
        let function = |name: &str| {
            library.newFunctionWithName(&NSString::from_str(name)).ok_or_else(|| format!("no function {name}"))
        };

        let descriptor = MTLRenderPipelineDescriptor::new();
        let (vertex, fragment) = (function("quad_vertex")?, function("quad_fragment")?);
        descriptor.setVertexFunction(Some(&vertex));
        descriptor.setFragmentFunction(Some(&fragment));
        // SAFETY: attachment 0 always exists.
        let target = unsafe { descriptor.colorAttachments().objectAtIndexedSubscript(0) };
        target.setPixelFormat(PIXEL_FORMAT);
        target.setBlendingEnabled(true);
        target.setSourceRGBBlendFactor(MTLBlendFactor::One);
        target.setSourceAlphaBlendFactor(MTLBlendFactor::One);
        target.setDestinationRGBBlendFactor(MTLBlendFactor::OneMinusSourceAlpha);
        target.setDestinationAlphaBlendFactor(MTLBlendFactor::OneMinusSourceAlpha);
        let pipeline = device
            .newRenderPipelineStateWithDescriptor_error(&descriptor)
            .map_err(|e| format!("pipeline: {}", e.localizedDescription()))?;

        let blank = make_texture(&device, 1, 1, PIXEL_FORMAT, false).ok_or("no texture")?;
        upload(&blank, 0, 0, 1, 1, &[0; 4], 4);
        let glyphs = Atlas::new(&device, GLYPH_ATLAS, MTLPixelFormat::R8Unorm).ok_or("no glyph texture")?;
        Ok(Self {
            device,
            queue,
            pipeline,
            blank,
            glyphs,
            pictures: None,
            text: TextCache::default(),
            icons: HashMap::new(),
            art: AlbumArt::default(),
            video: None,
            shapes: Shapes::default(),
            frames: Vec::new(),
        })
    }

    pub fn device(&self) -> &Device {
        &self.device
    }

    /// The picture shown by `Canvas::draw_video`. Its memory is used as it is, without copying.
    pub fn set_video(&mut self, picture: Option<&IOSurfaceRef>) {
        self.video = picture.and_then(|picture| {
            let descriptor = texture_descriptor(PIXEL_FORMAT, picture.width(), picture.height(), false);
            descriptor.setUsage(MTLTextureUsage::ShaderRead);
            self.device.newTextureWithDescriptor_iosurface_plane(&descriptor, picture, 0)
        });
    }

    pub fn video_size(&self) -> Option<(f32, f32)> {
        self.video.as_ref().map(|texture| (texture.width() as f32, texture.height() as f32))
    }

    /// A texture of its own, with smaller versions for drawing it small.
    pub(super) fn upload_picture(&self, pixels: &Pixels) -> Option<Texture> {
        let texture = make_texture(&self.device, pixels.width, pixels.height, PIXEL_FORMAT, true)?;
        upload(&texture, 0, 0, pixels.width, pixels.height, &pixels.bgra, 4);
        if texture.mipmapLevelCount() > 1 {
            let commands = self.queue.commandBuffer()?;
            let encoder = commands.blitCommandEncoder()?;
            encoder.generateMipmapsForTexture(&texture);
            encoder.endEncoding();
            commands.commit();
        }
        Some(texture)
    }

    /// Starts over when the shared textures run low. What is on screen is drawn into them again as needed.
    fn make_room(&mut self) {
        if self.glyphs.is_nearly_full() {
            if let Some(atlas) = Atlas::new(&self.device, GLYPH_ATLAS, MTLPixelFormat::R8Unorm) {
                self.glyphs = atlas;
                self.text.forget_images();
            }
        }
        if self.pictures.as_ref().is_some_and(Atlas::is_nearly_full) {
            self.pictures = None;
            self.icons.clear();
            self.text.forget_images();
        }
    }

    /// Collects the shapes that `draw` puts on the canvas and encodes them into `target`.
    pub fn encode(
        &mut self,
        target: &ProtocolObject<dyn MTLTexture>,
        size: (f32, f32),
        scale: f32,
        draw: impl FnOnce(&mut Canvas<'_>),
    ) -> Option<Commands> {
        self.make_room();
        let mut shapes = std::mem::take(&mut self.shapes);
        shapes.instances.clear();
        shapes.points.clear();
        let mut canvas = Canvas::new(self, shapes, size, scale);
        draw(&mut canvas);
        let (background, shapes) = canvas.finish();
        let commands = self.submit(target, size, scale, background, &shapes);
        self.shapes = shapes;
        commands
    }

    fn submit(
        &mut self,
        target: &ProtocolObject<dyn MTLTexture>,
        size: (f32, f32),
        scale: f32,
        background: Color,
        shapes: &Shapes,
    ) -> Option<Commands> {
        let pass = MTLRenderPassDescriptor::new();
        // SAFETY: attachment 0 always exists.
        let attachment = unsafe { pass.colorAttachments().objectAtIndexedSubscript(0) };
        attachment.setTexture(Some(target));
        attachment.setLoadAction(MTLLoadAction::Clear);
        attachment.setStoreAction(MTLStoreAction::Store);
        let alpha = background.a as f64;
        attachment.setClearColor(MTLClearColor {
            red: background.r as f64 * alpha,
            green: background.g as f64 * alpha,
            blue: background.b as f64 * alpha,
            alpha,
        });

        let commands = self.queue.commandBuffer()?;
        let encoder = commands.renderCommandEncoderWithDescriptor(&pass)?;
        if !shapes.instances.is_empty() {
            let is_free = |frame: &FrameMemory| frame.user.status() == MTLCommandBufferStatus::Completed;
            let spare = self.frames.iter().position(is_free).map(|i| self.frames.swap_remove(i));
            let (instances, points) = spare.map(|frame| (frame.instances, frame.points)).unzip();
            let instances = self.fill(instances, &shapes.instances)?;
            let points = self.fill(points, if shapes.points.is_empty() { &[[0.0; 2]] } else { &shapes.points })?;
            let view = View { size: [size.0, size.1], scale, padding: 0.0 };
            let textures = [
                Some(&self.glyphs.texture),
                self.pictures.as_ref().map(|a| &a.texture),
                self.art.cover.as_ref(),
                self.art.backdrop.as_ref(),
                self.video.as_ref(),
            ];
            encoder.setRenderPipelineState(&self.pipeline);
            // SAFETY: the buffers match the layouts the shader expects and live until the commands complete.
            unsafe {
                encoder.setVertexBuffer_offset_atIndex(Some(&instances), 0, 0);
                encoder.setVertexBytes_length_atIndex(NonNull::from(&view).cast(), size_of::<View>(), 1);
                encoder.setFragmentBuffer_offset_atIndex(Some(&instances), 0, 0);
                encoder.setFragmentBytes_length_atIndex(NonNull::from(&view).cast(), size_of::<View>(), 1);
                encoder.setFragmentBuffer_offset_atIndex(Some(&points), 0, 2);
                for (index, texture) in textures.into_iter().enumerate() {
                    encoder.setFragmentTexture_atIndex(Some(texture.unwrap_or(&self.blank)), index);
                }
                encoder.drawPrimitives_vertexStart_vertexCount_instanceCount(
                    MTLPrimitiveType::TriangleStrip,
                    0,
                    4,
                    shapes.instances.len(),
                );
            }
            self.frames.push(FrameMemory { instances, points, user: commands.clone() });
        }
        encoder.endEncoding();
        Some(commands)
    }

    /// Copies `items` to `buffer`, or to a new one if that is missing or too small.
    fn fill<T: Copy>(&self, buffer: Option<Buffer>, items: &[T]) -> Option<Buffer> {
        let length = size_of_val(items);
        let buffer = match buffer.filter(|buffer| buffer.length() >= length) {
            Some(buffer) => buffer,
            None => {
                let room = length.next_power_of_two().max(4096);
                self.device.newBufferWithLength_options(room, MTLResourceOptions::StorageModeShared)?
            }
        };
        // SAFETY: the buffer is long enough, and the GPU isn't using it.
        unsafe { buffer.contents().cast::<T>().copy_from_nonoverlapping(NonNull::from(items).cast(), items.len()) };
        Some(buffer)
    }

    /// Draws into memory instead of a window.
    pub fn render_offscreen(
        &mut self,
        size: (f32, f32),
        scale: f32,
        draw: impl FnOnce(&mut Canvas<'_>),
    ) -> Option<Pixels> {
        let (width, height) = ((size.0 * scale).ceil() as usize, (size.1 * scale).ceil() as usize);
        let target = make_texture(&self.device, width, height, PIXEL_FORMAT, false)?;
        let commands = self.encode(&target, size, scale, draw)?;
        commands.commit();
        commands.waitUntilCompleted();
        let mut bgra = vec![0; width * height * 4];
        let region =
            MTLRegion { origin: MTLOrigin { x: 0, y: 0, z: 0 }, size: MTLSize { width, height, depth: 1 } };
        // SAFETY: `bgra` has room for every row of the texture, and the GPU is done with it.
        unsafe {
            target.getBytes_bytesPerRow_fromRegion_mipmapLevel(
                NonNull::new(bgra.as_mut_ptr().cast())?,
                width * 4,
                region,
                0,
            );
        }
        Some(Pixels { width, height, bgra })
    }
}

pub fn make_texture(
    device: &ProtocolObject<dyn MTLDevice>,
    width: usize,
    height: usize,
    format: MTLPixelFormat,
    mipmapped: bool,
) -> Option<Texture> {
    let descriptor = texture_descriptor(format, width, height, mipmapped);
    descriptor.setUsage(MTLTextureUsage::ShaderRead | MTLTextureUsage::RenderTarget);
    device.newTextureWithDescriptor(&descriptor)
}

fn texture_descriptor(
    format: MTLPixelFormat,
    width: usize,
    height: usize,
    mipmapped: bool,
) -> Retained<MTLTextureDescriptor> {
    // SAFETY: plain values; sizes are checked by Metal.
    unsafe {
        MTLTextureDescriptor::texture2DDescriptorWithPixelFormat_width_height_mipmapped(
            format, width, height, mipmapped,
        )
    }
}
