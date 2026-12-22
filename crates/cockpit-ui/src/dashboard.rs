use std::collections::HashMap;

use cockpit_proto::{
    Action, Artwork, Hold, HoldMode, Kind, Layout, MacroKey, Process, Slot, TabId, TextSize, ToMac,
    ToPhone, Widget,
};

use crate::canvas::{Canvas, Color, Rect, SCREEN};
use crate::font::Face;
use crate::home::LookBoard;
use crate::lamps::{LampBoard, LampTouch};
use crate::macros::{Cap, MacroBoard, TINT, draw_button};
use crate::media::{Control, MediaPage};
use crate::slider::SliderTouch;
use crate::system::SystemPage;
use crate::theme::Palette;
use crate::web::{TabScroll, VideoSlider, WebPage};
use crate::{HEIGHT, WIDTH};

const SWIPE_THRESHOLD: f32 = 12.0;
const FLICK_SPEED: f32 = 350.0;
const LIGHT_PRESS: f32 = 0.3;
const HARD_PRESS: f32 = 0.85;
const HOLD_SECONDS: f64 = 0.45;
const REPEAT_SECONDS: f64 = 0.09;
const NOTICE_SECONDS: f64 = 3.5;
const HOST: Rect = Rect::new(14.0, 7.0, 340.0, 34.0);
const POWER: Rect = Rect::new(362.0, 7.0, 360.0, 34.0);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cue {
    Tap,
    Heavy,
    Success,
    Failure,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TouchPhase {
    Began,
    Moved,
    Ended,
    Cancelled,
}

#[derive(Debug, Clone, Copy)]
pub struct Touch {
    pub phase: TouchPhase,
    pub x: f32,
    pub y: f32,
    pub force: f32,
}

#[derive(Clone, Copy, Default)]
pub struct Press<'a> {
    pub point: Option<(f32, f32)>,
    pub process: Option<(&'a Process, f32)>,
}

impl Press<'_> {
    pub fn is_on(&self, area: Rect) -> bool {
        self.point.is_some_and(|(x, y)| area.contains(x, y))
    }
}

#[derive(Clone, Copy, Default)]
struct Frame {
    x: f32,
    y: f32,
    scale: f32,
}

impl Frame {
    fn local(&self, x: f32, y: f32) -> (f32, f32) {
        ((x - self.x) / self.scale, (y - self.y) / self.scale)
    }
}

enum Grab {
    Process { process: Process, depth: f32 },
    Lamp(LampTouch),
    Slider(SliderTouch<Control>, Rect),
    Video(TabId, SliderTouch<VideoSlider>, Rect),
}

struct HoldTimer {
    mode: HoldMode,
    at: f64,
    fired: bool,
}

#[derive(Default)]
enum Gesture {
    #[default]
    Idle,
    Pending {
        x: f32,
        y: f32,
        widget: Option<usize>,
        held: Option<(Process, f32)>,
        hold: Option<HoldTimer>,
    },
    Swipe {
        start: f32,
        origin: f32,
        last: (f32, f64),
        speed: f32,
    },
    Lamp(Frame, LampTouch),
    Slider(Frame, SliderTouch<Control>, Rect),
    Video(Frame, TabId, SliderTouch<VideoSlider>, Rect),
    Tabs(Frame, Rect, TabScroll),
}

#[derive(Default)]
struct Pager {
    page: usize,
    position: f32,
}

struct Notice {
    text: String,
    until: f64,
}

#[derive(Default)]
pub struct Dashboard {
    connected: bool,
    revision: u32,
    layout: Layout,
    palette: Palette,
    system: SystemPage,
    media: MediaPage,
    web: WebPage,
    watching_web: bool,
    macros: MacroBoard,
    looks: LookBoard,
    lamps: LampBoard,
    outputs: HashMap<Slot, String>,
    pager: Pager,
    gesture: Gesture,
    notice: Option<Notice>,
    artwork: Option<Artwork>,
    drawn_at: f64,
    outbox: Vec<ToMac>,
}

fn frame(widget: &Widget) -> (Frame, Rect) {
    let (x, y) = (f32::from(widget.area.x), f32::from(widget.area.y));
    let scale = widget.scale;
    let size = Rect::size(f32::from(widget.area.w) / scale, f32::from(widget.area.h) / scale);
    (Frame { x, y, scale }, size)
}

fn screen_area(widget: &Widget) -> Rect {
    let area = widget.area;
    Rect::new(f32::from(area.x), f32::from(area.y), f32::from(area.w), f32::from(area.h))
}

fn face(size: TextSize) -> Face {
    match size {
        TextSize::Small => Face::Small,
        TextSize::Body => Face::Body,
        TextSize::Title => Face::Title,
    }
}

impl Dashboard {
    pub fn disconnect(&mut self) {
        *self = Self {
            system: SystemPage::disconnected(self.system.dismissed()),
            pager: std::mem::take(&mut self.pager),
            looks: std::mem::take(&mut self.looks),
            layout: std::mem::take(&mut self.layout),
            palette: self.palette,
            drawn_at: self.drawn_at,
            ..Self::default()
        };
    }

    pub fn set_layout(&mut self, revision: u32, layout: Layout) {
        self.revision = revision;
        self.layout = layout.sanitized();
        self.palette = Palette::from(&self.layout.theme);
        self.outputs.clear();
        self.gesture = Gesture::Idle;
        self.pager.page = self.pager.page.min(self.layout.pages.len() - 1);
        self.watch_web();
    }

    pub fn show_page(&mut self, page: usize) {
        self.turn_to(page);
        self.pager.position = self.pager.page as f32;
    }

    pub fn page(&self) -> usize {
        self.pager.page
    }

    fn turn_to(&mut self, page: usize) {
        self.pager.page = page.min(self.layout.pages.len() - 1);
        self.watch_web();
    }

    fn widgets(&self) -> &[Widget] {
        &self.layout.pages[self.pager.page].widgets
    }

    fn watch_web(&mut self) {
        let shows_web = self.widgets().iter().any(|widget| widget.kind.watches_safari());
        let wanted = self.connected && shows_web;
        if wanted != self.watching_web {
            self.watching_web = wanted;
            self.outbox.push(ToMac::WatchWeb(wanted));
        }
    }

