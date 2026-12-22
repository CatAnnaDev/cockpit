use std::ffi::c_void;
use std::mem::size_of_val;
use std::ptr::NonNull;

use cockpit_proto::Artwork;
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2_foundation::NSString;
use objc2_metal::{
    MTLBlendFactor, MTLBuffer, MTLClearColor, MTLCommandBuffer, MTLCommandEncoder, MTLCommandQueue,
    MTLDevice, MTLDrawable, MTLLibrary, MTLLoadAction, MTLOrigin, MTLPixelFormat, MTLPrimitiveType,
    MTLRegion, MTLRenderCommandEncoder, MTLRenderPassDescriptor, MTLRenderPipelineDescriptor,
    MTLRenderPipelineState, MTLResourceOptions, MTLScissorRect, MTLSize, MTLStorageMode, MTLStoreAction, MTLTexture,
    MTLTextureDescriptor, MTLTextureType, MTLTextureUsage,
};

use crate::canvas::{Canvas, Rect};
use crate::font::{ATLAS_HEIGHT, ATLAS_WIDTH, FontAtlas};
use crate::{HEIGHT, WIDTH};

const FRAMES: usize = 3;
const SAMPLES: usize = 4;
pub const PIXEL_FORMAT: MTLPixelFormat = MTLPixelFormat::BGRA8Unorm;

type Device = ProtocolObject<dyn MTLDevice>;
type Texture = ProtocolObject<dyn MTLTexture>;
type Commands = Retained<ProtocolObject<dyn MTLCommandBuffer>>;

#[derive(Default)]
struct Frame {
    vertices: Option<Retained<ProtocolObject<dyn MTLBuffer>>>,
    commands: Option<Commands>,
}

pub struct Renderer {
    device: Retained<Device>,
    queue: Retained<ProtocolObject<dyn MTLCommandQueue>>,
    pipeline: Retained<ProtocolObject<dyn MTLRenderPipelineState>>,
    atlas: Retained<Texture>,
    artwork: Option<Retained<Texture>>,
    multisample: Option<Retained<Texture>>,
    frames: [Frame; FRAMES],
    index: usize,
}

fn upload(
    device: &Device,
    format: MTLPixelFormat,
    (width, height): (usize, usize),
    pixels: &[u8],
) -> Option<Retained<Texture>> {
    let stride = pixels.len() / height.max(1);
    if width == 0 || height == 0 || stride < width || !pixels.len().is_multiple_of(height) {
        return None;
    }
    let descriptor = unsafe {
        MTLTextureDescriptor::texture2DDescriptorWithPixelFormat_width_height_mipmapped(
            format, width, height, false,
        )
    };
    let texture = device.newTextureWithDescriptor(&descriptor)?;
    let region = MTLRegion {
        origin: MTLOrigin { x: 0, y: 0, z: 0 },
        size: MTLSize { width, height, depth: 1 },
    };
    let bytes = NonNull::from(pixels).cast::<c_void>();
    unsafe { texture.replaceRegion_mipmapLevel_withBytes_bytesPerRow(region, 0, bytes, stride) };
    Some(texture)
}

fn scissor(clip: Rect, target: &Texture) -> Option<MTLScissorRect> {
    let span = |start: f32, length: f32, scale: f32, limit: usize| {
        let first = (start * scale).round().clamp(0.0, limit as f32) as usize;
        let last = ((start + length) * scale).round().clamp(0.0, limit as f32) as usize;
        (last > first).then_some((first, last - first))
    };
    let (columns, rows) = (target.width(), target.height());
    let (x, width) = span(clip.x, clip.w, columns as f32 / WIDTH, columns)?;
    let (y, height) = span(clip.y, clip.h, rows as f32 / HEIGHT, rows)?;
    Some(MTLScissorRect { x, y, width, height })
}

fn build_pipeline(
    device: &Device,
) -> Result<Retained<ProtocolObject<dyn MTLRenderPipelineState>>, String> {
    let source = NSString::from_str(include_str!("shaders.metal"));
    let library = device
        .newLibraryWithSource_options_error(&source, None)
        .map_err(|error| error.localizedDescription().to_string())?;
    let function = |name| library.newFunctionWithName(&NSString::from_str(name));
    let descriptor = MTLRenderPipelineDescriptor::new();
    descriptor.setVertexFunction(function("vertex_main").as_deref());
    descriptor.setFragmentFunction(function("fragment_main").as_deref());
    descriptor.setRasterSampleCount(SAMPLES);
    let color = unsafe { descriptor.colorAttachments().objectAtIndexedSubscript(0) };
    color.setPixelFormat(PIXEL_FORMAT);
    color.setBlendingEnabled(true);
    color.setSourceRGBBlendFactor(MTLBlendFactor::One);
    color.setSourceAlphaBlendFactor(MTLBlendFactor::One);
    color.setDestinationRGBBlendFactor(MTLBlendFactor::OneMinusSourceAlpha);
    color.setDestinationAlphaBlendFactor(MTLBlendFactor::OneMinusSourceAlpha);
    device
        .newRenderPipelineStateWithDescriptor_error(&descriptor)
        .map_err(|error| error.localizedDescription().to_string())
}

