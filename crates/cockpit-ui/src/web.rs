use cockpit_proto::{Tab, TabId, ToMac, Video, VideoCommand, Web, WebAccess};

use crate::canvas::{Canvas, Rect};
use crate::dashboard::{Cue, Press};
use crate::font::Face;
use crate::media::{draw_playback, draw_progress, wrap};
use crate::slider::{Slider, SliderTouch};
use crate::system::percent;
use crate::theme::{AMBER, MUTED, PANEL, PRESSED, RAISED, RED, TEAL, TEXT};

const PLAYER: Rect = Rect::new(14.0, 42.0, 436.0, 358.0);
const TABS: Rect = Rect::new(458.0, 42.0, 264.0, 358.0);
const LEFT: f32 = 28.0;
const WIDTH: f32 = 408.0;
const PROGRESS: Rect = Rect::new(LEFT, 144.0, WIDTH, 6.0);
const VOLUME: Rect = Rect::new(LEFT, 262.0, 310.0, 30.0);
const MUTE: Rect = Rect::new(LEFT + 318.0, 262.0, 90.0, 30.0);
const SPEEDS: [(f32, &str); 6] =
    [(0.5, "0.5x"), (1.0, "1x"), (1.25, "1.25x"), (1.5, "1.5x"), (1.75, "1.75x"), (2.0, "2x")];
const PICTURE: Rect = Rect::new(LEFT, 346.0, 200.0, 42.0);
const FULLSCREEN: Rect = Rect::new(LEFT + 208.0, 346.0, 200.0, 42.0);
const JUMPS: [f64; 2] = [-10.0, 10.0];
const ROWS_TOP: f32 = 80.0;
const ROW_HEIGHT: f32 = 45.0;
const VISIBLE_ROWS: usize = 7;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VideoSlider {
    Seek,
    Volume,
}

pub struct TabScroll {
    y: f32,
    first: usize,
}

#[derive(Default)]
pub struct WebPage {
    web: Option<Web>,
    received_at: f64,
    slider: Slider<VideoSlider>,
    first: usize,
}

fn transport(index: usize) -> Rect {
    Rect::new(LEFT + index as f32 * 138.0, 186.0, 132.0, 62.0)
}

fn speed_button(index: usize) -> Rect {
    Rect::new(LEFT + index as f32 * 68.8, 304.0, 64.0, 32.0)
}

fn row(index: usize) -> Rect {
    Rect::new(TABS.x + 6.0, ROWS_TOP + index as f32 * ROW_HEIGHT, TABS.w - 12.0, ROW_HEIGHT - 4.0)
}

fn position(video: &Video, received_at: f64, now: f64) -> f64 {
    let since = if video.playing { (now - received_at).max(0.0) } else { 0.0 };
    let elapsed = video.elapsed + since * f64::from(video.speed);
    if video.duration > 0.0 { elapsed.clamp(0.0, video.duration) } else { elapsed.max(0.0) }
}

impl WebPage {
    pub fn update(&mut self, web: Web, now: f64) {
        self.first = self.first.min(web.tabs.len().saturating_sub(VISIBLE_ROWS));
        self.web = Some(web);
        self.received_at = now;
    }

    fn video(&self) -> Option<&Video> {
        self.web.as_ref()?.video.as_ref()
    }

    fn tabs(&self) -> &[Tab] {
        self.web.as_ref().map_or(&[], |web| &web.tabs)
    }

    pub fn begin(&self, x: f32, y: f32) -> Option<(TabId, SliderTouch<VideoSlider>)> {
        let video = self.video()?;
        let on_progress = Rect::new(LEFT, PROGRESS.y - 16.0, WIDTH, 36.0).contains(x, y);
        let control = if video.duration > 0.0 && on_progress {
            VideoSlider::Seek
        } else if VOLUME.contains(x, y) {
            VideoSlider::Volume
        } else {
            return None;
        };
        Some((video.tab, SliderTouch::new(control)))
    }

    pub fn drag(
        &mut self,
        tab: TabId,
        touch: &mut SliderTouch<VideoSlider>,
        x: f32,
        now: f64,
        last: bool,
        outbox: &mut Vec<ToMac>,
    ) {
        let area = match touch.control {
            VideoSlider::Seek => PROGRESS,
            VideoSlider::Volume => VOLUME,
        };
        let due = self.slider.drag(touch, area, x, now, last);
        let duration = self.video().filter(|video| video.tab == tab).map(|video| video.duration);
        let command = match (touch.control, duration) {
            (VideoSlider::Volume, _) if due => VideoCommand::Volume(touch.value),
            (VideoSlider::Seek, Some(duration)) if last => {
                VideoCommand::Seek(f64::from(touch.value) * duration)
            }
            _ => return,
        };
        outbox.push(ToMac::Video { tab, command });
    }