    pub fn take_commands(&mut self) -> std::vec::Drain<'_, ToMac> {
        self.outbox.drain(..)
    }

    pub fn take_artwork(&mut self) -> Option<Artwork> {
        self.artwork.take()
    }

    pub fn apply(&mut self, message: ToPhone, now: f64) -> Option<Cue> {
        match message {
            ToPhone::Hello(host) => {
                self.disconnect();
                self.system = SystemPage::connect(host, self.system.dismissed());
                self.connected = true;
                self.watch_web();
            }
            ToPhone::Layout { revision, layout } => self.set_layout(revision, layout),
            ToPhone::Output { revision, slot, text } => {
                if revision == self.revision {
                    self.outputs.insert(slot, text);
                }
            }
            ToPhone::Stats(stats) => self.system.push_stats(stats, now),
            ToPhone::Thermals(thermals) => self.system.set_thermals(thermals),
            ToPhone::Processes(processes) => self.system.set_processes(processes),
            ToPhone::Build(build) => {
                let project = build.project.clone();
                let cue = self.system.update_build(build, now)?;
                if !self.widgets().iter().any(|widget| matches!(widget.kind, Kind::Build { .. })) {
                    let outcome = if cue == Cue::Success { "built" } else { "failed" };
                    self.notify(format!("{project} {outcome}"), now);
                }
                return Some(cue);
            }
            ToPhone::Lamps(lamps) => self.lamps.update(lamps, now),
            ToPhone::Media(media) => self.media.update(media, now),
            ToPhone::Artwork(artwork) => {
                self.media.set_has_artwork(artwork.is_some());
                self.artwork = artwork;
            }
            ToPhone::Audio(audio) => self.media.set_audio(audio),
            ToPhone::Web(web) => self.web.update(web, now),
            ToPhone::Pair(_) => {}
            ToPhone::Macros(macros) => self.macros.update(macros),
            ToPhone::Notice(text) => {
                self.notify(text, now);
                return Some(Cue::Failure);
            }
        }
        None
    }

    fn notify(&mut self, text: String, now: f64) {
        self.notice = Some(Notice { text, until: now + NOTICE_SECONDS });
    }

    pub fn touch(&mut self, touch: Touch, now: f64) -> Option<Cue> {
        if !self.connected {
            return None;
        }
        match touch.phase {
            TouchPhase::Began => {
                self.gesture = self.begin(touch.x, touch.y, now);
                None
            }
            TouchPhase::Moved => self.moved(touch, now),
            TouchPhase::Ended => self.ended(touch, now),
            TouchPhase::Cancelled => {
                if let Gesture::Swipe { .. } = std::mem::take(&mut self.gesture) {
                    self.settle(0.0);
                }
                None
            }
        }
    }

    fn widget_at(&self, x: f32, y: f32, now: f64) -> Option<usize> {
        self.widgets().iter().rposition(|widget| {
            let is_visible = match widget.kind {
                Kind::Build { always } => always || self.system.shows_build(now),
                _ => true,
            };
            is_visible && !widget.hidden && screen_area(widget).contains(x, y)
        })
    }

    fn grab(&self, kind: &Kind, area: Rect, (x, y): (f32, f32), now: f64) -> Option<Grab> {
        match *kind {
            Kind::Processes => {
                let process = self.system.process_at(area, x, y, now)?.clone();
                Some(Grab::Process { process, depth: 0.0 })
            }
            Kind::Lamps => self.lamps.begin(area, x, y).map(Grab::Lamp),
            Kind::Player { artwork, buttons } => {
                let (slider, track) = self.media.begin_seek(area, (artwork, buttons), x, y)?;
                Some(Grab::Slider(slider, track))
            }
            Kind::Volume { channel } => {
                let (slider, track) = self.media.begin_level(area, channel, x, y)?;
                Some(Grab::Slider(slider, track))
            }
            Kind::Video { speeds, windows } => {
                let (tab, slider, track) = self.web.begin(area, (speeds, windows), x, y)?;
                Some(Grab::Video(tab, slider, track))
            }
            _ => None,
        }
    }

    fn begin(&self, x: f32, y: f32, now: f64) -> Gesture {
        let index = self.widget_at(x, y, now);
        let widget = index.map(|index| &self.widgets()[index]);
        let grabbed = widget.and_then(|widget| {
            let (frame, area) = frame(widget);
            Some((frame, self.grab(&widget.kind, area, frame.local(x, y), now)?))
        });
        match grabbed {
            Some((frame, Grab::Lamp(lamp))) => Gesture::Lamp(frame, lamp),
            Some((frame, Grab::Slider(slider, track))) => Gesture::Slider(frame, slider, track),
            Some((frame, Grab::Video(tab, slider, track))) => {
                Gesture::Video(frame, tab, slider, track)
            }
            Some((_, Grab::Process { process, depth })) => {
                Gesture::Pending { x, y, widget: index, held: Some((process, depth)), hold: None }
            }
            None => {
                let mode = widget.map_or(HoldMode::None, |widget| self.hold_mode(widget, x, y));
                let hold = (mode != HoldMode::None).then_some(HoldTimer {
                    mode,
                    at: now + HOLD_SECONDS,
                    fired: false,
                });
                Gesture::Pending { x, y, widget: index, held: None, hold }
            }
        }
    }

    fn key_at(&self, widget: &Widget, x: f32, y: f32) -> Option<MacroKey> {
        let (frame, area) = frame(widget);
        let point = frame.local(x, y);
        match widget.kind {
            Kind::Profile { title, columns } => {
                self.macros.profile_key(area, (title, columns), point)
            }
            Kind::Actions { columns } => self.macros.action_key(area, columns, point),
            _ => None,
        }
    }

    fn hold_mode(&self, widget: &Widget, x: f32, y: f32) -> HoldMode {
        match &widget.kind {
            Kind::Button { hold, .. } => HoldMode::from(hold.as_ref()),
            _ => {
                self.key_at(widget, x, y).map_or(HoldMode::None, |key| self.macros.hold_mode(key))
            }
        }
    }

    fn press(&mut self, index: usize, x: f32, y: f32, is_held: bool) -> Option<Cue> {
        let page = self.pager.page;
        let widget = &self.layout.pages[page].widgets[index];
        let Kind::Button { action, hold, .. } = &widget.kind else {
            let key = self.key_at(widget, x, y)?;
            self.outbox.push(self.macros.press(key, is_held));
            return Some(Cue::Tap);
        };
        let action = match hold {
            Some(Hold::Action(held)) if is_held => held,
            _ => action,
        };
        if let Action::Page(target) = *action {
            self.turn_to(usize::from(target));
        } else {
            let slot = Slot { page: page as u8, widget: index as u8 };
            self.outbox.push(ToMac::Trigger { revision: self.revision, slot, hold: is_held });
        }
        Some(Cue::Tap)
    }

    pub fn advance(&mut self, now: f64) -> Option<Cue> {
        let Gesture::Pending { x, y, widget: Some(index), hold: Some(timer), .. } =
            &mut self.gesture
        else {
            return None;
        };
        if now < timer.at {
            return None;
        }
        let (x, y, index) = (*x, *y, *index);
        let (is_first, is_repeating) = (!timer.fired, timer.mode == HoldMode::Repeat);
        timer.fired = true;
        timer.at = if is_repeating { now + REPEAT_SECONDS } else { f64::INFINITY };
        let page = self.pager.page;
        self.press(index, x, y, !is_repeating)?;
        if self.pager.page != page {
            self.gesture = Gesture::Idle;
        }
        is_first.then_some(Cue::Heavy)
    }

    fn moved(&mut self, touch: Touch, now: f64) -> Option<Cue> {
        let outbox = &mut self.outbox;
        match &mut self.gesture {
            Gesture::Pending { x, y, widget, held, .. } => {
                if (touch.x - *x).abs() > SWIPE_THRESHOLD {
                    self.gesture = Gesture::Swipe {
                        start: touch.x,
                        origin: self.pager.position,
                        last: (touch.x, now),
                        speed: 0.0,
                    };
                    return None;
                }
                if (touch.y - *y).abs() > SWIPE_THRESHOLD
                    && let Some(index) = *widget
                    && let widget = &self.layout.pages[self.pager.page].widgets[index]
                    && widget.kind == Kind::Tabs
                {
                    let (frame, area) = frame(widget);
                    let scroll = self.web.begin_scroll(frame.local(*x, *y).1);
                    self.gesture = Gesture::Tabs(frame, area, scroll);
                    return None;
                }
                let (process, depth) = held.as_mut()?;
                *depth = ((touch.force - LIGHT_PRESS) / (HARD_PRESS - LIGHT_PRESS)).clamp(0.0, 1.0);
                if *depth < 1.0 {
                    return None;
                }
                let (pid, started_us) = (process.pid, process.started_us);
                outbox.push(ToMac::Kill { pid, started_us, force: true });
                self.gesture = Gesture::Idle;
                return Some(Cue::Heavy);
            }
            Gesture::Swipe { start, origin, last, speed } => {
                let elapsed = (now - last.1).max(1e-3) as f32;
                *speed = (touch.x - last.0) / elapsed;
                *last = (touch.x, now);
                let position = *origin - (touch.x - *start) / WIDTH;
                self.pager.position =
                    position.clamp(-0.15, self.layout.pages.len() as f32 - 0.85);
            }
            Gesture::Lamp(frame, lamp) => {
                self.lamps.drag(lamp, frame.local(touch.x, 0.0).0, now, false, outbox);
            }
            Gesture::Slider(frame, slider, track) => {
                self.media.drag(slider, *track, frame.local(touch.x, 0.0).0, now, false, outbox);
            }
            Gesture::Video(frame, tab, slider, track) => {
                let x = frame.local(touch.x, 0.0).0;
                self.web.drag(*tab, (slider, *track), x, now, false, outbox);
            }
            Gesture::Tabs(frame, area, scroll) => {
                self.web.scroll(*area, scroll, frame.local(0.0, touch.y).1);
            }
            Gesture::Idle => {}
        }
        None
    }

    fn ended(&mut self, touch: Touch, now: f64) -> Option<Cue> {
        let outbox = &mut self.outbox;
        match std::mem::take(&mut self.gesture) {
            Gesture::Pending { hold: Some(HoldTimer { fired: true, .. }), .. } => None,
            Gesture::Pending { x, y, widget, .. } => self.tap(widget?, x, y, now),
            Gesture::Swipe { last, speed, .. } => {
                self.settle(if now - last.1 < 0.1 { speed } else { 0.0 });
                None
            }
            Gesture::Lamp(frame, lamp) => {
                let x = frame.local(touch.x, 0.0).0;
                self.lamps.finish(lamp, x, now, outbox).then_some(Cue::Tap)
            }
            Gesture::Slider(frame, mut slider, track) => {
                let x = frame.local(touch.x, 0.0).0;
                self.media.drag(&mut slider, track, x, now, true, outbox);
                Some(Cue::Tap)
            }
            Gesture::Video(frame, tab, mut slider, track) => {
                let x = frame.local(touch.x, 0.0).0;
                self.web.drag(tab, (&mut slider, track), x, now, true, outbox);
                Some(Cue::Tap)
            }
            Gesture::Tabs(..) | Gesture::Idle => None,
        }
    }

    fn settle(&mut self, speed: f32) {
        let position = self.pager.position;
        let target = if speed.abs() > FLICK_SPEED {
            if speed < 0.0 { position.ceil() } else { position.floor() }
        } else {
            position.round()
        };
        self.turn_to(target.max(0.0) as usize);
    }

    fn tap(&mut self, index: usize, x: f32, y: f32, now: f64) -> Option<Cue> {
        let page = self.pager.page;
        let widget = &self.layout.pages[page].widgets[index];
        if matches!(widget.kind, Kind::Button { .. } | Kind::Profile { .. } | Kind::Actions { .. }) {
            return self.press(index, x, y, false);
        }
        let (frame, area) = frame(widget);
        let (x, y) = frame.local(x, y);
        let outbox = &mut self.outbox;
        match widget.kind {
            Kind::Processes => self.system.tap_process(area, x, y, now, outbox),
            Kind::Build { .. } => self.system.dismiss_build(now),
            Kind::Looks { targets, colors, whites, scenes } => {
                let visible = [targets, colors, whites, scenes];
                self.looks.tap((area, visible), (x, y), &mut self.lamps, now, outbox)
            }
            Kind::Player { artwork, buttons } => {
                self.media.tap_player(area, (artwork, buttons), (x, y), now, outbox)
            }
            Kind::Volume { channel } => self.media.tap_volume(area, channel, (x, y), outbox),
            Kind::Video { speeds, windows } => {
                self.web.tap_video(area, (speeds, windows), (x, y), now, outbox)
            }
            Kind::Tabs => self.web.tap_tab(area, (x, y), outbox),
            _ => None,
        }
    }

    pub fn draw(&mut self, canvas: &mut Canvas, now: f64) {
        canvas.palette = self.palette;
        canvas.clear();
        let elapsed = (now - self.drawn_at).clamp(0.0, 0.1) as f32;
        self.drawn_at = now;
        if !self.connected {
            draw_waiting(canvas, now);
            return;
        }
        self.system.animate(now);
        if !matches!(self.gesture, Gesture::Swipe { .. }) {
            let distance = self.pager.page as f32 - self.pager.position;
            self.pager.position += distance * (1.0 - (-elapsed * 14.0).exp());
            if distance.abs() < 0.0005 {
                self.pager.position = self.pager.page as f32;
            }
        }
        let layout = std::mem::take(&mut self.layout.pages);
        for (page, content) in layout.iter().enumerate() {
            let offset = (page as f32 - self.pager.position) * WIDTH;
            if offset.abs() >= WIDTH {
                continue;
            }
            for (index, widget) in content.widgets.iter().enumerate() {
                if widget.hidden {
                    continue;
                }
                let slot = Slot { page: page as u8, widget: index as u8 };
                self.draw_widget(canvas, widget, slot, offset, now);
            }
        }
        self.layout.pages = layout;
        canvas.palette = self.palette;
        if self.layout.header {
            canvas.place(HOST, 1.0);
            self.system.draw_host(canvas, HOST);
            canvas.place(POWER, 1.0);
            self.system.draw_power(canvas, POWER);
        }
        canvas.place(SCREEN, 1.0);
        self.draw_dots(canvas);
        self.draw_notice(canvas, now);
    }

    fn draw_widget(
        &mut self,
        canvas: &mut Canvas,
        widget: &Widget,
        slot: Slot,
        offset: f32,
        now: f64,
    ) {
        let (frame, area) = frame(widget);
        let screen = screen_area(widget);
        canvas.place(Rect { x: screen.x + offset, ..screen }, widget.scale);
        canvas.palette = self.palette;
        if let Some(accent) = widget.accent {
            canvas.palette.accent = Color::rgb(accent);
        }
        if let Some(fill) = widget.fill {
            canvas.palette.panel = Color::rgb(fill);
        }
        if let Some(ink) = widget.ink {
            canvas.palette.text = Color::rgb(ink);
            canvas.palette.muted = Color::rgb(ink).alpha(0.62);
        }
        if let Some(radius) = widget.radius {
            canvas.palette.radius = radius;
        }
        let title = widget.title.as_deref();
        if widget.panel && !matches!(widget.kind, Kind::Build { .. }) {
            canvas.panel(area);
        }
        let press = match &self.gesture {
            Gesture::Pending { x, y, widget: Some(index), held, .. }
                if (self.pager.page, *index) == (slot.page.into(), slot.widget.into()) =>
            {
                Press {
                    point: Some(frame.local(*x, *y)),
                    process: held.as_ref().map(|(process, depth)| (process, *depth)),
                }
            }
            _ => Press::default(),
        };
        let press = Press { process: press.process.filter(|(_, depth)| *depth > 0.0), ..press };
        match &widget.kind {
            Kind::Host => self.system.draw_host(canvas, area),
            Kind::Power => self.system.draw_power(canvas, area),
            &Kind::Processor { graph, cores } => {
                let title = title.unwrap_or("Processor");
                self.system.draw_processor(canvas, area, (title, graph, cores), now);
            }
            &Kind::Metric { metric, style } => {
                self.system.draw_metric(canvas, area, title, (metric, style), now);
            }
            Kind::Processes => {
                let title = title.unwrap_or("Processes");
                self.system.draw_processes(canvas, area, title, press, now);
            }
            &Kind::Build { always } => self.system.draw_build(canvas, area, always, now),
            Kind::Lamps => self.lamps.draw(canvas, area),
            &Kind::Looks { targets, colors, whites, scenes } => {
                let visible = [targets, colors, whites, scenes];
                self.looks.draw(canvas, (area, visible), &self.lamps, press);
            }
            &Kind::Player { artwork, buttons } => {
                self.media.draw_player(canvas, area, (artwork, buttons), press, now);
            }
            &Kind::Volume { channel } => {
                self.media.draw_volume(canvas, area, (channel, title), press, now);
            }
            &Kind::Video { speeds, windows } => {
                self.web.draw_video(canvas, area, (speeds, windows), press, now);
            }
            Kind::Tabs => self.web.draw_tabs(canvas, area, press),
            &Kind::Profile { title: shows_title, columns } => {
                let heading = shows_title.then(|| title.unwrap_or_default());
                self.macros.draw_profile(canvas, area, (heading, columns), press);
            }
            &Kind::Actions { columns } => self.macros.draw_actions(canvas, area, columns, press),
            Kind::Button { label, icon, hold, .. } => {
                let fill = match widget.accent {
                    Some(accent) => Color::rgb(accent).alpha(TINT),
                    None => canvas.palette.panel,
                };
                canvas.panel(area);
                let cap = Cap { label, icon: *icon, hold: HoldMode::from(hold.as_ref()) };
                draw_button(canvas, area, fill, press.is_on(area), &cap);
            }
            Kind::Text { text, size, centered } => {
                let color = match widget.accent.or(widget.ink) {
                    Some(color) => Color::rgb(color),
                    None => canvas.palette.muted,
                };
                let left = if widget.panel { 14.0 } else { 0.0 };
                draw_lines(canvas, face(*size), Rect { x: left, ..area }, *centered, color, text);
            }
            Kind::Command { label, size, .. } => {
                let Palette { text, muted, .. } = canvas.palette;
                let left = 14.0;
                let mut top = 6.0;
                if !label.is_empty() {
                    canvas.text_fitted(Face::Body, left, 21.0, area.w - 28.0, muted, label);
                    top = 24.0;
                }
                let output = self.outputs.get(&slot).map_or("...", String::as_str);
                let color = if widget.accent.is_some() { canvas.palette.accent } else { text };
                let area = Rect { x: left, y: top, w: area.w, h: area.h - top };
                draw_lines(canvas, face(*size), area, false, color, output);
            }
        }
        if let Some(border) = widget.border {
            let radius = canvas.palette.radius;
            canvas.outline(area, radius, 1.5 / widget.scale, Color::rgb(border));
        }
    }

    fn draw_dots(&self, canvas: &mut Canvas) {
        let pages = self.layout.pages.len();
        if pages < 2 {
            return;
        }
        let Palette { accent, muted, .. } = canvas.palette;
        let left = WIDTH / 2.0 - (pages - 1) as f32 * 7.0;
        for page in 0..pages {
            let nearness = 1.0 - (page as f32 - self.pager.position).abs().min(1.0);
            let width = 4.0 + 8.0 * nearness;
            let x = left + page as f32 * 14.0;
            let area = Rect::new(x - width / 2.0, HEIGHT - 9.0, width, 4.0);
            canvas.rounded(area, 2.0, if nearness > 0.5 { accent } else { muted.alpha(0.6) });
        }
    }

    fn draw_notice(&self, canvas: &mut Canvas, now: f64) {
        let Some(notice) = self.notice.as_ref().filter(|notice| notice.until > now) else { return };
        let Palette { accent, raised, text, .. } = canvas.palette;
        let width = canvas.fonts.width(Face::Body, &notice.text).min(WIDTH - 80.0);
        let area = Rect::new((WIDTH - width) / 2.0 - 16.0, HEIGHT - 58.0, width + 32.0, 36.0);
        canvas.rounded(area, 10.0, accent);
        canvas.rounded(area.inset(1.0), 9.0, raised);
        canvas.text_fitted(Face::Body, area.x + 16.0, area.y + 23.0, width + 1.0, text, &notice.text);
    }
}

