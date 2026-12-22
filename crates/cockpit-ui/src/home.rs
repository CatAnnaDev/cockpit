use std::net::Ipv4Addr;

use cockpit_proto::{Look, ToMac};

use crate::canvas::{Canvas, Color, Rect};
use crate::dashboard::{Cue, Press};
use crate::font::Face;
use crate::lamps::{LampBoard, name};
use crate::theme::{AMBER, MUTED, PANEL, PRESSED, RAISED, TEXT};

pub const LAMPS: Rect = Rect::new(14.0, 42.0, 240.0, 358.0);
const LOOKS: Rect = Rect::new(262.0, 42.0, 460.0, 358.0);
const LEFT: f32 = LOOKS.x + 14.0;
const INNER: f32 = LOOKS.w - 28.0;
const TARGETS_Y: f32 = LOOKS.y + 12.0;
const COLORS_Y: f32 = LOOKS.y + 62.0;
const WHITES_Y: f32 = LOOKS.y + 126.0;
const SCENES_Y: f32 = LOOKS.y + 188.0;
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
const SCENES: [(u16, &str); 12] = [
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
pub struct HomePage {
    target: Option<Ipv4Addr>,
}

fn column(index: usize, count: usize, y: f32, height: f32) -> Rect {
    let width = (INNER - GAP * (count - 1) as f32) / count as f32;
    Rect::new(LEFT + index as f32 * (width + GAP), y, width, height)
}

fn scene_rect(index: usize) -> Rect {
    column(index % 4, 4, SCENES_Y + (index / 4) as f32 * 54.0, 46.0)
}

fn look_at(x: f32, y: f32) -> Option<Look> {
    let color = (0..COLORS.len()).find(|&i| column(i, COLORS.len(), COLORS_Y, 50.0).contains(x, y));
    let white = (0..WHITES.len()).find(|&i| column(i, WHITES.len(), WHITES_Y, 48.0).contains(x, y));
    let scene = (0..SCENES.len()).find(|&i| scene_rect(i).contains(x, y));
    color
        .map(|index| Look::Color(COLORS[index]))
        .or(white.map(|index| Look::White(WHITES[index].0)))
        .or(scene.map(|index| Look::Scene(SCENES[index].0)))
}

impl HomePage {
    fn selected(&self, lamps: &LampBoard) -> Option<Ipv4Addr> {
        self.target.filter(|target| lamps.addresses().any(|ip| ip == *target))
    }

    pub fn tap(
        &mut self,
        x: f32,
        y: f32,
        lamps: &mut LampBoard,
        now: f64,
        outbox: &mut Vec<ToMac>,
    ) -> Option<Cue> {
        let count = lamps.addresses().len();
        let target = (0..=count).find(|&i| column(i, count + 1, TARGETS_Y, 40.0).contains(x, y));
        if let Some(index) = target {
            self.target = index.checked_sub(1).and_then(|index| lamps.addresses().nth(index));
            return Some(Cue::Tap);
        }
        let look = look_at(x, y)?;
        let selected = self.selected(lamps);
        let targets: Vec<_> =
            lamps.addresses().filter(|&ip| selected.is_none_or(|target| target == ip)).collect();
        for &ip in &targets {
            lamps.set_look(ip, look, now, outbox);
        }
        (!targets.is_empty()).then_some(Cue::Tap)
    }

    pub fn draw(&self, canvas: &mut Canvas, lamps: &LampBoard, press: Press<'_>) {
        lamps.draw(canvas, LAMPS);
        canvas.rounded(LOOKS, 8.0, PANEL);
        let selected = self.selected(lamps);
        let count = lamps.addresses().len();
        let targets = std::iter::once(None).chain(lamps.addresses().map(Some));
        for (index, target) in targets.enumerate() {
            let area = column(index, count + 1, TARGETS_Y, 34.0);
            let active = target == selected;
            canvas.rounded(area, 6.0, if active { AMBER.alpha(0.24) } else { RAISED });
            let label = target.map_or_else(|| "All".to_owned(), name);
            let color = if active { AMBER } else { TEXT };
            canvas.text_centered(Face::Body, area.x + area.w / 2.0, area.y + 22.0, color, &label);
        }
        for (index, &rgb) in COLORS.iter().enumerate() {
            let area = column(index, COLORS.len(), COLORS_Y, 50.0);
            let area = if press.is_on(area) { area.inset(3.0) } else { area };
            canvas.rounded(area, 8.0, Color::rgb(rgb).alpha(0.9));
        }
        for (index, (_, label, color)) in WHITES.iter().enumerate() {
            let area = column(index, WHITES.len(), WHITES_Y, 48.0);
            let area = if press.is_on(area) { area.inset(3.0) } else { area };
            canvas.rounded(area, 8.0, *color);
            let ink = Color::hex(0x1b1610);
            canvas.text_centered(Face::Body, area.x + area.w / 2.0, area.y + 29.0, ink, label);
        }
        for (index, (_, label)) in SCENES.iter().enumerate() {
            let area = scene_rect(index);
            canvas.rounded(area, 8.0, if press.is_on(area) { PRESSED } else { RAISED });
            canvas.text_centered(Face::Body, area.x + area.w / 2.0, area.y + 28.0, TEXT, label);
        }
        if count == 0 {
            canvas.text_centered(
                Face::Small,
                LOOKS.x + LOOKS.w / 2.0,
                COLORS_Y - 6.0,
                MUTED,
                "Scenes unlock as soon as a lamp answers",
            );
        }
    }
}