    pub fn begin_scroll(&self, x: f32, y: f32) -> Option<TabScroll> {
        TABS.contains(x, y).then_some(TabScroll { y, first: self.first })
    }

    pub fn scroll(&mut self, scroll: &TabScroll, y: f32) {
        let last = self.tabs().len().saturating_sub(VISIBLE_ROWS);
        let first = scroll.first as f32 + ((scroll.y - y) / ROW_HEIGHT).round();
        self.first = (first.max(0.0) as usize).min(last);
    }

    pub fn tap(&mut self, x: f32, y: f32, now: f64, outbox: &mut Vec<ToMac>) -> Option<Cue> {
        if let Some(index) = (0..VISIBLE_ROWS).find(|&index| row(index).contains(x, y)) {
            let index = self.first + index;
            let tabs = &mut self.web.as_mut()?.tabs;
            let id = tabs.get(index)?.id;
            for tab in tabs.iter_mut().filter(|tab| tab.id.window == id.window) {
                tab.active = tab.id == id;
            }
            outbox.push(ToMac::ShowTab(id));
            return Some(Cue::Tap);
        }
        let received_at = self.received_at;
        let video = self.web.as_mut()?.video.as_mut()?;
        let elapsed = position(video, received_at, now);
        let command = if let Some(index) = (0..3).find(|&index| transport(index).contains(x, y)) {
            video.elapsed = elapsed;
            if index == 1 {
                video.playing = !video.playing;
                VideoCommand::Toggle
            } else {
                video.elapsed = (elapsed + JUMPS[index / 2]).max(0.0);
                if video.duration > 0.0 {
                    video.elapsed = video.elapsed.min(video.duration);
                }
                VideoCommand::Seek(video.elapsed)
            }
        } else if let Some(index) =
            (0..SPEEDS.len()).find(|&index| speed_button(index).contains(x, y))
        {
            video.elapsed = elapsed;
            video.speed = SPEEDS[index].0;
            VideoCommand::Speed(video.speed)
        } else if MUTE.contains(x, y) {
            video.muted = !video.muted;
            VideoCommand::Muted(video.muted)
        } else if PICTURE.contains(x, y) {
            VideoCommand::PictureInPicture
        } else if FULLSCREEN.contains(x, y) {
            VideoCommand::Fullscreen
        } else {
            return None;
        };
        let tab = video.tab;
        if matches!(command, VideoCommand::Toggle | VideoCommand::Seek(_) | VideoCommand::Speed(_)) {
            self.received_at = now;
        }
        outbox.push(ToMac::Video { tab, command });
        Some(Cue::Tap)
    }

    pub fn draw(&self, canvas: &mut Canvas, press: Press<'_>, now: f64) {
        canvas.rounded(PLAYER, 8.0, PANEL);
        canvas.rounded(TABS, 8.0, PANEL);
        match self.video() {
            Some(video) => self.draw_video(canvas, video, press, now),
            None => self.draw_empty(canvas),
        }
        self.draw_tabs(canvas, press);
    }

    fn draw_empty(&self, canvas: &mut Canvas) {
        let (title, hint) = match self.web.as_ref().map(|web| web.access) {
            None => ("Looking at Safari", ""),
            Some(WebAccess::Closed) => ("Safari is closed", "Open it on the Mac"),
            Some(WebAccess::Denied) => (
                "Safari access is refused",
                "Mac: Privacy & Security > Automation > cockpit",
            ),
            Some(WebAccess::Unscripted) => (
                "Video control is off",
                "Safari: Developer > Allow JavaScript from Apple Events",
            ),
            Some(WebAccess::Full) => ("No video", "Open a page with a video in Safari"),
        };
        let (x, y) = (PLAYER.x + PLAYER.w / 2.0, PLAYER.y + PLAYER.h / 2.0);
        canvas.text_centered(Face::Title, x, y, TEXT, title);
        canvas.text_centered(Face::Small, x, y + 22.0, MUTED, hint);
    }