impl Renderer {
    pub fn new(device: Retained<Device>, fonts: &FontAtlas) -> Result<Self, String> {
        Ok(Self {
            queue: device.newCommandQueue().ok_or("no command queue")?,
            pipeline: build_pipeline(&device)?,
            atlas: upload(
                &device,
                MTLPixelFormat::R8Unorm,
                (ATLAS_WIDTH, ATLAS_HEIGHT),
                &fonts.pixels,
            )
            .ok_or("no atlas texture")?,
            artwork: None,
            multisample: None,
            frames: Default::default(),
            index: 0,
            device,
        })
    }

    pub fn set_artwork(&mut self, artwork: &Artwork) {
        let side = usize::from(artwork.side);
        let is_complete = artwork.rgba.len() == side * side * 4;
        self.artwork = is_complete
            .then(|| {
                upload(&self.device, MTLPixelFormat::RGBA8Unorm, (side, side), &artwork.rgba)
            })
            .flatten();
    }

    fn multisample_for(&mut self, target: &Texture) -> Option<Retained<Texture>> {
        let (width, height) = (target.width(), target.height());
        if let Some(texture) = &self.multisample
            && (texture.width(), texture.height()) == (width, height)
        {
            return Some(texture.clone());
        }
        let descriptor = unsafe {
            MTLTextureDescriptor::texture2DDescriptorWithPixelFormat_width_height_mipmapped(
                PIXEL_FORMAT,
                width,
                height,
                false,
            )
        };
        descriptor.setTextureType(MTLTextureType::Type2DMultisample);
        unsafe { descriptor.setSampleCount(SAMPLES) };
        descriptor.setStorageMode(MTLStorageMode::Memoryless);
        descriptor.setUsage(MTLTextureUsage::RenderTarget);
        self.multisample = self.device.newTextureWithDescriptor(&descriptor);
        self.multisample.clone()
    }

    fn upload_vertices(&mut self, canvas: &Canvas) -> Option<Retained<ProtocolObject<dyn MTLBuffer>>> {
        self.index = (self.index + 1) % FRAMES;
        let frame = &mut self.frames[self.index];
        if let Some(commands) = frame.commands.take() {
            commands.waitUntilCompleted();
        }
        let size = size_of_val(canvas.vertices.as_slice());
        if frame.vertices.as_ref().is_none_or(|buffer| buffer.length() < size) {
            frame.vertices = self.device.newBufferWithLength_options(
                size.next_power_of_two().max(1 << 18),
                MTLResourceOptions::StorageModeShared,
            );
        }
        let buffer = frame.vertices.clone()?;
        unsafe {
            canvas
                .vertices
                .as_ptr()
                .copy_to_nonoverlapping(buffer.contents().cast().as_ptr(), canvas.vertices.len());
        }
        Some(buffer)
    }

    pub fn render(
        &mut self,
        canvas: &Canvas,
        target: &Texture,
        drawable: Option<&ProtocolObject<dyn MTLDrawable>>,
    ) -> Option<Commands> {
        let multisample = self.multisample_for(target)?;
        let vertices = self.upload_vertices(canvas)?;
        let pass = MTLRenderPassDescriptor::new();
        let color = unsafe { pass.colorAttachments().objectAtIndexedSubscript(0) };
        color.setTexture(Some(&multisample));
        color.setResolveTexture(Some(target));
        color.setLoadAction(MTLLoadAction::Clear);
        color.setStoreAction(MTLStoreAction::MultisampleResolve);
        let [red, green, blue] = canvas.palette.background.map(|value| f64::from(value) / 255.0);
        color.setClearColor(MTLClearColor { red, green, blue, alpha: 1.0 });
        let commands = self.queue.commandBuffer()?;
        let encoder = commands.renderCommandEncoderWithDescriptor(&pass)?;
        let viewport = [WIDTH, HEIGHT];
        encoder.setRenderPipelineState(&self.pipeline);
        unsafe {
            encoder.setVertexBuffer_offset_atIndex(Some(&vertices), 0, 0);
            encoder.setVertexBytes_length_atIndex(
                NonNull::from(&viewport).cast(),
                size_of_val(&viewport),
                1,
            );
            encoder.setFragmentTexture_atIndex(Some(&self.atlas), 0);
            let artwork = self.artwork.as_ref().unwrap_or(&self.atlas);
            encoder.setFragmentTexture_atIndex(Some(artwork), 1);
        }
        let ends = canvas.batches.iter().skip(1).map(|batch| batch.start);
        for (batch, end) in canvas.batches.iter().zip(ends.chain([canvas.vertices.len()])) {
            let Some(scissor) = scissor(batch.clip, target) else { continue };
            if end > batch.start {
                encoder.setScissorRect(scissor);
                unsafe {
                    encoder.drawPrimitives_vertexStart_vertexCount(
                        MTLPrimitiveType::Triangle,
                        batch.start,
                        end - batch.start,
                    );
                }
            }
        }
        encoder.endEncoding();
        if let Some(drawable) = drawable {
            commands.presentDrawable(drawable);
        }
        commands.commit();
        self.frames[self.index].commands = Some(commands.clone());
        Some(commands)
    }
}
