use cockpit_proto::{Audio, AudioDevice, Channel, Media, MediaCommand, ToMac};

use crate::canvas::{Canvas, Rect};
use crate::dashboard::{Cue, Press};
use crate::font::Face;
use crate::format::clock;
use crate::slider::{Slider, SliderTouch};
use crate::system::percent;
use crate::theme::{Palette, RED};

const JUMP: f64 = 10.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Control {
    Seek,
    Level(Channel),
}

#[derive(Clone, Copy)]
enum Transport {
    Send(MediaCommand),
    Jump(f64),
}

const TRANSPORT: [Transport; 7] = [
    Transport::Send(MediaCommand::Shuffle),
    Transport::Send(MediaCommand::Previous),
    Transport::Jump(-JUMP),
    Transport::Send(MediaCommand::Toggle),
    Transport::Jump(JUMP),
    Transport::Send(MediaCommand::Next),
    Transport::Send(MediaCommand::Repeat),
];

#[derive(Default)]
pub struct MediaPage {
    media: Option<Media>,
    received_at: f64,
    audio: Audio,
    has_artwork: bool,
    slider: Slider<Control>,
}

const ESSENTIAL: std::ops::Range<usize> = 1..6;
const GAP: f32 = 4.2;

struct PlayerLayout {
    cover: Option<Rect>,
    left: f32,
    width: f32,
    progress: Rect,
    buttons: Option<(std::ops::Range<usize>, Rect)>,
}

impl PlayerLayout {
    fn new(area: Rect, artwork: bool, buttons: bool) -> Self {
        let side = area.h - 28.0;
        let cover = (artwork && area.w > side + 180.0).then(|| Rect::new(14.0, 14.0, side, side));
        let left = if cover.is_some() { side + 34.0 } else { 14.0 };
        let width = area.w - left - 14.0;
        let bottom = if buttons { 126.0 } else { 40.0 };
        let shown = if width < 340.0 { ESSENTIAL } else { 0..TRANSPORT.len() };
        Self {
            cover,
            left,
            width,
            progress: Rect::new(left, area.h - bottom, width, 6.0),
            buttons: buttons.then(|| (shown, Rect::new(left, area.h - 80.0, width, 60.0))),
        }
    }

    fn transport(&self) -> impl Iterator<Item = (Transport, Rect)> {
        self.buttons.iter().flat_map(|(shown, row)| {
            let count = shown.len() as f32;
            let width = (row.w - GAP * (count - 1.0)) / count;
            shown.clone().enumerate().map(move |(position, index)| {
                let x = row.x + position as f32 * (width + GAP);
                (TRANSPORT[index], Rect { x, w: width, ..*row })
            })
        })
    }
}

fn mute_button(area: Rect) -> Rect {
    Rect::new(area.w - 88.0, 10.0, 78.0, 30.0)
}

fn level_track(area: Rect) -> Rect {
    Rect::new(14.0, area.h - 36.0, area.w - 28.0, 22.0)
}

impl MediaPage {
    pub fn update(&mut self, media: Option<Media>, now: f64) {
        self.has_artwork &= media.is_some();
        self.media = media;
        self.received_at = now;
    }

    pub fn set_audio(&mut self, audio: Audio) {
        self.audio = audio;
    }

    pub fn set_has_artwork(&mut self, has_artwork: bool) {
        self.has_artwork = has_artwork;
    }

    fn device(&self, channel: Channel) -> &AudioDevice {
        match channel {
            Channel::Output => &self.audio.output,
            Channel::Input => &self.audio.input,
        }
    }

    fn position(&self, media: &Media, now: f64) -> f64 {
        let since = if media.playing { now - self.received_at } else { 0.0 };
        (media.elapsed + since * f64::from(media.rate)).clamp(0.0, media.duration.max(0.0))
    }

    pub fn begin_seek(
        &self,
        area: Rect,
        (artwork, buttons): (bool, bool),
        x: f32,
        y: f32,
    ) -> Option<(SliderTouch<Control>, Rect)> {
        self.media.as_ref().filter(|media| media.duration > 0.0)?;
        let progress = PlayerLayout::new(area, artwork, buttons).progress;
        let zone = Rect { y: progress.y - 16.0, h: 38.0, ..progress };
        zone.contains(x, y).then(|| (SliderTouch::new(Control::Seek), progress))
    }

    pub fn begin_level(
        &self,
        area: Rect,
        channel: Channel,
        x: f32,
        y: f32,
    ) -> Option<(SliderTouch<Control>, Rect)> {
        self.device(channel).level?;
        let track = level_track(area);
        track.contains(x, y).then(|| (SliderTouch::new(Control::Level(channel)), track))
    }