fn draw_lines(
    canvas: &mut Canvas,
    face: Face,
    area: Rect,
    centered: bool,
    color: Color,
    text: &str,
) {
    let (height, ascent) = match face {
        Face::Small => (15.0, 11.0),
        Face::Body => (18.0, 13.5),
        Face::Title | Face::Huge => (26.0, 19.5),
    };
    let lines = text.lines().count().min((area.h / height).max(1.0) as usize);
    let top = area.y + ((area.h - lines as f32 * height) / 2.0).max(0.0);
    let top = if centered || lines == 1 { top } else { area.y };
    for (index, line) in text.lines().take(lines).enumerate() {
        let baseline = top + index as f32 * height + ascent;
        if centered {
            let row = Rect::new(0.0, baseline - 5.0, area.w, 0.0);
            let row = if face == Face::Title { Rect { y: baseline - 7.0, ..row } } else { row };
            canvas.label(face, row, 4.0, color, line);
        } else {
            canvas.text_fitted(face, area.x, baseline, area.w - 2.0 * area.x, color, line);
        }
    }
}

fn draw_waiting(canvas: &mut Canvas, now: f64) {
    let Palette { accent, raised, text, muted, .. } = canvas.palette;
    let (x, y) = (WIDTH / 2.0, HEIGHT / 2.0);
    let sweep = ((now * 0.45).fract() * std::f64::consts::TAU).cos() as f32;
    canvas.rounded(Rect::new(x - 90.0, y + 34.0, 180.0, 2.0), 1.0, raised);
    canvas.rounded(Rect::new(x - 20.0 + sweep * 70.0, y + 34.0, 40.0, 2.0), 1.0, accent);
    canvas.text_centered(Face::Title, x, y - 8.0, text, "Waiting for the Mac");
    let hint = "Plug in the cable once, then the same Wi-Fi is enough";
    canvas.text_centered(Face::Body, x, y + 14.0, muted, hint);
}

