use cockpit_proto::{HoldMode, Icon, KeyCap, MacroKey, Macros, ToMac};

use crate::canvas::{Canvas, Color, Rect};
use crate::dashboard::Press;
use crate::font::Face;
use crate::theme::Palette;

const GAP: f32 = 8.0;
const TITLE_HEIGHT: f32 = 34.0;
const BEST_RATIO: f32 = 1.5;
const STACKED_HEIGHT: f32 = 62.0;
pub const TINT: f32 = 0.32;

#[derive(Default)]
pub struct MacroBoard {
    macros: Macros,
}

struct Grid {
    area: Rect,
    columns: usize,
    rows: usize,
}

impl Grid {
    fn new(area: Rect, count: usize, columns: u8) -> Self {
        let count = count.max(1);
        let grid = |columns: usize| Self { area, columns, rows: count.div_ceil(columns) };
        if columns > 0 {
            return grid(usize::from(columns));
        }
        let distortion = |columns: &usize| {
            let cell = grid(*columns).cell(0);
            (cell.w.max(1.0) / cell.h.max(1.0) / BEST_RATIO).ln().abs()
        };
        let best = (1..=count).min_by(|a, b| distortion(a).total_cmp(&distortion(b)));
        grid(best.unwrap_or(1))
    }

    fn cell(&self, index: usize) -> Rect {
        let width = (self.area.w - GAP * (self.columns - 1) as f32) / self.columns as f32;
        let height = (self.area.h - GAP * (self.rows - 1) as f32) / self.rows as f32;
        Rect::new(
            self.area.x + (index % self.columns) as f32 * (width + GAP),
            self.area.y + (index / self.columns) as f32 * (height + GAP),
            width,
            height,
        )
    }

    fn hit(&self, count: usize, x: f32, y: f32) -> Option<usize> {
        (0..count).find(|&index| self.cell(index).contains(x, y))
    }
}

fn below_title(area: Rect, title: bool) -> Rect {
    let top = if title { TITLE_HEIGHT } else { 0.0 };
    Rect::new(0.0, top, area.w, (area.h - top).max(0.0))
}

pub struct Cap<'a> {
    pub label: &'a str,
    pub icon: Option<Icon>,
    pub hold: HoldMode,
}

impl MacroBoard {
    pub fn update(&mut self, macros: Macros) {
        self.macros = macros;
    }

    pub fn press(&self, key: MacroKey, hold: bool) -> ToMac {
        ToMac::Press { revision: self.macros.revision, key, hold }
    }

    pub fn hold_mode(&self, key: MacroKey) -> HoldMode {
        let cap = match key {
            MacroKey::Button(index) => self.macros.buttons.get(usize::from(index)),
            MacroKey::Action(index) => self.macros.actions.get(usize::from(index)),
        };
        cap.map_or(HoldMode::None, |cap| cap.hold)
    }

    pub fn profile_key(
        &self,
        area: Rect,
        (title, columns): (bool, u8),
        (x, y): (f32, f32),
    ) -> Option<MacroKey> {
        let count = self.macros.buttons.len();
        let index = Grid::new(below_title(area, title), count, columns).hit(count, x, y)?;
        Some(MacroKey::Button(index as u8))
    }

    pub fn action_key(&self, area: Rect, columns: u8, (x, y): (f32, f32)) -> Option<MacroKey> {
        let count = self.macros.actions.len();
        let index = Grid::new(area, count, columns).hit(count, x, y)?;
        Some(MacroKey::Action(index as u8))
    }

    pub fn draw_profile(
        &self,
        canvas: &mut Canvas,
        area: Rect,
        (heading, columns): (Option<&str>, u8),
        press: Press<'_>,
    ) {
        let accent = canvas.palette.accent;
        if let Some(heading) = heading {
            let heading = if heading.is_empty() { &self.macros.profile } else { heading };
            canvas.text_fitted(Face::Title, 0.0, 20.0, area.w, accent, heading);
        }
        let area = below_title(area, heading.is_some());
        draw_caps(canvas, area, columns, &self.macros.buttons, canvas.palette.panel, press);
    }

    pub fn draw_actions(&self, canvas: &mut Canvas, area: Rect, columns: u8, press: Press<'_>) {
        draw_caps(canvas, area, columns, &self.macros.actions, canvas.palette.raised, press);
    }
}

fn draw_caps(
    canvas: &mut Canvas,
    area: Rect,
    columns: u8,
    caps: &[KeyCap],
    fill: Color,
    press: Press<'_>,
) {
    let grid = Grid::new(area, caps.len(), columns);
    for (index, KeyCap { label, icon, color, hold }) in caps.iter().enumerate() {
        let cell = grid.cell(index);
        let mut shade = fill;
        if let Some(color) = color {
            canvas.rounded(cell, canvas.palette.radius, fill);
            shade = Color::rgb(*color).alpha(TINT);
        }
        let cap = Cap { label, icon: *icon, hold: *hold };
        draw_button(canvas, cell, shade, press.is_on(cell), &cap);
    }
}

pub fn draw_button(
    canvas: &mut Canvas,
    area: Rect,
    fill: Color,
    is_pressed: bool,
    cap: &Cap<'_>,
) {
    let Palette { pressed, text, muted, radius, .. } = canvas.palette;
    canvas.rounded(area, radius, if is_pressed { pressed } else { fill });
    if cap.hold != HoldMode::None && area.w >= 40.0 && area.h >= 30.0 {
        canvas.rounded(Rect::new(area.x + area.w - 13.0, area.y + 9.0, 4.0, 4.0), 2.0, muted);
    }
    let label = cap.label;
    let (x, y) = area.center();
    let Some(icon) = cap.icon else {
        canvas.label(button_face(canvas, area, label), area, 8.0, text, label);
        return;
    };
    let short = area.w.min(area.h);
    if label.is_empty() {
        canvas.icon(icon, (x, y), (short * 0.5).clamp(12.0, 72.0), text);
    } else if area.h >= STACKED_HEIGHT {
        let side = (short * 0.34).clamp(18.0, 48.0);
        let line = 22.0;
        let top = y - (side + line) / 2.0;
        canvas.icon(icon, (x, top + side / 2.0), side, text);
        let below = Rect::new(area.x, top + side + 2.0, area.w, line);
        canvas.label(button_face(canvas, area, label), below, 6.0, text, label);
    } else {
        let side = (area.h * 0.5).clamp(12.0, 20.0);
        let room = (area.w - side - 24.0).max(0.0);
        let width = canvas.fonts.width(Face::Body, label).min(room);
        let left = x - (side + 7.0 + width) / 2.0;
        canvas.icon(icon, (left + side / 2.0, y), side, text);
        canvas.text_fitted(Face::Body, left + side + 7.0, y + 5.0, width + 0.5, text, label);
    }
}

fn button_face(canvas: &Canvas, area: Rect, label: &str) -> Face {
    let fits = area.h >= 80.0 && canvas.fonts.width(Face::Title, label) <= area.w - 20.0;
    if fits { Face::Title } else { Face::Body }
}
