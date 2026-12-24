//! A texture that many small images share.

use std::ffi::c_void;
use std::ptr::NonNull;

use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2_metal::{MTLDevice, MTLOrigin, MTLPixelFormat, MTLRegion, MTLResource, MTLSize, MTLTexture};

use crate::gfx::gpu::{Device, Texture, make_texture};

/// Empty pixels between neighbours, so filtering never mixes them.
const GAP: usize = 1;

pub struct Atlas {
    pub texture: Texture,
    size: usize,
    bytes_per_pixel: usize,
    /// Images are packed left to right in rows; each row is as tall as its tallest image.
    x: usize,
    y: usize,
    row_height: usize,
}

impl Atlas {
    pub fn new(device: &ProtocolObject<dyn MTLDevice>, size: usize, format: MTLPixelFormat) -> Option<Self> {
        Some(Self {
            texture: make_texture(device, size, size, format, false)?,
            size,
            bytes_per_pixel: if format == MTLPixelFormat::R8Unorm { 1 } else { 4 },
            x: 0,
            y: 0,
            row_height: 0,
        })
    }

    pub fn device(&self) -> Device {
        self.texture.device()
    }

    /// True when little room is left. Checked between frames, so that one frame's images always fit.
    pub fn is_nearly_full(&self) -> bool {
        self.y + self.row_height > self.size * 2 / 3
    }

    /// Copies an image in and returns where it is, or `None` if there is no room.
    pub fn insert(&mut self, width: usize, height: usize, pixels: &[u8]) -> Option<(usize, usize)> {
        debug_assert_eq!(pixels.len(), width * height * self.bytes_per_pixel);
        if width == 0 || height == 0 || width + GAP > self.size {
            return None;
        }
        if self.x + width + GAP > self.size {
            self.y += self.row_height;
            self.x = 0;
            self.row_height = 0;
        }
        if self.y + height + GAP > self.size {
            return None;
        }
        let (x, y) = (self.x, self.y);
        self.x += width + GAP;
        self.row_height = self.row_height.max(height + GAP);
        upload(&self.texture, x, y, width, height, pixels, self.bytes_per_pixel);
        Some((x, y))
    }
}

pub fn upload(
    texture: &Retained<ProtocolObject<dyn MTLTexture>>,
    x: usize,
    y: usize,
    width: usize,
    height: usize,
    pixels: &[u8],
    bytes_per_pixel: usize,
) {
    let region = MTLRegion { origin: MTLOrigin { x, y, z: 0 }, size: MTLSize { width, height, depth: 1 } };
    let Some(data) = NonNull::new(pixels.as_ptr().cast_mut().cast::<c_void>()) else { return };
    // SAFETY: the region lies within the texture and `pixels` holds exactly that many rows.
    unsafe {
        texture.replaceRegion_mipmapLevel_withBytes_bytesPerRow(region, 0, data, width * bytes_per_pixel);
    }
}