#[cfg(test)]
mod tests {
    use std::net::Ipv4Addr;

    use cockpit_proto::{
        Area, Audio, AudioDevice, Build, BuildState, Channel, Host, Icon, KeyCap, Lamp, Look, Macros,
        Media, MediaCommand, Metric, MetricStyle, Page, Tab, Video, VideoCommand, Web, WebAccess,
    };

    use super::*;

    const SYSTEM: usize = 0;
    const MEDIA: usize = 1;
    const WEB: usize = 2;
    const MACROS: usize = 3;
    const HOME: usize = 4;
    const LAMPS_WIDTH: f32 = 248.0;

    const FIRST_ROW: (f32, f32) = (500.0, 80.0);
    const SECOND_ROW: (f32, f32) = (500.0, 104.0);
    const QUIT: (f32, f32) = (690.0, 80.0);

    fn host() -> Host {
        Host {
            version: 1,
            name: "mac".into(),
            chip: "M4".into(),
            efficiency_cores: 6,
            performance_cores: 4,
            memory_bytes: 1 << 34,
        }
    }

    fn connected() -> Dashboard {
        let mut dashboard = Dashboard::default();
        dashboard.apply(ToPhone::Hello(host()), 0.0);
        dashboard
    }

    fn send(dashboard: &mut Dashboard, phase: TouchPhase, x: f32, y: f32, force: f32, now: f64) {
        dashboard.touch(Touch { phase, x, y, force }, now);
    }