    pub fn drag(
        &mut self,
        touch: &mut SliderTouch<Control>,
        track: Rect,
        x: f32,
        now: f64,
        last: bool,
        outbox: &mut Vec<ToMac>,
    ) {
        let due = self.slider.drag(touch, track, x, now, last);
        match touch.control {
            Control::Seek if last => {
                if let Some(media) = &self.media {
                    let seconds = f64::from(touch.value) * media.duration;
                    outbox.push(ToMac::Media(MediaCommand::Seek(seconds)));
                }
            }
            Control::Level(channel) if due => {
                outbox.push(ToMac::SetLevel { channel, level: touch.value });
            }
            _ => {}
        }
    }

    pub fn tap_volume(
        &self,
        area: Rect,
        channel: Channel,
        (x, y): (f32, f32),
        outbox: &mut Vec<ToMac>,
    ) -> Option<Cue> {
        let muted = self.device(channel).muted?;
        mute_button(area).contains(x, y).then(|| {
            outbox.push(ToMac::SetMuted { channel, muted: !muted });
            Cue::Tap
        })
    }

    pub fn tap_player(
        &mut self,
        area: Rect,
        (artwork, buttons): (bool, bool),
        (x, y): (f32, f32),
        now: f64,
        outbox: &mut Vec<ToMac>,
    ) -> Option<Cue> {
        let position = self.position(self.media.as_ref()?, now);
        let media = self.media.as_mut()?;
        let layout = PlayerLayout::new(area, artwork, buttons);
        let (action, _) = layout.transport().find(|(_, area)| area.contains(x, y))?;
        let command = match action {
            Transport::Send(command) => command,
            Transport::Jump(_) if media.duration <= 0.0 => return None,
            Transport::Jump(seconds) => {
                media.elapsed = (position + seconds).clamp(0.0, media.duration);
                self.received_at = now;
                MediaCommand::Seek(media.elapsed)
            }
        };
        if command == MediaCommand::Toggle {
            media.elapsed = position;
            media.playing = !media.playing;
            self.received_at = now;
        }
        outbox.push(ToMac::Media(command));
        Some(Cue::Tap)
    }

    pub fn draw_player(
        &self,
        canvas: &mut Canvas,
        area: Rect,
        (artwork, buttons): (bool, bool),
        press: Press<'_>,
        now: f64,
    ) {
        let Palette { raised, text, muted, .. } = canvas.palette;
        let Some(media) = &self.media else {
            let (x, y) = area.center();
            canvas.text_centered(Face::Title, x, y, text, "Nothing playing");
            let hint = "Play a video or some music on the Mac";
            canvas.text_centered(Face::Body, x, y + 22.0, muted, hint);
            return;
        };
        let layout = PlayerLayout::new(area, artwork, buttons);
        let PlayerLayout { left, width, progress, .. } = layout;
        match layout.cover {
            Some(cover) if self.has_artwork => canvas.artwork(cover),
            Some(cover) => canvas.rounded(cover, 6.0, raised),
            None => {}
        }
        let mut baseline = if progress.y > 60.0 {
            canvas.text_fitted(Face::Body, left, 34.0, width, muted, &media.application);
            62.0
        } else {
            30.0
        };
        let lines = if progress.y >= 120.0 { 2 } else { 1 };
        for line in wrap(canvas, Face::Title, &media.title, width).take(lines) {
            canvas.text_fitted(Face::Title, left, baseline, width, text, line);
            baseline += 25.0;
        }
        if baseline < progress.y {
            canvas.text_fitted(Face::Body, left, baseline - 3.0, width, muted, &media.artist);
        }

        let held = self.slider.value(Control::Seek, now);
        draw_progress(canvas, progress, self.position(media, now), media.duration, held);
        for (action, area) in layout.transport() {
            canvas.button(area, press.is_on(area));
            match action {
                Transport::Send(MediaCommand::Previous) => draw_skip(canvas, area, -1.0),
                Transport::Send(MediaCommand::Next) => draw_skip(canvas, area, 1.0),
                Transport::Send(MediaCommand::Shuffle) => {
                    canvas.label(Face::Small, area, 2.0, text, "Shuffle");
                }
                Transport::Send(MediaCommand::Repeat) => {
                    canvas.label(Face::Small, area, 2.0, text, "Repeat");
                }
                Transport::Send(_) => draw_playback(canvas, area, media.playing),
                Transport::Jump(seconds) => {
                    let color = if media.duration > 0.0 { text } else { muted };
                    canvas.label(Face::Body, area, 2.0, color, &format!("{seconds:+.0} s"));
                }
            }
        }
    }

