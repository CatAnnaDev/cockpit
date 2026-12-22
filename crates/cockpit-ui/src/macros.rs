use cockpit_proto::{MacroKey, Macros, ToMac};

use crate::canvas::{Canvas, Rect};
use crate::dashboard::{Cue, Press};
use crate::font::Face;
use crate::theme::{AMBER, MUTED, PANEL, PRESSED, RAISED, TEXT};

const AREA: Rect = Rect::new(14.0, 42.0, 708.0, 358.0);
const GAP: f32 = 8.0;
const COLUMNS: usize = 4;

#[derive(Default)]
pub struct MacroPage {
    macros: Macros,
}

fn button_rect(index: usize) -> Rect {
    let width = (AREA.w - GAP * (COLUMNS - 1) as f32) / COLUMNS as f32;
    Rect::new(
        AREA.x + (index % COLUMNS) as f32 * (width + GAP),
        AREA.y + 34.0 + (index / COLUMNS) as f32 * (112.0 + GAP),
        width,
        112.0,
    )
}

fn action_rect(index: usize, count: usize) -> Rect {
    let width = (AREA.w - GAP * (count - 1) as f32) / count as f32;
    Rect::new(AREA.x + index as f32 * (width + GAP), AREA.y + 288.0, width, 70.0)
}

impl MacroPage {
    pub fn update(&mut self, macros: Macros) {
        self.macros = macros;
    }

    pub fn tap(&self, x: f32, y: f32, outbox: &mut Vec<ToMac>) -> Option<Cue> {
        let Macros { revision, buttons, actions, .. } = &self.macros;
        let button = (0..buttons.len()).find(|&index| button_rect(index).contains(x, y));
        let action =
            (0..actions.len()).find(|&index| action_rect(index, actions.len()).contains(x, y));
        let key = button
            .map(|index| MacroKey::Button(index as u8))
            .or(action.map(|index| MacroKey::Action(index as u8)))?;
        outbox.push(ToMac::Press { revision: *revision, key });
        Some(Cue::Tap)
    }

    pub fn draw(&self, canvas: &mut Canvas, press: Press<'_>) {
        let Macros { profile, buttons, actions, .. } = &self.macros;
        canvas.text(Face::Title, AREA.x, AREA.y + 20.0, AMBER, profile);
        for (index, label) in buttons.iter().enumerate() {
            let area = button_rect(index);
            canvas.rounded(area, 10.0, if press.is_on(area) { PRESSED } else { PANEL });
            draw_label(canvas, Face::Title, area, label);
        }
        canvas.text(Face::Body, AREA.x, AREA.y + 281.0, MUTED, "Mac");
        for (index, label) in actions.iter().enumerate() {
            let area = action_rect(index, actions.len());
            canvas.rounded(area, 10.0, if press.is_on(area) { PRESSED } else { RAISED });
            draw_label(canvas, Face::Body, area, label);
        }
    }
}

fn draw_label(canvas: &mut Canvas, face: Face, area: Rect, label: &str) {
    let available = area.w - 20.0;
    let width = canvas.fonts.width(face, label).min(available);
    let baseline = area.y + area.h / 2.0 + if face == Face::Title { 7.0 } else { 5.0 };
    let x = area.x + (area.w - width) / 2.0;
    canvas.text_fitted(face, x, baseline, available, TEXT, label);
}
