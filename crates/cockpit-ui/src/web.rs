use cockpit_proto::{Tab, TabId, ToMac, Video, VideoCommand, Web, WebAccess};

use crate::canvas::{Canvas, Rect};
use crate::dashboard::{Cue, Press};
use crate::font::Face;
use crate::media::{draw_playback, draw_progress, wrap};
use crate::slider::{Slider, SliderTouch};
use crate::system::percent;
use crate::theme::{Palette, RED};

const SPEEDS: [(f32, &str); 6] =
    [(0.5, "0.5x"), (1.0, "1x"), (1.25, "1.25x"), (1.5, "1.5x"), (1.75, "1.75x"), (2.0, "2x")];
const JUMPS: [f64; 2] = [-10.0, 10.0];
const ROWS_TOP: f32 = 38.0;
const ROW_HEIGHT: f32 = 45.0;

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

struct VideoLayout {
    width: f32,
    lines: usize,
    progress: Rect,
    transport: Rect,
    volume: Rect,
    mute: Rect,
    speeds: Option<Rect>,
    windows: Option<Rect>,
}

fn slice(row: Rect, index: usize, count: usize, gap: f32) -> Rect {
    let width = (row.w - gap * (count - 1) as f32) / count as f32;
    Rect { x: row.x + index as f32 * (width + gap), w: width, ..row }
}

impl VideoLayout {
    fn new(area: Rect, (speeds, windows): (bool, bool)) -> Self {
        let width = area.w - 28.0;
        let limit = area.h - 10.0;
        let lines = if area.h >= 260.0 { 2 } else { 1 };
        let mut y = if lines == 2 { 102.0 } else { 70.0 };
        let mut row = |before: f32, height: f32| {
            y += before;
            let row = Rect::new(14.0, y, width, height);
            y += height;
            row
        };
        let progress = row(0.0, 6.0);
        let transport = row(36.0, 62.0);
        let level = row(14.0, 30.0);
        let fits = |row: &Rect| row.y + row.h <= limit;
        let speeds = speeds.then(|| row(12.0, 32.0)).filter(fits);
        let windows = windows.then(|| row(10.0, 42.0)).filter(fits);
        let mute = Rect { x: level.x + width - 90.0, w: 90.0, ..level };
        let volume = Rect { w: width - 98.0, ..level };
        Self { width, lines, progress, transport, volume, mute, speeds, windows }
    }

    fn transport(&self, index: usize) -> Rect {
        slice(self.transport, index, 3, 6.0)
    }

    fn speed(&self, index: usize) -> Option<Rect> {
        self.speeds.map(|row| slice(row, index, SPEEDS.len(), 4.8))
    }

    fn window(&self, index: usize) -> Option<Rect> {
        self.windows.map(|row| slice(row, index, 2, 8.0))
    }
}

fn row(area: Rect, index: usize) -> Rect {
    Rect::new(6.0, ROWS_TOP + index as f32 * ROW_HEIGHT, area.w - 12.0, ROW_HEIGHT - 4.0)
}

fn visible_rows(area: Rect) -> usize {
    ((area.h - ROWS_TOP - 2.0) / ROW_HEIGHT).max(0.0) as usize
}

fn position(video: &Video, received_at: f64, now: f64) -> f64 {
    let since = if video.playing { (now - received_at).max(0.0) } else { 0.0 };
    let elapsed = video.elapsed + since * f64::from(video.speed);
    if video.duration > 0.0 { elapsed.clamp(0.0, video.duration) } else { elapsed.max(0.0) }
}

impl WebPage {
    pub fn update(&mut self, web: Web, now: f64) {
        self.first = self.first.min(web.tabs.len().saturating_sub(1));
        self.web = Some(web);
        self.received_at = now;
    }

    fn video(&self) -> Option<&Video> {
        self.web.as_ref()?.video.as_ref()
    }

    fn tabs(&self) -> &[Tab] {
        self.web.as_ref().map_or(&[], |web| &web.tabs)
    }

