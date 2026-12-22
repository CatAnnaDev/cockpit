use std::ffi::c_void;
use std::ptr;

type Ref = *const c_void;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Point {
    x: f64,
    y: f64,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Bounds {
    origin: Point,
    size: Point,
}

const UTF8: u32 = 0x0800_0100;

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFStringCreateWithBytes(
        allocator: Ref,
        bytes: *const u8,
        length: isize,
        encoding: u32,
        external: u8,
    ) -> Ref;
    fn CFRelease(object: Ref);
}

#[link(name = "CoreText", kind = "framework")]
unsafe extern "C" {
    fn CTFontCreateWithName(name: Ref, size: f64, matrix: Ref) -> Ref;
    fn CTFontGetGlyphsForCharacters(
        font: Ref,
        characters: *const u16,
        glyphs: *mut u16,
        count: isize,
    ) -> bool;
    fn CTFontGetAdvancesForGlyphs(
        font: Ref,
        orientation: u32,
        glyphs: *const u16,
        advances: *mut Point,
        count: isize,
    ) -> f64;
    fn CTFontGetBoundingRectsForGlyphs(
        font: Ref,
        orientation: u32,
        glyphs: *const u16,
        rects: *mut Bounds,
        count: isize,
    ) -> Bounds;
    fn CTFontDrawGlyphs(
        font: Ref,
        glyphs: *const u16,
        positions: *const Point,
        count: usize,
        context: Ref,
    );
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGColorSpaceCreateDeviceGray() -> Ref;
    fn CGBitmapContextCreate(
        data: *mut c_void,
        width: usize,
        height: usize,
        bits: usize,
        stride: usize,
        space: Ref,
        info: u32,
    ) -> Ref;
    fn CGContextSetGrayFillColor(context: Ref, gray: f64, alpha: f64);
}

struct Owned(Ref);

impl Drop for Owned {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { CFRelease(self.0) };
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Face {
    Small,
    Body,
    Title,
    Huge,
}

const FACES: [(&str, f64); 4] = [
    ("AvenirNextCondensed-Medium", 11.5),
    ("AvenirNextCondensed-Medium", 14.0),
    ("AvenirNextCondensed-DemiBold", 21.0),
    ("AvenirNextCondensed-DemiBold", 58.0),
];
const FIRST: u32 = 0x20;
const SLOTS: usize = 0x100 - FIRST as usize;
const ELLIPSIS_SLOT: usize = 0x7f - FIRST as usize;
pub const ATLAS_WIDTH: usize = 2048;
pub const ATLAS_HEIGHT: usize = 1024;
const PADDING: usize = 2;

#[derive(Clone, Copy, Default)]
pub struct Glyph {
    pub advance: f32,
    pub offset: [f32; 2],
    pub size: [f32; 2],
    pub uv: [f32; 4],
}

pub struct FontAtlas {
    pub pixels: Vec<u8>,
    glyphs: Box<[[Glyph; SLOTS]; FACES.len()]>,
}

fn slot(character: char) -> usize {
    match character {
        '\u{2026}' => ELLIPSIS_SLOT,
        ' '..='~' | '\u{a0}'..='\u{ff}' => character as usize - FIRST as usize,
        _ => '?' as usize - FIRST as usize,
    }
}

fn character(slot: usize) -> Option<u16> {
    match slot as u32 + FIRST {
        0x7f => Some(0x2026),
        code @ (0x20..=0x7e | 0xa0..=0xff) => Some(code as u16),
        _ => None,
    }
}

impl FontAtlas {
    pub fn new(scale: f32) -> Self {
        let mut pixels = vec![0u8; ATLAS_WIDTH * ATLAS_HEIGHT];
        let mut glyphs = Box::new([[Glyph::default(); SLOTS]; FACES.len()]);
        let space = Owned(unsafe { CGColorSpaceCreateDeviceGray() });
        let context = Owned(unsafe {
            CGBitmapContextCreate(
                pixels.as_mut_ptr().cast(),
                ATLAS_WIDTH,
                ATLAS_HEIGHT,
                8,
                ATLAS_WIDTH,
                space.0,
                0,
            )
        });
        assert!(!context.0.is_null(), "glyph atlas context");
        unsafe { CGContextSetGrayFillColor(context.0, 1.0, 1.0) };

        let (mut x, mut y, mut shelf) = (PADDING, PADDING, 0);
        for (face, table) in FACES.iter().zip(glyphs.iter_mut()) {
            let name = Owned(unsafe {
                CFStringCreateWithBytes(ptr::null(), face.0.as_ptr(), face.0.len() as isize, UTF8, 0)
            });
            let size = face.1 * f64::from(scale);
            let font = Owned(unsafe { CTFontCreateWithName(name.0, size, ptr::null()) });
            for (index, entry) in table.iter_mut().enumerate() {
                let Some(unit) = character(index) else { continue };
                if face.1 > 40.0 && !(0x20..0x40).contains(&unit) {
                    continue;
                }
                let (mut glyph, mut advance, mut bounds) = (0, Point::default(), Bounds::default());
                unsafe {
                    CTFontGetGlyphsForCharacters(font.0, &unit, &mut glyph, 1);
                    CTFontGetAdvancesForGlyphs(font.0, 0, &glyph, &mut advance, 1);
                    CTFontGetBoundingRectsForGlyphs(font.0, 0, &glyph, &mut bounds, 1);
                }
                let left = bounds.origin.x.floor() - 1.0;
                let bottom = bounds.origin.y.floor() - 1.0;
                let width = ((bounds.origin.x + bounds.size.x).ceil() + 1.0 - left) as usize;
                let height = ((bounds.origin.y + bounds.size.y).ceil() + 1.0 - bottom) as usize;
                if x + width + PADDING > ATLAS_WIDTH {
                    x = PADDING;
                    y += shelf + PADDING;
                    shelf = 0;
                }
                assert!(y + height + PADDING <= ATLAS_HEIGHT, "glyph atlas is full");
                let origin = Point {
                    x: x as f64 - left,
                    y: (ATLAS_HEIGHT - y - height) as f64 - bottom,
                };
                unsafe { CTFontDrawGlyphs(font.0, &glyph, &origin, 1, context.0) };
                *entry = Glyph {
                    advance: advance.x as f32 / scale,
                    offset: [left as f32 / scale, -(bottom as f32 + height as f32) / scale],
                    size: [width as f32 / scale, height as f32 / scale],
                    uv: [
                        x as f32 / ATLAS_WIDTH as f32,
                        y as f32 / ATLAS_HEIGHT as f32,
                        (x + width) as f32 / ATLAS_WIDTH as f32,
                        (y + height) as f32 / ATLAS_HEIGHT as f32,
                    ],
                };
                x += width + PADDING;
                shelf = shelf.max(height);
            }
            let zero = '0' as usize - FIRST as usize;
            let digits = &mut table[zero..zero + 10];
            let widest = digits.iter().map(|glyph| glyph.advance).fold(0.0, f32::max);
            for digit in digits {
                digit.offset[0] += (widest - digit.advance) / 2.0;
                digit.advance = widest;
            }
        }
        drop(context);
        Self { pixels, glyphs }
    }

    pub fn glyph(&self, face: Face, character: char) -> &Glyph {
        &self.glyphs[face as usize][slot(character)]
    }

    pub fn width(&self, face: Face, text: &str) -> f32 {
        text.chars().map(|c| self.glyph(face, c).advance).sum()
    }
}