    fn tap(dashboard: &mut Dashboard, (x, y): (f32, f32), now: f64) {
        send(dashboard, TouchPhase::Began, x, y, 0.1, now);
        send(dashboard, TouchPhase::Ended, x, y, 0.0, now + 0.05);
    }

    fn commands(dashboard: &mut Dashboard) -> Vec<ToMac> {
        dashboard.take_commands().collect()
    }

    fn process(pid: i32) -> Process {
        Process { pid, started_us: 9, name: "p".into(), cpu: 0.1, memory: 1, killable: true }
    }

    fn cap(label: &str) -> KeyCap {
        KeyCap { label: label.into(), ..KeyCap::default() }
    }

    fn lamp(ip: Ipv4Addr) -> Lamp {
        Lamp { ip, on: true, dimming: Some(50), look: None }
    }

    #[test]
    fn quitting_needs_a_confirmation_and_targets_the_chosen_process() {
        let mut dashboard = connected();
        dashboard.apply(ToPhone::Processes(vec![process(1), process(2)]), 0.0);
        tap(&mut dashboard, SECOND_ROW, 1.0);
        assert!(commands(&mut dashboard).is_empty());
        dashboard.apply(ToPhone::Processes(vec![process(7), process(8)]), 1.5);
        tap(&mut dashboard, QUIT, 2.0);
        let kill = ToMac::Kill { pid: 2, started_us: 9, force: false };
        assert_eq!(commands(&mut dashboard), [kill]);
    }

