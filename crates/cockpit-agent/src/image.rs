use std::ffi::c_void;
use std::ptr;

use cockpit_proto::Artwork;
use core_foundation::base::{CFRelease, TCFType};
use core_foundation::data::CFData;

type Ref = *const c_void;

const SIDE: usize = 256;
const PREMULTIPLIED_LAST: u32 = 1;
const HIGH_QUALITY: i32 = 3;

#[repr(C)]
struct Rect {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

#[link(name = "ImageIO", kind = "framework")]
unsafe extern "C" {
    fn CGImageSourceCreateWithData(data: Ref, options: Ref) -> Ref;
    fn CGImageSourceCreateImageAtIndex(source: Ref, index: usize, options: Ref) -> Ref;
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGColorSpaceCreateDeviceRGB() -> Ref;
    fn CGBitmapContextCreate(
        data: *mut c_void,
        width: usize,
        height: usize,
        bits: usize,
        stride: usize,
        space: Ref,
        info: u32,
    ) -> Ref;
    fn CGContextSetInterpolationQuality(context: Ref, quality: i32);
    fn CGContextDrawImage(context: Ref, rect: Rect, image: Ref);
    fn CGImageGetWidth(image: Ref) -> usize;
    fn CGImageGetHeight(image: Ref) -> usize;
}

struct Owned(Ref);

impl Owned {
    fn new(object: Ref) -> Option<Self> {
        (!object.is_null()).then_some(Self(object))
    }
}

impl Drop for Owned {
    fn drop(&mut self) {
        unsafe { CFRelease(self.0) };
    }
}

pub fn square(encoded: &[u8]) -> Option<Artwork> {
    let data = CFData::from_buffer(encoded);
    let source = Owned::new(unsafe {
        CGImageSourceCreateWithData(data.as_concrete_TypeRef().cast(), ptr::null())
    })?;
    let image =
        Owned::new(unsafe { CGImageSourceCreateImageAtIndex(source.0, 0, ptr::null()) })?;
    let (width, height) =
        unsafe { (CGImageGetWidth(image.0) as f64, CGImageGetHeight(image.0) as f64) };
    let side = SIDE as f64;
    let scale = side / width.min(height).max(1.0);
    let (width, height) = (width * scale, height * scale);
    let space = Owned::new(unsafe { CGColorSpaceCreateDeviceRGB() })?;
    let mut rgba = vec![0; SIDE * SIDE * 4];
    let context = Owned::new(unsafe {
        CGBitmapContextCreate(
            rgba.as_mut_ptr().cast(),
            SIDE,
            SIDE,
            8,
            SIDE * 4,
            space.0,
            PREMULTIPLIED_LAST,
        )
    })?;
    let rect = Rect { x: (side - width) / 2.0, y: (side - height) / 2.0, width, height };
    unsafe {
        CGContextSetInterpolationQuality(context.0, HIGH_QUALITY);
        CGContextDrawImage(context.0, rect, image.0);
    }
    drop(context);
    Some(Artwork { side: SIDE as u16, rgba })
}
