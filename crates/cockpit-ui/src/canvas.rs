use crate::WIDTH;
use crate::font::{Face, FontAtlas};

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Vertex {
    position: [f32; 2],
    uv: [f32; 2],
    half_size: [f32; 2],
    radius: f32,
    color: u32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Color(u32);

impl Color {
    pub const fn hex(rgb: u32) -> Self {
        Self(0xff00_0000 | (rgb & 0xff) << 16 | (rgb & 0xff00) | rgb >> 16 & 0xff)
    }

    pub const fn rgb([r, g, b]: [u8; 3]) -> Self {
        Self::hex((r as u32) << 16 | (g as u32) << 8 | b as u32)
    }

    pub fn alpha(self, alpha: f32) -> Self {
        Self(self.0 & 0x00ff_ffff | ((alpha.clamp(0.0, 1.0) * 255.0) as u32) << 24)
    }
}

#[derive(Clone, Copy)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    pub fn inset(&self, margin: f32) -> Self {
        Self::new(self.x + margin, self.y + margin, self.w - 2.0 * margin, self.h - 2.0 * margin)
    }

    pub fn contains(&self, x: f32, y: f32) -> bool {
        (self.x..self.x + self.w).contains(&x) && (self.y..self.y + self.h).contains(&y)
    }
}

pub struct Canvas {
    pub vertices: Vec<Vertex>,
    pub fonts: FontAtlas,
    pub origin_x: f32,
}

impl Canvas {
    pub fn new(fonts: FontAtlas) -> Self {
        Self { vertices: Vec::with_capacity(32 * 1024), fonts, origin_x: 0.0 }
    }

    pub fn clear(&mut self) {
        self.vertices.clear();
        self.origin_x = 0.0;
    }

    fn quad(&mut self, rect: Rect, uv: [f32; 4], half_size: [f32; 2], radius: f32, color: Color) {
        let left = rect.x + self.origin_x;
        if left >= WIDTH || left + rect.w <= 0.0 {
            return;
        }
        let corner = |right: bool, bottom: bool| Vertex {
            position: [
                left + if right { rect.w } else { 0.0 },
                rect.y + if bottom { rect.h } else { 0.0 },
            ],
            uv: [uv[if right { 2 } else { 0 }], uv[if bottom { 3 } else { 1 }]],
            half_size,
            radius,
            color: color.0,
        };
        let (a, b, c, d) =
            (corner(false, false), corner(true, false), corner(false, true), corner(true, true));
        self.vertices.extend_from_slice(&[a, b, c, b, d, c]);
    }

    pub fn rounded(&mut self, rect: Rect, radius: f32, color: Color) {
        if rect.w <= 0.0 || rect.h <= 0.0 {
            return;
        }
        let half = [rect.w / 2.0, rect.h / 2.0];
        let radius = radius.min(half[0]).min(half[1]);
        self.quad(rect, [-half[0], -half[1], half[0], half[1]], half, radius, color);
    }

    fn solid(&mut self, corners: [[f32; 2]; 4], colors: [Color; 4]) {
        let origin_x = self.origin_x;
        let vertex = |index: usize| Vertex {
            position: [corners[index][0] + origin_x, corners[index][1]],
            uv: [0.0; 2],
            half_size: [0.0; 2],
            radius: 0.0,
            color: colors[index].0,
        };
        let vertices = [0, 1, 2, 1, 3, 2].map(vertex);
        self.vertices.extend_from_slice(&vertices);
    }

    pub fn triangle(&mut self, a: [f32; 2], b: [f32; 2], c: [f32; 2], color: Color) {
        self.solid([a, b, c, c], [color; 4]);
    }

    pub fn artwork(&mut self, rect: Rect) {
        self.quad(rect, [0.0, 0.0, 1.0, 1.0], [0.0; 2], -2.0, Color::hex(0xffffff));
    }

    pub fn curve(&mut self, points: &[[f32; 2]], floor: f32, color: Color, thickness: f32) {
        let (top, bottom) = (color.alpha(0.28), color.alpha(0.02));
        for pair in points.windows(2) {
            let [a, b] = [pair[0], pair[1]];
            self.solid([a, b, [a[0], floor], [b[0], floor]], [top, top, bottom, bottom]);
        }
        for pair in points.windows(2) {
            let [a, b] = [pair[0], pair[1]];
            let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
            let scale = thickness / 2.0 / dx.hypot(dy).max(1e-4);
            let (nx, ny) = (-dy * scale, dx * scale);
            self.solid(
                [
                    [a[0] - nx, a[1] - ny],
                    [b[0] - nx, b[1] - ny],
                    [a[0] + nx, a[1] + ny],
                    [b[0] + nx, b[1] + ny],
                ],
                [color; 4],
            );
        }
    }

    pub fn text(&mut self, face: Face, x: f32, baseline: f32, color: Color, text: &str) -> f32 {
        let mut pen = x;
        for character in text.chars() {
            let glyph = *self.fonts.glyph(face, character);
            if character != ' ' {
                let rect = Rect::new(
                    pen + glyph.offset[0],
                    baseline + glyph.offset[1],
                    glyph.size[0],
                    glyph.size[1],
                );
                self.quad(rect, glyph.uv, [0.0; 2], -1.0, color);
            }
            pen += glyph.advance;
        }
        pen
    }

    pub fn text_right(&mut self, face: Face, right: f32, baseline: f32, color: Color, text: &str) {
        let width = self.fonts.width(face, text);
        self.text(face, right - width, baseline, color, text);
    }

    pub fn text_centered(&mut self, face: Face, x: f32, baseline: f32, color: Color, text: &str) {
        let width = self.fonts.width(face, text);
        self.text(face, x - width / 2.0, baseline, color, text);
    }

    pub fn text_fitted(
        &mut self,
        face: Face,
        x: f32,
        baseline: f32,
        width: f32,
        color: Color,
        text: &str,
    ) {
        if self.fonts.width(face, text) <= width {
            self.text(face, x, baseline, color, text);
            return;
        }
        let available = width - self.fonts.glyph(face, '\u{2026}').advance;
        let mut used = 0.0;
        let end = text
            .char_indices()
            .find(|&(_, character)| {
                used += self.fonts.glyph(face, character).advance;
                used > available
            })
            .map_or(text.len(), |(index, _)| index);
        let pen = self.text(face, x, baseline, color, text[..end].trim_end());
        self.text(face, pen, baseline, color, "\u{2026}");
    }
}