    #[test]
    fn stale_confirmation_does_not_quit() {
        let mut dashboard = connected();
        dashboard.apply(ToPhone::Processes(vec![process(5)]), 0.0);
        tap(&mut dashboard, QUIT, 1.0);
        tap(&mut dashboard, QUIT, 9.0);
        assert!(commands(&mut dashboard).is_empty());
    }

    #[test]
    fn hard_press_forces_the_process_held_at_touch_down() {
        let mut dashboard = connected();
        dashboard.apply(ToPhone::Processes(vec![process(1)]), 0.0);
        let (x, y) = FIRST_ROW;
        send(&mut dashboard, TouchPhase::Began, x, y, 0.1, 1.0);
        dashboard.apply(ToPhone::Processes(vec![process(7)]), 1.1);
        send(&mut dashboard, TouchPhase::Moved, x, y, 0.6, 1.2);
        assert!(commands(&mut dashboard).is_empty());
        send(&mut dashboard, TouchPhase::Moved, x, y, 0.95, 1.3);
        send(&mut dashboard, TouchPhase::Ended, x, y, 0.0, 1.4);
        let kill = ToMac::Kill { pid: 1, started_us: 9, force: true };
        assert_eq!(commands(&mut dashboard), [kill]);
    }

    #[test]
    fn lamp_tap_toggles_and_drag_dims() {
        let mut dashboard = connected();
        let ip = Ipv4Addr::new(10, 0, 0, 6);
        dashboard.apply(ToPhone::Lamps(vec![lamp(ip)]), 0.0);
        tap(&mut dashboard, (500.0, 350.0), 1.0);
        assert_eq!(commands(&mut dashboard), [ToMac::SetLamp { ip, on: false, dimming: None }]);
        send(&mut dashboard, TouchPhase::Began, 500.0, 350.0, 0.1, 2.0);
        let end = 500.0 + LAMPS_WIDTH / 2.0;
        send(&mut dashboard, TouchPhase::Ended, end, 350.0, 0.0, 2.2);
        let dimmed = ToMac::SetLamp { ip, on: true, dimming: Some(60) };
        assert_eq!(commands(&mut dashboard), [dimmed]);
        assert_eq!(dashboard.pager.page, SYSTEM);
    }

    #[test]
    fn swiping_changes_page_without_triggering_a_tap() {
        let mut dashboard = connected();
        dashboard.apply(ToPhone::Processes(vec![process(1)]), 0.0);
        let (x, y) = QUIT;
        send(&mut dashboard, TouchPhase::Began, x, y, 0.1, 1.0);
        for step in 1..=5 {
            let at = 1.0 + f64::from(step) * 0.02;
            send(&mut dashboard, TouchPhase::Moved, x - 40.0 * step as f32, y, 0.1, at);
        }
        send(&mut dashboard, TouchPhase::Ended, x - 200.0, y, 0.0, 1.11);
        assert_eq!(dashboard.pager.page, MEDIA);
        assert!(commands(&mut dashboard).is_empty());
    }

    #[test]
    fn macros_and_sliders_send_their_commands() {
        let mut dashboard = connected();
        let macros = Macros {
            revision: 4,
            profile: "Rex".into(),
            buttons: vec![cap("a"), cap("b")],
            actions: vec![cap("c")],
        };
        dashboard.apply(ToPhone::Macros(macros), 0.0);
        dashboard.show_page(MACROS);
        assert!(commands(&mut dashboard).is_empty());
        tap(&mut dashboard, (250.0, 120.0), 1.0);
        let press = ToMac::Press { revision: 4, key: MacroKey::Button(1), hold: false };
        assert_eq!(commands(&mut dashboard), [press]);

        let input = AudioDevice { name: "m".into(), level: Some(0.2), muted: Some(false) };
        dashboard.apply(ToPhone::Audio(Audio { output: AudioDevice::default(), input }), 1.0);
        dashboard.show_page(MEDIA);
        tap(&mut dashboard, (547.0, 370.0), 2.0);
        let level = ToMac::SetLevel { channel: Channel::Input, level: 0.5 };
        assert_eq!(commands(&mut dashboard), [level]);
        tap(&mut dashboard, (670.0, 335.0), 3.0);
        let mute = ToMac::SetMuted { channel: Channel::Input, muted: true };
        assert_eq!(commands(&mut dashboard), [mute]);
    }