    pub fn begin(
        &self,
        area: Rect,
        options: (bool, bool),
        x: f32,
        y: f32,
    ) -> Option<(TabId, SliderTouch<VideoSlider>, Rect)> {
        let video = self.video()?;
        let VideoLayout { progress, volume, .. } = VideoLayout::new(area, options);
        let zone = Rect { y: progress.y - 16.0, h: 36.0, ..progress };
        let (control, track) = if video.duration > 0.0 && zone.contains(x, y) {
            (VideoSlider::Seek, progress)
        } else if volume.contains(x, y) {
            (VideoSlider::Volume, volume)
        } else {
            return None;
        };
        Some((video.tab, SliderTouch::new(control), track))
    }

    pub fn drag(
        &mut self,
        tab: TabId,
        (touch, track): (&mut SliderTouch<VideoSlider>, Rect),
        x: f32,
        now: f64,
        last: bool,
        outbox: &mut Vec<ToMac>,
    ) {
        let due = self.slider.drag(touch, track, x, now, last);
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

    pub fn begin_scroll(&self, y: f32) -> TabScroll {
        TabScroll { y, first: self.first }
    }

    pub fn scroll(&mut self, area: Rect, scroll: &TabScroll, y: f32) {
        let last = self.tabs().len().saturating_sub(visible_rows(area));
        let first = scroll.first as f32 + ((scroll.y - y) / ROW_HEIGHT).round();
        self.first = (first.max(0.0) as usize).min(last);
    }

    pub fn tap_tab(
        &mut self,
        area: Rect,
        (x, y): (f32, f32),
        outbox: &mut Vec<ToMac>,
    ) -> Option<Cue> {
        let index = (0..visible_rows(area)).find(|&index| row(area, index).contains(x, y))?;
        let index = self.first + index;
        let tabs = &mut self.web.as_mut()?.tabs;
        let id = tabs.get(index)?.id;
        for tab in tabs.iter_mut().filter(|tab| tab.id.window == id.window) {
            tab.active = tab.id == id;
        }
        outbox.push(ToMac::ShowTab(id));
        Some(Cue::Tap)
    }

    pub fn tap_video(
        &mut self,
        area: Rect,
        options: (bool, bool),
        (x, y): (f32, f32),
        now: f64,
        outbox: &mut Vec<ToMac>,
    ) -> Option<Cue> {
        let layout = VideoLayout::new(area, options);
        let hit = |area: Option<Rect>| area.is_some_and(|area| area.contains(x, y));
        let received_at = self.received_at;
        let video = self.web.as_mut()?.video.as_mut()?;
        let elapsed = position(video, received_at, now);
        let command = if let Some(index) = (0..3).find(|&index| layout.transport(index).contains(x, y)) {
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
            (0..SPEEDS.len()).find(|&index| hit(layout.speed(index)))
        {
            video.elapsed = elapsed;
            video.speed = SPEEDS[index].0;
            VideoCommand::Speed(video.speed)
        } else if layout.mute.contains(x, y) {
            video.muted = !video.muted;
            VideoCommand::Muted(video.muted)
        } else if hit(layout.window(0)) {
            VideoCommand::PictureInPicture
        } else if hit(layout.window(1)) {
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

    fn draw_empty(&self, canvas: &mut Canvas, area: Rect) {
        let Palette { text, muted, .. } = canvas.palette;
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
        let (x, y) = area.center();
        canvas.text_centered(Face::Title, x, y, text, title);
        canvas.text_centered(Face::Small, x, y + 22.0, muted, hint);
    }

    pub fn draw_video(
        &self,
        canvas: &mut Canvas,
        area: Rect,
        options: (bool, bool),
        press: Press<'_>,
        now: f64,
    ) {
        let Some(video) = self.video() else { return self.draw_empty(canvas, area) };
        let Palette { raised, pressed, text, muted, accent, secondary, radius, .. } =
            canvas.palette;
        let layout = VideoLayout::new(area, options);
        let VideoLayout { width, volume, mute, .. } = layout;
        canvas.text_fitted(Face::Small, 14.0, 24.0, width, muted, &video.site);
        let titles = wrap(canvas, Face::Title, &video.title, width).take(layout.lines);
        for (line, baseline) in titles.zip([50.0, 75.0]) {
            canvas.text_fitted(Face::Title, 14.0, baseline, width, text, line);
        }
        let elapsed = position(video, self.received_at, now);
        let held = self.slider.value(VideoSlider::Seek, now);
        draw_progress(canvas, layout.progress, elapsed, video.duration, held);

        for index in 0..3 {
            let area = layout.transport(index);
            canvas.button(area, press.is_on(area));
        }
        canvas.label(Face::Title, layout.transport(0), 4.0, text, "-10 s");
        draw_playback(canvas, layout.transport(1), video.playing);
        canvas.label(Face::Title, layout.transport(2), 4.0, text, "+10 s");

        let level = self.slider.value(VideoSlider::Volume, now).unwrap_or(video.volume);
        let color = if video.muted { muted } else { secondary };
        canvas.rounded(volume, 6.0, raised);
        let filled = Rect { w: volume.w * level.clamp(0.0, 1.0), ..volume };
        canvas.rounded(filled, 6.0, color.alpha(0.55));
        canvas.text(Face::Body, volume.x + 10.0, volume.y + 20.0, text, "Volume");
        let right = volume.x + volume.w - 10.0;
        canvas.text_right(Face::Body, right, volume.y + 20.0, text, &percent(level));
        let surface = if press.is_on(mute) { pressed } else { raised };
        canvas.rounded(mute, radius * 0.75, if video.muted { RED } else { surface });
        canvas.label(Face::Body, mute, 4.0, text, if video.muted { "Muted" } else { "Mute" });

        for (index, (speed, label)) in SPEEDS.into_iter().enumerate() {
            let Some(area) = layout.speed(index) else { break };
            if (video.speed - speed).abs() < 0.01 {
                canvas.rounded(area, radius * 0.75, accent.alpha(0.3));
            } else {
                canvas.button(area, press.is_on(area));
            }
            canvas.label(Face::Body, area, 2.0, text, label);
        }
        for (index, label) in ["Picture in picture", "Fullscreen"].into_iter().enumerate() {
            let Some(area) = layout.window(index) else { break };
            canvas.button(area, press.is_on(area));
            canvas.label(Face::Body, area, 6.0, text, label);
        }
    }

    pub fn draw_tabs(&self, canvas: &mut Canvas, area: Rect, press: Press<'_>) {
        let Palette { raised, pressed, text, muted, accent, radius, .. } = canvas.palette;
        let tabs = self.tabs();
        canvas.text(Face::Body, 14.0, 23.0, muted, "Tabs");
        let right = area.w - 14.0;
        canvas.text_right(Face::Body, right, 23.0, muted, &tabs.len().to_string());
        let playing = self.video().filter(|video| video.playing).map(|video| video.tab);
        let visible = visible_rows(area);
        for (index, tab) in tabs.iter().skip(self.first).take(visible).enumerate() {
            let line = row(area, index);
            if press.is_on(line) {
                canvas.rounded(line, radius * 0.75, pressed);
            } else if tab.active {
                canvas.rounded(line, radius * 0.75, raised);
            }
            let title = if tab.title.is_empty() { "Untitled" } else { &tab.title };
            let width = line.w - 16.0;
            canvas.text_fitted(Face::Body, line.x + 8.0, line.y + 18.0, width, text, title);
            let color = if playing == Some(tab.id) { accent } else { muted };
            canvas.text_fitted(Face::Small, line.x + 8.0, line.y + 33.0, width, color, &tab.site);
        }
        if visible > 0 && tabs.len() > visible {
            let height = visible as f32 * ROW_HEIGHT - 4.0;
            let total = tabs.len() as f32;
            let offset = height * self.first as f32 / total;
            let length = height * visible as f32 / total;
            let bar = Rect::new(right + 10.0, ROWS_TOP + offset, 2.0, length);
            canvas.rounded(bar, 1.0, muted.alpha(0.6));
        }
    }
}
