use std::net::Ipv4Addr;

use cockpit_proto::{Lamp, Look, ToMac};

use crate::canvas::{Canvas, Color, Rect};
use crate::font::Face;
use crate::system::percent;
use crate::theme::Palette;

const GAP: f32 = 8.0;
const HOLD: f64 = 1.5;
const SEND_INTERVAL: f64 = 0.15;
const DRAG_THRESHOLD: f32 = 8.0;

struct LampView {
    lamp: Lamp,
    held_until: f64,
}

pub struct LampTouch {
    ip: Ipv4Addr,
    start: f32,
    width: f32,
    initial: u8,
    dragging: bool,
    sent_at: f64,
}

#[derive(Default)]
pub struct LampBoard {
    lamps: Vec<LampView>,
}

pub fn name(ip: Ipv4Addr) -> String {
    format!("Lamp {}", ip.octets()[3])
}

fn tint(look: Option<Look>, fallback: Color) -> Color {
    match look {
        Some(Look::Color(rgb)) => Color::rgb(rgb),
        Some(Look::White(kelvin)) if kelvin >= 4500 => Color::hex(0xcfe2ff),
        _ => fallback,
    }
}

fn cell(area: Rect, index: usize, count: usize) -> Rect {
    let rows = if area.h < 84.0 { 1 } else { count.clamp(1, 2) };
    let columns = count.div_ceil(rows).max(1);
    let width = (area.w - GAP * (columns - 1) as f32) / columns as f32;
    let height = (area.h - GAP * (rows - 1) as f32) / rows as f32;
    Rect::new(
        area.x + (index / rows) as f32 * (width + GAP),
        area.y + (index % rows) as f32 * (height + GAP),
        width,
        height,
    )
}

impl LampBoard {
    pub fn update(&mut self, lamps: Vec<Lamp>, now: f64) {
        let previous = std::mem::take(&mut self.lamps);
        self.lamps = lamps
            .into_iter()
            .map(|lamp| {
                previous
                    .iter()
                    .find(|view| view.lamp.ip == lamp.ip && view.held_until > now)
                    .map(|view| LampView { lamp: view.lamp.clone(), held_until: view.held_until })
                    .unwrap_or(LampView { lamp, held_until: 0.0 })
            })
            .collect();
    }

    pub fn addresses(&self) -> impl ExactSizeIterator<Item = Ipv4Addr> {
        self.lamps.iter().map(|view| view.lamp.ip)
    }

    fn hold(&mut self, ip: Ipv4Addr, now: f64) -> Option<&mut Lamp> {
        let view = self.lamps.iter_mut().find(|view| view.lamp.ip == ip)?;
        view.held_until = now + HOLD;
        Some(&mut view.lamp)
    }

    fn switch(
        &mut self,
        ip: Ipv4Addr,
        on: bool,
        dimming: Option<u8>,
        now: f64,
        outbox: &mut Vec<ToMac>,
    ) {
        if let Some(lamp) = self.hold(ip, now) {
            lamp.on = on;
            lamp.dimming = dimming.or(lamp.dimming);
            outbox.push(ToMac::SetLamp { ip, on, dimming });
        }
    }

    pub fn set_look(&mut self, ip: Ipv4Addr, look: Look, now: f64, outbox: &mut Vec<ToMac>) {
        if let Some(lamp) = self.hold(ip, now) {
            lamp.on = true;
            lamp.look = Some(look);
            outbox.push(ToMac::SetLook { ip, look });
        }
    }

    pub fn begin(&self, area: Rect, x: f32, y: f32) -> Option<LampTouch> {
        let count = self.lamps.len();
        let index = (0..count).find(|&index| cell(area, index, count).contains(x, y))?;
        let lamp = &self.lamps[index].lamp;
        Some(LampTouch {
            ip: lamp.ip,
            start: x,
            width: cell(area, index, count).w,
            initial: if lamp.on { lamp.dimming.unwrap_or(100) } else { 10 },
            dragging: false,
            sent_at: 0.0,
        })
    }

    pub fn drag(
        &mut self,
        touch: &mut LampTouch,
        x: f32,
        now: f64,
        last: bool,
        outbox: &mut Vec<ToMac>,
    ) {
        let travel = x - touch.start;
        touch.dragging |= travel.abs() > DRAG_THRESHOLD;
        if !touch.dragging || !(last || now - touch.sent_at >= SEND_INTERVAL) {
            return;
        }
        touch.sent_at = now;
        let level = f32::from(touch.initial) + travel / touch.width * 100.0;
        self.switch(touch.ip, true, Some(level.clamp(10.0, 100.0) as u8), now, outbox);
    }

    pub fn finish(
        &mut self,
        mut touch: LampTouch,
        x: f32,
        now: f64,
        outbox: &mut Vec<ToMac>,
    ) -> bool {
        self.drag(&mut touch, x, now, true, outbox);
        if touch.dragging {
            return false;
        }
        let Some(view) = self.lamps.iter().find(|view| view.lamp.ip == touch.ip) else {
            return false;
        };
        let on = !view.lamp.on;
        self.switch(touch.ip, on, None, now, outbox);
        true
    }

    pub fn draw(&self, canvas: &mut Canvas, area: Rect) {
        let Palette { text, muted, accent, radius, .. } = canvas.palette;
        let count = self.lamps.len();
        if count == 0 {
            canvas.panel(area);
            let (x, y) = area.center();
            canvas.text_centered(Face::Body, x, y + 5.0, muted, "No lamp found");
            return;
        }
        for (index, LampView { lamp, .. }) in self.lamps.iter().enumerate() {
            let area = cell(area, index, count);
            canvas.panel(area);
            let level = f32::from(lamp.dimming.unwrap_or(100)) / 100.0;
            if lamp.on {
                let color = tint(lamp.look, accent).alpha(0.32);
                canvas.rounded(Rect { w: area.w * level, ..area }, radius, color);
            }
            let middle = area.center().1;
            let state = if lamp.on { percent(level) } else { "off".to_owned() };
            let color = if lamp.on { text } else { muted };
            let width = area.w - 20.0;
            let label = name(lamp.ip);
            canvas.text_fitted(Face::Body, area.x + 14.0, middle - 4.0, width, muted, &label);
            canvas.text(Face::Title, area.x + 14.0, middle + 15.0, color, &state);
        }
    }
}
