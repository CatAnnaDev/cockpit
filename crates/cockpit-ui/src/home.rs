use std::net::Ipv4Addr;

use cockpit_proto::{Look, ToMac};

use crate::canvas::{Canvas, Color, Rect};
use crate::dashboard::{Cue, Press};
use crate::font::Face;
use crate::lamps::{LampBoard, name};
use crate::theme::Palette;

const MARGIN: f32 = 12.0;
const SECTION_GAP: f32 = 16.0;
const WEIGHTS: [f32; 4] = [34.0, 50.0, 48.0, 154.0];
const GAP: f32 = 8.0;

const COLORS: [[u8; 3]; 8] = [
    [255, 0, 0],
    [255, 90, 0],
    [255, 190, 0],
    [0, 255, 0],
    [0, 255, 190],
    [0, 80, 255],
    [130, 0, 255],
    [255, 0, 130],
];
const WHITES: [(u16, &str, Color); 4] = [
    (2200, "Amber", Color::hex(0xffa54a)),
    (2700, "Warm", Color::hex(0xffc885)),
    (4000, "Neutral", Color::hex(0xffeeda)),
    (6500, "Cool", Color::hex(0xd6e6ff)),
];
pub const SCENES: [(u16, &str); 12] = [
    (6, "Cozy"),
    (16, "Relax"),
    (15, "Focus"),
    (18, "TV"),
    (5, "Fireplace"),
    (29, "Candlelight"),
    (3, "Sunset"),
    (1, "Ocean"),
    (7, "Forest"),
    (24, "Jungle"),
    (4, "Party"),
    (27, "Christmas"),
];

#[derive(Default)]
pub struct LookBoard {
    target: Option<Ipv4Addr>,
}

struct Sections {
    width: f32,
    bands: [Option<(f32, f32)>; 4],
}

impl Sections {
    fn new(area: Rect, visible: [bool; 4]) -> Self {
        let shown = || visible.iter().zip(WEIGHTS).filter(|(visible, _)| **visible);
        let gaps = SECTION_GAP * shown().count().saturating_sub(1) as f32;
        let total: f32 = shown().map(|(_, weight)| weight).sum();
        let unit = (area.h - 2.0 * MARGIN - gaps).max(0.0) / total.max(1.0);
        let mut y = MARGIN;
        let bands = std::array::from_fn(|index| {
            visible[index].then(|| {
                let band = (y, WEIGHTS[index] * unit);
                y += band.1 + SECTION_GAP;
                band
            })
        });
        Self { width: area.w - 28.0, bands }
    }

    fn cell(&self, section: usize, index: usize, columns: usize, rows: usize) -> Option<Rect> {
        let (y, height) = self.bands[section]?;
        let width = (self.width - GAP * (columns - 1) as f32) / columns as f32;
        let height = (height - GAP * (rows - 1) as f32) / rows as f32;
        let (column, row) = ((index % columns) as f32, (index / columns) as f32);
        Some(Rect::new(14.0 + column * (width + GAP), y + row * (height + GAP), width, height))
    }

    fn target(&self, index: usize, lamps: usize) -> Option<Rect> {
        self.cell(0, index, lamps + 1, 1)
    }

    fn color(&self, index: usize) -> Option<Rect> {
        self.cell(1, index, COLORS.len(), 1)
    }

    fn white(&self, index: usize) -> Option<Rect> {
        self.cell(2, index, WHITES.len(), 1)
    }

    fn scene(&self, index: usize) -> Option<Rect> {
        let columns = if self.width < 260.0 { 2 } else { 4 };
        self.cell(3, index, columns, SCENES.len() / columns)
    }

    fn look_at(&self, x: f32, y: f32) -> Option<Look> {
        let hit = |area: Option<Rect>| area.is_some_and(|area| area.contains(x, y));
        let color = (0..COLORS.len()).find(|&index| hit(self.color(index)));
        let white = (0..WHITES.len()).find(|&index| hit(self.white(index)));
        let scene = (0..SCENES.len()).find(|&index| hit(self.scene(index)));
        color
            .map(|index| Look::Color(COLORS[index]))
            .or(white.map(|index| Look::White(WHITES[index].0)))
            .or(scene.map(|index| Look::Scene(SCENES[index].0)))
    }
}

impl LookBoard {
    fn selected(&self, lamps: &LampBoard, visible: [bool; 4]) -> Option<Ipv4Addr> {
        self.target.filter(|target| visible[0] && lamps.addresses().any(|ip| ip == *target))
    }

    pub fn tap(
        &mut self,
        (area, visible): (Rect, [bool; 4]),
        (x, y): (f32, f32),
        lamps: &mut LampBoard,
        now: f64,
        outbox: &mut Vec<ToMac>,
    ) -> Option<Cue> {
        let sections = Sections::new(area, visible);
        let count = lamps.addresses().len();
        let target = (0..=count)
            .find(|&index| sections.target(index, count).is_some_and(|area| area.contains(x, y)));
        if let Some(index) = target {
            self.target = index.checked_sub(1).and_then(|index| lamps.addresses().nth(index));
            return Some(Cue::Tap);
        }
        let look = sections.look_at(x, y)?;
        let selected = self.selected(lamps, visible);
        let targets: Vec<_> =
            lamps.addresses().filter(|&ip| selected.is_none_or(|target| target == ip)).collect();
        for &ip in &targets {
            lamps.set_look(ip, look, now, outbox);
        }
        (!targets.is_empty()).then_some(Cue::Tap)
    }

    pub fn draw(
        &self,
        canvas: &mut Canvas,
        (area, visible): (Rect, [bool; 4]),
        lamps: &LampBoard,
        press: Press<'_>,
    ) {
        let Palette { raised, text, muted, accent, radius, .. } = canvas.palette;
        let sections = Sections::new(area, visible);
        let selected = self.selected(lamps, visible);
        let count = lamps.addresses().len();
        let shrink = |area: Rect| if press.is_on(area) { area.inset(3.0) } else { area };
        for (index, target) in std::iter::once(None).chain(lamps.addresses().map(Some)).enumerate()
        {
            let Some(area) = sections.target(index, count) else { break };
            let active = target == selected;
            canvas.rounded(area, radius * 0.75, if active { accent.alpha(0.24) } else { raised });
            let label = target.map_or_else(|| "All".to_owned(), name);
            draw_label(canvas, area, if active { accent } else { text }, &label);
        }
        for (index, &rgb) in COLORS.iter().enumerate() {
            let Some(area) = sections.color(index) else { break };
            canvas.rounded(shrink(area), radius, Color::rgb(rgb).alpha(0.9));
        }
        for (index, (_, label, color)) in WHITES.iter().enumerate() {
            let Some(area) = sections.white(index) else { break };
            canvas.rounded(shrink(area), radius, *color);
            draw_label(canvas, area, Color::hex(0x1b1610), label);
        }
        for (index, (_, label)) in SCENES.iter().enumerate() {
            let Some(area) = sections.scene(index) else { break };
            canvas.button(area, press.is_on(area));
            draw_label(canvas, area, text, label);
        }
        if count == 0
            && let Some((y, height)) = sections.bands[0]
        {
            let hint = "Scenes unlock as soon as a lamp answers";
            canvas.text_centered(Face::Small, area.w / 2.0, y + height + 12.0, muted, hint);
        }
    }
}

fn draw_label(canvas: &mut Canvas, area: Rect, color: Color, label: &str) {
    canvas.label(Face::Body, area, 6.0, color, label);
}
