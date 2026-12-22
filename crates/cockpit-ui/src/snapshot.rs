use std::ffi::c_void;
use std::ptr::NonNull;

use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2_metal::{
    MTLCommandBuffer, MTLCreateSystemDefaultDevice, MTLDevice, MTLOrigin, MTLRegion, MTLSize,
    MTLStorageMode, MTLTexture, MTLTextureDescriptor, MTLTextureUsage,
};

use crate::{Canvas, Dashboard, FontAtlas, PIXEL_FORMAT, Renderer, WIDTH};

pub struct Snapshot {
    canvas: Canvas,
    renderer: Renderer,
    target: Retained<ProtocolObject<dyn MTLTexture>>,
    size: [usize; 2],
    pixels: Vec<u8>,
}

impl Snapshot {
    pub fn new(size: [usize; 2]) -> Result<Self, String> {
        let device = MTLCreateSystemDefaultDevice().ok_or("no Metal device")?;
        let canvas = Canvas::new(FontAtlas::new(size[0] as f32 / WIDTH));
        let renderer = Renderer::new(device.clone(), &canvas.fonts)?;
        let descriptor = unsafe {
            MTLTextureDescriptor::texture2DDescriptorWithPixelFormat_width_height_mipmapped(
                PIXEL_FORMAT,
                size[0],
                size[1],
                false,
            )
        };
        descriptor.setUsage(MTLTextureUsage::RenderTarget);
        descriptor.setStorageMode(MTLStorageMode::Shared);
        let target = device.newTextureWithDescriptor(&descriptor).ok_or("no preview texture")?;
        Ok(Self { canvas, renderer, target, size, pixels: vec![0; size[0] * size[1] * 4] })
    }

    pub fn size(&self) -> [usize; 2] {
        self.size
    }

    pub fn render(&mut self, dashboard: &mut Dashboard, now: f64) -> Option<&[u8]> {
        if let Some(artwork) = dashboard.take_artwork() {
            self.renderer.set_artwork(&artwork);
        }
        dashboard.draw(&mut self.canvas, now);
        self.renderer.render(&self.canvas, &self.target, None)?.waitUntilCompleted();
        let [width, height] = self.size;
        let region = MTLRegion {
            origin: MTLOrigin { x: 0, y: 0, z: 0 },
            size: MTLSize { width, height, depth: 1 },
        };
        unsafe {
            self.target.getBytes_bytesPerRow_fromRegion_mipmapLevel(
                NonNull::from(self.pixels.as_mut_slice()).cast::<c_void>(),
                width * 4,
                region,
                0,
            );
        }
        for pixel in self.pixels.chunks_exact_mut(4) {
            pixel.swap(0, 2);
        }
        Some(&self.pixels)
    }
}