    #[test]
    fn looks_apply_to_every_lamp_until_one_is_selected() {
        let mut dashboard = connected();
        let (first, second) = (Ipv4Addr::new(10, 0, 0, 6), Ipv4Addr::new(10, 0, 0, 7));
        dashboard.apply(ToPhone::Lamps(vec![lamp(first), lamp(second)]), 0.0);
        dashboard.show_page(HOME);
        let red = Look::Color([255, 0, 0]);
        tap(&mut dashboard, (290.0, 120.0), 1.0);
        let both = [first, second].map(|ip| ToMac::SetLook { ip, look: red });
        assert_eq!(commands(&mut dashboard), both);
        tap(&mut dashboard, (690.0, 65.0), 2.0);
        tap(&mut dashboard, (290.0, 120.0), 3.0);
        assert_eq!(commands(&mut dashboard), [ToMac::SetLook { ip: second, look: red }]);
    }

    fn web(tabs: u32) -> Web {
        let tab = |index| Tab {
            id: TabId { window: 5, index },
            title: format!("tab {index}"),
            site: "example.com".into(),
            active: index == 1,
        };
        let video = Video {
            tab: TabId { window: 5, index: 2 },
            title: "v".into(),
            site: "example.com".into(),
            playing: true,
            elapsed: 100.0,
            duration: 200.0,
            volume: 1.0,
            muted: false,
            speed: 2.0,
        };
        Web { access: WebAccess::Full, tabs: (1..=tabs).map(tab).collect(), video: Some(video) }
    }

    #[test]
    fn safari_is_watched_only_while_its_page_is_open() {
        let mut dashboard = connected();
        dashboard.show_page(WEB);
        assert_eq!(commands(&mut dashboard), [ToMac::WatchWeb(true)]);
        dashboard.disconnect();
        assert!(commands(&mut dashboard).is_empty());
        dashboard.apply(ToPhone::Hello(host()), 1.0);
        assert_eq!(commands(&mut dashboard), [ToMac::WatchWeb(true)]);
        dashboard.show_page(HOME);
        assert_eq!(commands(&mut dashboard), [ToMac::WatchWeb(false)]);
    }

    #[test]
    fn video_controls_target_the_tab_that_plays() {
        let mut dashboard = connected();
        dashboard.show_page(WEB);
        dashboard.apply(ToPhone::Web(web(2)), 10.0);
        commands(&mut dashboard);
        let tab = TabId { window: 5, index: 2 };
        let video = |command| ToMac::Video { tab, command };
        tap(&mut dashboard, (360.0, 215.0), 14.95);
        tap(&mut dashboard, (360.0, 215.0), 14.95);
        let jumps = [120.0, 130.0].map(|at| video(VideoCommand::Seek(at)));
        assert_eq!(commands(&mut dashboard), jumps);
        tap(&mut dashboard, (28.0 + 204.0, 147.0), 16.0);
        assert_eq!(commands(&mut dashboard), [video(VideoCommand::Seek(100.0))]);
        tap(&mut dashboard, (60.0, 320.0), 17.0);
        assert_eq!(commands(&mut dashboard), [video(VideoCommand::Speed(0.5))]);
    }

    #[test]
    fn tabs_scroll_without_opening_one() {
        let mut dashboard = connected();
        dashboard.show_page(WEB);
        dashboard.apply(ToPhone::Web(web(12)), 0.0);
        commands(&mut dashboard);
        send(&mut dashboard, TouchPhase::Began, 550.0, 300.0, 0.1, 1.0);
        send(&mut dashboard, TouchPhase::Moved, 550.0, 280.0, 0.1, 1.1);
        send(&mut dashboard, TouchPhase::Moved, 550.0, 210.0, 0.1, 1.2);
        send(&mut dashboard, TouchPhase::Ended, 550.0, 210.0, 0.0, 1.3);
        assert!(commands(&mut dashboard).is_empty());
        tap(&mut dashboard, (550.0, 100.0), 2.0);
        assert_eq!(commands(&mut dashboard), [ToMac::ShowTab(TabId { window: 5, index: 3 })]);
    }

    #[test]
    fn music_jumps_accumulate_from_the_live_position() {
        let mut dashboard = connected();
        let media = Media {
            application: "Music".into(),
            title: "t".into(),
            artist: "a".into(),
            playing: true,
            elapsed: 50.0,
            duration: 200.0,
            rate: 1.0,
        };
        dashboard.apply(ToPhone::Media(Some(media)), 0.0);
        dashboard.show_page(MEDIA);
        let forward = (280.0 + 4.0 * 61.7 + 20.0, 250.0);
        tap(&mut dashboard, forward, 4.95);
        tap(&mut dashboard, forward, 4.95);
        let jumps = [65.0, 75.0].map(|at| ToMac::Media(MediaCommand::Seek(at)));
        assert_eq!(commands(&mut dashboard), jumps);
    }

    #[test]
    fn finished_build_cues_once() {
        let mut dashboard = connected();
        let build = Build {
            id: 3,
            project: "p".into(),
            command: "cargo build".into(),
            state: BuildState::Succeeded,
            done: 1,
            total: 1,
            current: String::new(),
            errors: 0,
            warnings: 0,
            first_error: None,
            elapsed_ms: 10,
        };
        assert_eq!(dashboard.apply(ToPhone::Build(build.clone()), 0.0), Some(Cue::Success));
        assert_eq!(dashboard.apply(ToPhone::Build(build), 0.1), None);
    }

    #[test]
    fn custom_buttons_follow_their_place_scale_and_revision() {
        let mut dashboard = connected();
        let button = |x, action| {
            let kind = Kind::Button { label: "b".into(), action, icon: None, hold: None };
            Widget { scale: 2.0, ..Widget::new(Area::new(x, 100, 100, 100), kind) }
        };
        let page = |widgets| Page { name: "p".into(), widgets };
        let pages = vec![
            page(vec![button(0, Action::Run("true".into())), button(200, Action::Page(1))]),
            page(Vec::new()),
        ];
        dashboard.apply(
            ToPhone::Layout { revision: 9, layout: Layout { pages, ..Layout::classic() } },
            0.0,
        );
        tap(&mut dashboard, (95.0, 195.0), 1.0);
        let slot = Slot { page: 0, widget: 0 };
        assert_eq!(commands(&mut dashboard), [ToMac::Trigger { revision: 9, slot, hold: false }]);
        tap(&mut dashboard, (150.0, 150.0), 2.0);
        tap(&mut dashboard, (250.0, 150.0), 3.0);
        assert!(commands(&mut dashboard).is_empty());
        assert_eq!(dashboard.page(), 1);
    }

