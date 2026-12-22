use cockpit_proto::Icon;

use crate::font::{Face, FontAtlas};
use crate::icons::{self, Trace, arc};
use crate::theme::Palette;
use crate::{HEIGHT, WIDTH};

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

    pub const fn size(w: f32, h: f32) -> Self {
        Self::new(0.0, 0.0, w, h)
    }

    pub fn center(&self) -> (f32, f32) {
        (self.x + self.w / 2.0, self.y + self.h / 2.0)
    }

    pub fn contains(&self, x: f32, y: f32) -> bool {
        (self.x..self.x + self.w).contains(&x) && (self.y..self.y + self.h).contains(&y)
    }
}

pub const SCREEN: Rect = Rect::new(0.0, 0.0, WIDTH, HEIGHT);

pub struct Batch {
    pub start: usize,
    pub clip: Rect,
}

pub struct Canvas {
    pub vertices: Vec<Vertex>,
    pub batches: Vec<Batch>,
    pub fonts: FontAtlas,
    pub palette: Palette,
    origin: [f32; 2],
    scale: f32,
}

impl Canvas {
    pub fn new(fonts: FontAtlas) -> Self {
        Self {
            vertices: Vec::with_capacity(32 * 1024),
            batches: Vec::with_capacity(64),
            fonts,
            palette: Palette::default(),
            origin: [0.0; 2],
            scale: 1.0,
        }
    }

    pub fn clear(&mut self) {
        self.vertices.clear();
        self.batches.clear();
        self.place(SCREEN, 1.0);
    }

    pub fn place(&mut self, area: Rect, scale: f32) {
        self.origin = [area.x, area.y];
        self.scale = scale;
        let batch = Batch { start: self.vertices.len(), clip: area };
        match self.batches.last_mut() {
            Some(last) if last.start == batch.start => *last = batch,
            _ => self.batches.push(batch),
        }
    }

    pub fn panel(&mut self, rect: Rect) {
        self.rounded(rect, self.palette.radius, self.palette.panel);
    }

    pub fn button(&mut self, rect: Rect, is_pressed: bool) {
        let Palette { pressed, raised, radius, .. } = self.palette;
        self.rounded(rect, radius * 0.75, if is_pressed { pressed } else { raised });
    }

    fn quad(&mut self, rect: Rect, uv: [f32; 4], half_size: [f32; 2], radius: f32, color: Color) {
        let (left, top) =
            (self.origin[0] + rect.x * self.scale, self.origin[1] + rect.y * self.scale);
        let (width, height) = (rect.w * self.scale, rect.h * self.scale);
        if left >= WIDTH || left + width <= 0.0 || top >= HEIGHT || top + height <= 0.0 {
            return;
        }
        let corner = |right: bool, bottom: bool| Vertex {
            position: [
                left + if right { width } else { 0.0 },
                top + if bottom { height } else { 0.0 },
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
        let ([x, y], scale) = (self.origin, self.scale);
        let vertex = |index: usize| Vertex {
            position: [x + corners[index][0] * scale, y + corners[index][1] * scale],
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

    fn segment(&mut self, a: [f32; 2], b: [f32; 2], thickness: f32, color: Color) {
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

    pub fn icon(&mut self, icon: Icon, center: (f32, f32), side: f32, color: Color) {
        let zoom = side / icons::SIDE;
        let (left, top) = (center.0 - side / 2.0, center.1 - side / 2.0);
        let place = |point: [f32; 2]| [left + point[0] * zoom, top + point[1] * zoom];
        let thickness = icons::STROKE * zoom;
        icons::trace(icon, |part| match part {
            Trace::Fill(points) => {
                for pair in points[1..].windows(2) {
                    self.triangle(place(points[0]), place(pair[0]), place(pair[1]), color);
                }
            }
            Trace::Stroke { points, closed } => {
                for pair in points.windows(2) {
                    self.segment(place(pair[0]), place(pair[1]), thickness, color);
                }
                if closed {
                    let ends = (points[points.len() - 1], points[0]);
                    self.segment(place(ends.0), place(ends.1), thickness, color);
                }
                for &point in points {
                    let [x, y] = place(point);
                    let half = thickness / 2.0;
                    self.rounded(Rect::new(x - half, y - half, thickness, thickness), half, color);
                }
            }
        });
    }

    pub fn arc(&mut self, center: (f32, f32), radius: f32, turn: f32, style: (f32, Color)) {
        const START: f32 = 135.0;
        const SWEEP: f32 = 270.0;
        const STEP: f32 = 6.0;
        let (thickness, color) = style;
        let sweep = SWEEP * turn.clamp(0.0, 1.0);
        let steps = (sweep / STEP).ceil().max(1.0) as usize;
        let edge = |step: usize, radius: f32| {
            arc([center.0, center.1], radius, START + sweep * step as f32 / steps as f32)
        };
        let (inner, outer) = (radius - thickness / 2.0, radius + thickness / 2.0);
        for step in 0..steps {
            self.solid(
                [edge(step, inner), edge(step + 1, inner), edge(step, outer), edge(step + 1, outer)],
                [color; 4],
            );
        }
    }

    pub fn outline(&mut self, rect: Rect, radius: f32, thickness: f32, color: Color) {
        const CORNER_STEPS: usize = 8;
        let rect = rect.inset(thickness / 2.0);
        if rect.w <= 0.0 || rect.h <= 0.0 {
            return;
        }
        let radius = (radius - thickness / 2.0).max(0.0).min(rect.w / 2.0).min(rect.h / 2.0);
        let (left, top) = (rect.x + radius, rect.y + radius);
        let (right, bottom) = (rect.x + rect.w - radius, rect.y + rect.h - radius);
        let corners = [[right, bottom], [left, bottom], [left, top], [right, top]];
        let edge = |index: usize, radius: f32| {
            let corner = index / (CORNER_STEPS + 1) % 4;
            let step = (index % (CORNER_STEPS + 1)) as f32 / CORNER_STEPS as f32;
            arc(corners[corner], radius, (corner as f32 + step) * 90.0)
        };
        let (inner, outer) = ((radius - thickness / 2.0).max(0.0), radius + thickness / 2.0);
        for index in 0..4 * (CORNER_STEPS + 1) {
            let next = index + 1;
            self.solid(
                [edge(index, inner), edge(next, inner), edge(index, outer), edge(next, outer)],
                [color; 4],
            );
        }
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
            self.segment(a, b, thickness, color);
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

    pub fn label(&mut self, face: Face, area: Rect, margin: f32, color: Color, text: &str) {
        let available = (area.w - 2.0 * margin).max(0.0);
        let width = self.fonts.width(face, text).min(available);
        let (x, y) = area.center();
        let drop = if face == Face::Title { 7.0 } else { 5.0 };
        self.text_fitted(face, x - width / 2.0, y + drop, available + 0.5, color, text);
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