    fn draw_video(&self, canvas: &mut Canvas, video: &Video, press: Press<'_>, now: f64) {
        canvas.text_fitted(Face::Small, LEFT, 66.0, WIDTH, MUTED, &video.site);
        for (line, baseline) in wrap(canvas, Face::Title, &video.title, WIDTH).zip([92.0, 117.0]) {
            canvas.text_fitted(Face::Title, LEFT, baseline, WIDTH, TEXT, line);
        }
        let elapsed = position(video, self.received_at, now);
        let held = self.slider.value(VideoSlider::Seek, now);
        draw_progress(canvas, PROGRESS, elapsed, video.duration, held);

        let surface = |area| if press.is_on(area) { PRESSED } else { RAISED };
        for index in 0..3 {
            let area = transport(index);
            canvas.rounded(area, 8.0, surface(area));
        }
        draw_label(canvas, transport(0), Face::Title, "-10 s");
        draw_playback(canvas, transport(1), video.playing);
        draw_label(canvas, transport(2), Face::Title, "+10 s");

        let volume = self.slider.value(VideoSlider::Volume, now).unwrap_or(video.volume);
        let color = if video.muted { MUTED } else { TEAL };
        canvas.rounded(VOLUME, 6.0, RAISED);
        let filled = Rect { w: VOLUME.w * volume.clamp(0.0, 1.0), ..VOLUME };
        canvas.rounded(filled, 6.0, color.alpha(0.55));
        canvas.text(Face::Body, VOLUME.x + 10.0, VOLUME.y + 20.0, TEXT, "Volume");
        let right = VOLUME.x + VOLUME.w - 10.0;
        canvas.text_right(Face::Body, right, VOLUME.y + 20.0, TEXT, &percent(volume));
        canvas.rounded(MUTE, 6.0, if video.muted { RED } else { surface(MUTE) });
        draw_label(canvas, MUTE, Face::Body, if video.muted { "Muted" } else { "Mute" });

        for (index, (speed, label)) in SPEEDS.into_iter().enumerate() {
            let area = speed_button(index);
            let selected = (video.speed - speed).abs() < 0.01;
            canvas.rounded(area, 6.0, if selected { AMBER.alpha(0.3) } else { surface(area) });
            draw_label(canvas, area, Face::Body, label);
        }
        for (area, label) in [(PICTURE, "Picture in picture"), (FULLSCREEN, "Fullscreen")] {
            canvas.rounded(area, 8.0, surface(area));
            draw_label(canvas, area, Face::Body, label);
        }
    }

    fn draw_tabs(&self, canvas: &mut Canvas, press: Press<'_>) {
        let tabs = self.tabs();
        canvas.text(Face::Body, TABS.x + 14.0, TABS.y + 23.0, MUTED, "Tabs");
        let right = TABS.x + TABS.w - 14.0;
        canvas.text_right(Face::Body, right, TABS.y + 23.0, MUTED, &tabs.len().to_string());
        let playing = self.video().filter(|video| video.playing).map(|video| video.tab);
        for (index, tab) in tabs.iter().skip(self.first).take(VISIBLE_ROWS).enumerate() {
            let area = row(index);
            if press.is_on(area) {
                canvas.rounded(area, 6.0, PRESSED);
            } else if tab.active {
                canvas.rounded(area, 6.0, RAISED);
            }
            let title = if tab.title.is_empty() { "Untitled" } else { &tab.title };
            let width = area.w - 16.0;
            canvas.text_fitted(Face::Body, area.x + 8.0, area.y + 18.0, width, TEXT, title);
            let color = if playing == Some(tab.id) { AMBER } else { MUTED };
            canvas.text_fitted(Face::Small, area.x + 8.0, area.y + 33.0, width, color, &tab.site);
        }
        if tabs.len() > VISIBLE_ROWS {
            let (top, height) = (ROWS_TOP, VISIBLE_ROWS as f32 * ROW_HEIGHT - 4.0);
            let total = tabs.len() as f32;
            let offset = height * self.first as f32 / total;
            let bar = Rect::new(right + 10.0, top + offset, 2.0, height * VISIBLE_ROWS as f32 / total);
            canvas.rounded(bar, 1.0, MUTED.alpha(0.6));
        }
    }
}

fn draw_label(canvas: &mut Canvas, area: Rect, face: Face, label: &str) {
    let drop = if face == Face::Title { 7.0 } else { 5.0 };
    canvas.text_centered(face, area.x + area.w / 2.0, area.y + area.h / 2.0 + drop, TEXT, label);
}