    pub fn draw_volume(
        &self,
        canvas: &mut Canvas,
        area: Rect,
        (channel, title): (Channel, Option<&str>),
        press: Press<'_>,
        now: f64,
    ) {
        let Palette { raised, pressed, text, muted, secondary, radius, .. } = canvas.palette;
        let device = self.device(channel);
        let default = if channel == Channel::Output { "Sound" } else { "Mic" };
        let label = title.unwrap_or(default);
        let button = mute_button(area);
        let end = canvas.text(Face::Body, 14.0, 30.0, text, label);
        let room = button.x - end - 20.0;
        if room > 20.0 {
            canvas.text_fitted(Face::Small, end + 8.0, 30.0, room, muted, &device.name);
        }
        if let Some(is_muted) = device.muted {
            let color = match (is_muted, press.is_on(button)) {
                (true, _) => RED,
                (_, true) => pressed,
                _ => raised,
            };
            canvas.rounded(button, radius * 0.75, color);
            let label = if is_muted { "Muted" } else { "Mute" };
            canvas.label(Face::Body, button, 4.0, text, label);
        }
        let track = level_track(area);
        let Some(level) = device.level else {
            let note = "macOS cannot change this volume";
            canvas.text_fitted(Face::Small, track.x, track.y + 14.0, track.w, muted, note);
            return;
        };
        let level = self.slider.value(Control::Level(channel), now).unwrap_or(level);
        let color = if device.muted == Some(true) { muted } else { secondary };
        canvas.rounded(track, 6.0, raised);
        canvas.rounded(Rect { w: track.w * level, ..track }, 6.0, color.alpha(0.55));
        let right = track.x + track.w - 8.0;
        canvas.text_right(Face::Body, right, track.y + 16.0, text, &percent(level));
    }
}

pub fn draw_progress(
    canvas: &mut Canvas,
    area: Rect,
    elapsed: f64,
    duration: f64,
    held: Option<f32>,
) {
    if duration <= 0.0 {
        return;
    }
    let Palette { raised, text, muted, accent, .. } = canvas.palette;
    let position = held.unwrap_or((elapsed / duration) as f32).clamp(0.0, 1.0);
    canvas.rounded(area, 3.0, raised);
    canvas.rounded(Rect { w: area.w * position, ..area }, 3.0, accent);
    let knob = area.x + area.w * position;
    canvas.rounded(Rect::new(knob - 6.0, area.y - 3.0, 12.0, 12.0), 6.0, text);
    let shown = clock(f64::from(position) * duration);
    canvas.text(Face::Small, area.x, area.y + 24.0, muted, &shown);
    canvas.text_right(Face::Small, area.x + area.w, area.y + 24.0, muted, &clock(duration));
}

pub fn draw_playback(canvas: &mut Canvas, area: Rect, playing: bool) {
    let (text, (x, y)) = (canvas.palette.text, area.center());
    if playing {
        canvas.rounded(Rect::new(x - 9.0, y - 11.0, 6.0, 22.0), 1.5, text);
        canvas.rounded(Rect::new(x + 3.0, y - 11.0, 6.0, 22.0), 1.5, text);
    } else {
        canvas.triangle([x - 8.0, y - 12.0], [x + 13.0, y], [x - 8.0, y + 12.0], text);
    }
}

fn draw_skip(canvas: &mut Canvas, area: Rect, direction: f32) {
    let (text, (x, y)) = (canvas.palette.text, area.center());
    for shift in [-11.0, 1.0] {
        let base = x + shift * direction;
        let tip = base + 12.0 * direction;
        canvas.triangle([base, y - 9.0], [tip, y], [base, y + 9.0], text);
    }
    let bar = x + 14.0 * direction;
    canvas.rounded(Rect::new(bar - 1.5, y - 9.0, 3.0, 18.0), 1.0, text);
}

pub fn wrap<'a>(
    canvas: &Canvas,
    face: Face,
    text: &'a str,
    width: f32,
) -> impl Iterator<Item = &'a str> + use<'a> {
    let split = if canvas.fonts.width(face, text) <= width {
        None
    } else {
        text.char_indices()
            .filter(|&(_, character)| character == ' ')
            .map(|(index, _)| index)
            .take_while(|&index| canvas.fonts.width(face, &text[..index]) <= width)
            .last()
    };
    let (first, second) = split.map_or((text, None), |at| (&text[..at], Some(&text[at + 1..])));
    std::iter::once(first).chain(second)
}