    fn with_button(hold: Hold) -> Dashboard {
        let mut dashboard = connected();
        let kind = Kind::Button {
            label: "b".into(),
            action: Action::Keys("a".into()),
            icon: Some(Icon::Play),
            hold: Some(hold),
        };
        let widgets = vec![Widget::new(Area::new(0, 0, 100, 100), kind)];
        let page = |widgets| Page { name: "p".into(), widgets };
        let pages = vec![page(widgets), page(Vec::new())];
        dashboard.set_layout(3, Layout { pages, ..Layout::classic() });
        dashboard
    }

    fn triggers(dashboard: &mut Dashboard) -> Vec<bool> {
        let held = |command| match command {
            ToMac::Trigger { hold, .. } => hold,
            other => panic!("{other:?}"),
        };
        commands(dashboard).into_iter().map(held).collect()
    }

    #[test]
    fn a_long_press_replaces_the_tap() {
        let mut dashboard = with_button(Hold::Action(Action::Keys("b".into())));
        send(&mut dashboard, TouchPhase::Began, 50.0, 50.0, 0.1, 1.0);
        assert_eq!(dashboard.advance(1.3), None);
        assert_eq!(dashboard.advance(1.5), Some(Cue::Heavy));
        assert_eq!(dashboard.advance(3.0), None);
        send(&mut dashboard, TouchPhase::Ended, 50.0, 50.0, 0.0, 3.1);
        assert_eq!(triggers(&mut dashboard), [true]);
        tap(&mut dashboard, (50.0, 50.0), 4.0);
        assert_eq!(triggers(&mut dashboard), [false]);
    }

    #[test]
    fn a_repeating_button_stops_when_released_or_swiped() {
        let mut dashboard = with_button(Hold::Repeat);
        send(&mut dashboard, TouchPhase::Began, 50.0, 50.0, 0.1, 1.0);
        for at in [1.5, 1.6, 1.7] {
            dashboard.advance(at);
        }
        send(&mut dashboard, TouchPhase::Ended, 50.0, 50.0, 0.0, 1.8);
        assert_eq!(dashboard.advance(2.5), None);
        assert_eq!(triggers(&mut dashboard), [false; 3]);
        send(&mut dashboard, TouchPhase::Began, 50.0, 50.0, 0.1, 3.0);
        send(&mut dashboard, TouchPhase::Moved, 80.0, 50.0, 0.1, 3.1);
        assert_eq!(dashboard.advance(4.0), None);
        assert!(triggers(&mut dashboard).is_empty());
    }

    #[test]
    fn a_long_press_can_change_page_and_hidden_widgets_ignore_touches() {
        let mut dashboard = with_button(Hold::Action(Action::Page(1)));
        send(&mut dashboard, TouchPhase::Began, 50.0, 50.0, 0.1, 1.0);
        dashboard.advance(1.5);
        assert_eq!(dashboard.page(), 1);
        dashboard.show_page(0);
        dashboard.layout.pages[0].widgets[0].hidden = true;
        tap(&mut dashboard, (50.0, 50.0), 3.0);
        assert!(commands(&mut dashboard).is_empty());
    }

    #[test]
    fn every_metric_draws_in_every_style() {
        let mut canvas = Canvas::new(crate::FontAtlas::new(1.0));
        let mut dashboard = connected();
        crate::demo::feed(&mut dashboard);
        let metrics = [
            Metric::Processor, Metric::Gpu, Metric::Memory, Metric::Network, Metric::Disk,
            Metric::Temperature, Metric::Power, Metric::Fan,
        ];
        let styles =
            [MetricStyle::Graph, MetricStyle::Bar, MetricStyle::Ring, MetricStyle::Number];
        for (metric, style) in metrics.into_iter().flat_map(|m| styles.map(|s| (m, s))) {
            for (w, h) in [(20, 20), (222, 78), (140, 160)] {
                let kind = Kind::Metric { metric, style };
                let widget = Widget {
                    border: Some([255; 3]),
                    ink: Some([1, 2, 3]),
                    fill: Some([9; 3]),
                    radius: Some(200.0),
                    ..Widget::new(Area::new(0, 0, w, h), kind)
                };
                let pages = vec![Page { name: "p".into(), widgets: vec![widget] }];
                dashboard.set_layout(1, Layout { pages, ..Layout::classic() });
                dashboard.draw(&mut canvas, 65.0);
            }
        }
    }

    #[test]
    fn shrinking_the_layout_keeps_a_valid_page() {
        let mut dashboard = connected();
        dashboard.show_page(HOME);
        send(&mut dashboard, TouchPhase::Began, 300.0, 200.0, 0.1, 1.0);
        let mut layout = Layout::classic();
        layout.pages.truncate(1);
        dashboard.apply(ToPhone::Layout { revision: 2, layout }, 1.1);
        send(&mut dashboard, TouchPhase::Ended, 300.0, 200.0, 0.0, 1.2);
        assert_eq!(dashboard.page(), SYSTEM);
        assert!(commands(&mut dashboard).is_empty());
    }

    #[test]
    fn every_widget_draws_at_any_size() {
        let mut canvas = Canvas::new(crate::FontAtlas::new(1.0));
        let mut dashboard = connected();
        crate::demo::feed(&mut dashboard);
        for page in Layout::classic().pages {
            for (w, h, scale) in [(20, 20, 3.0), (60, 400, 0.6), (736, 30, 1.0), (736, 414, 0.6)] {
                let widgets = page.widgets.iter().map(|widget| Widget {
                    area: Area::new(0, 0, w, h),
                    scale,
                    ..widget.clone()
                });
                let pages = vec![Page { name: "p".into(), widgets: widgets.collect() }];
                dashboard.set_layout(1, Layout { pages, ..Layout::classic() });
                dashboard.draw(&mut canvas, 65.0);
                for x in [1.0, f32::from(w) / 2.0] {
                    tap(&mut dashboard, (x, f32::from(h) / 2.0), 65.0);
                }
            }
        }
    }
}
