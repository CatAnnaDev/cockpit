use cockpit_proto::{Audio, AudioDevice, Channel, Media, MediaCommand, ToMac};

use crate::canvas::{Canvas, Rect};
use crate::dashboard::{Cue, Press};
use crate::font::Face;
use crate::format::clock;
use crate::slider::{Slider, SliderTouch};
use crate::system::percent;
use crate::theme::{AMBER, MUTED, PANEL, PRESSED, RAISED, RED, TEAL, TEXT};

const PLAYER: Rect = Rect::new(14.0, 42.0, 708.0, 260.0);
const COVER: Rect = Rect::new(28.0, 56.0, 232.0, 232.0);
const LEFT: f32 = 280.0;
const WIDTH: f32 = 428.0;
const PROGRESS: Rect = Rect::new(LEFT, 176.0, WIDTH, 6.0);
const BUTTONS_Y: f32 = 222.0;
const MIXER_Y: f32 = 310.0;
const MIXER_HEIGHT: f32 = 90.0;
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

fn transport(index: usize) -> Rect {
    Rect::new(LEFT + index as f32 * 61.7, BUTTONS_Y, 57.5, 60.0)
}

fn mixer(channel: Channel) -> Rect {
    let x = match channel {
        Channel::Output => 14.0,
        Channel::Input => 372.0,
    };
    Rect::new(x, MIXER_Y, 350.0, MIXER_HEIGHT)
}

fn mute_button(channel: Channel) -> Rect {
    let area = mixer(channel);
    Rect::new(area.x + area.w - 88.0, area.y + 10.0, 78.0, 30.0)
}

fn level_track(channel: Channel) -> Rect {
    let area = mixer(channel);
    Rect::new(area.x + 14.0, area.y + 54.0, area.w - 28.0, 22.0)
}

fn track(control: Control) -> Rect {
    match control {
        Control::Seek => PROGRESS,
        Control::Level(channel) => level_track(channel),
    }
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

    pub fn begin(&self, x: f32, y: f32) -> Option<SliderTouch<Control>> {
        let seekable = self.media.as_ref().is_some_and(|media| media.duration > 0.0);
        let on_progress = Rect::new(LEFT, PROGRESS.y - 16.0, WIDTH, 38.0).contains(x, y);
        let control = if seekable && on_progress {
            Control::Seek
        } else {
            let channel = [Channel::Output, Channel::Input].into_iter().find(|&channel| {
                self.device(channel).level.is_some() && level_track(channel).contains(x, y)
            })?;
            Control::Level(channel)
        };
        Some(SliderTouch::new(control))
    }

    pub fn drag(
        &mut self,
        touch: &mut SliderTouch<Control>,
        x: f32,
        now: f64,
        last: bool,
        outbox: &mut Vec<ToMac>,
    ) {
        let due = self.slider.drag(touch, track(touch.control), x, now, last);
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

    pub fn tap(&mut self, x: f32, y: f32, now: f64, outbox: &mut Vec<ToMac>) -> Option<Cue> {
        for channel in [Channel::Output, Channel::Input] {
            if let Some(muted) = self.device(channel).muted
                && mute_button(channel).contains(x, y)
            {
                outbox.push(ToMac::SetMuted { channel, muted: !muted });
                return Some(Cue::Tap);
            }
        }
        let position = self.position(self.media.as_ref()?, now);
        let media = self.media.as_mut()?;
        let index = (0..TRANSPORT.len()).find(|&index| transport(index).contains(x, y))?;
        let command = match TRANSPORT[index] {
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

    pub fn draw(&self, canvas: &mut Canvas, press: Press<'_>, now: f64) {
        canvas.rounded(PLAYER, 8.0, PANEL);
        match &self.media {
            Some(media) => self.draw_player(canvas, media, press, now),
            None => {
                let (x, y) = (PLAYER.x + PLAYER.w / 2.0, PLAYER.y + PLAYER.h / 2.0);
                canvas.text_centered(Face::Title, x, y, TEXT, "Nothing playing");
                let hint = "Play a video or some music on the Mac";
                canvas.text_centered(Face::Body, x, y + 22.0, MUTED, hint);
            }
        }
        self.draw_mixer(canvas, Channel::Output, "Sound", press, now);
        self.draw_mixer(canvas, Channel::Input, "Mic", press, now);
    }

    fn draw_player(&self, canvas: &mut Canvas, media: &Media, press: Press<'_>, now: f64) {
        if self.has_artwork {
            canvas.artwork(COVER);
        } else {
            canvas.rounded(COVER, 6.0, RAISED);
        }
        canvas.text_fitted(Face::Body, LEFT, 76.0, WIDTH, MUTED, &media.application);
        let mut baseline = 104.0;
        for line in wrap(canvas, Face::Title, &media.title, WIDTH) {
            canvas.text_fitted(Face::Title, LEFT, baseline, WIDTH, TEXT, line);
            baseline += 25.0;
        }
        canvas.text_fitted(Face::Body, LEFT, baseline - 3.0, WIDTH, MUTED, &media.artist);

        let held = self.slider.value(Control::Seek, now);
        draw_progress(canvas, PROGRESS, self.position(media, now), media.duration, held);
        for (index, action) in TRANSPORT.into_iter().enumerate() {
            let area = transport(index);
            canvas.rounded(area, 8.0, if press.is_on(area) { PRESSED } else { RAISED });
            let (x, y) = (area.x + area.w / 2.0, area.y + area.h / 2.0 + 5.0);
            match action {
                Transport::Send(MediaCommand::Previous) => draw_skip(canvas, area, -1.0),
                Transport::Send(MediaCommand::Next) => draw_skip(canvas, area, 1.0),
                Transport::Send(MediaCommand::Shuffle) => {
                    canvas.text_centered(Face::Small, x, y, TEXT, "Shuffle");
                }
                Transport::Send(MediaCommand::Repeat) => {
                    canvas.text_centered(Face::Small, x, y, TEXT, "Repeat");
                }
                Transport::Send(_) => draw_playback(canvas, area, media.playing),
                Transport::Jump(seconds) => {
                    let color = if media.duration > 0.0 { TEXT } else { MUTED };
                    canvas.text_centered(Face::Body, x, y, color, &format!("{seconds:+.0} s"));
                }
            }
        }
    }

    fn draw_mixer(
        &self,
        canvas: &mut Canvas,
        channel: Channel,
        label: &str,
        press: Press<'_>,
        now: f64,
    ) {
        let area = mixer(channel);
        let device = self.device(channel);
        canvas.rounded(area, 8.0, PANEL);
        let end = canvas.text(Face::Body, area.x + 14.0, area.y + 30.0, TEXT, label);
        let room = mute_button(channel).x - end - 20.0;
        canvas.text_fitted(Face::Small, end + 8.0, area.y + 30.0, room, MUTED, &device.name);
        if let Some(muted) = device.muted {
            let button = mute_button(channel);
            let color = match (muted, press.is_on(button)) {
                (true, _) => RED,
                (_, true) => PRESSED,
                _ => RAISED,
            };
            canvas.rounded(button, 6.0, color);
            let x = button.x + button.w / 2.0;
            canvas.text_centered(Face::Body, x, button.y + 20.0, TEXT, if muted { "Muted" } else { "Mute" });
        }
        let track = level_track(channel);
        let Some(level) = device.level else {
            let note = "macOS cannot change this volume";
            canvas.text(Face::Small, track.x, track.y + 14.0, MUTED, note);
            return;
        };
        let level = self.slider.value(Control::Level(channel), now).unwrap_or(level);
        let color = if device.muted == Some(true) { MUTED } else { TEAL };
        canvas.rounded(track, 6.0, RAISED);
        canvas.rounded(Rect { w: track.w * level, ..track }, 6.0, color.alpha(0.55));
        let right = track.x + track.w - 8.0;
        canvas.text_right(Face::Body, right, track.y + 16.0, TEXT, &percent(level));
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
    let position = held.unwrap_or((elapsed / duration) as f32).clamp(0.0, 1.0);
    canvas.rounded(area, 3.0, RAISED);
    canvas.rounded(Rect { w: area.w * position, ..area }, 3.0, AMBER);
    let knob = area.x + area.w * position;
    canvas.rounded(Rect::new(knob - 6.0, area.y - 3.0, 12.0, 12.0), 6.0, TEXT);
    let shown = clock(f64::from(position) * duration);
    canvas.text(Face::Small, area.x, area.y + 24.0, MUTED, &shown);
    canvas.text_right(Face::Small, area.x + area.w, area.y + 24.0, MUTED, &clock(duration));
}

pub fn draw_playback(canvas: &mut Canvas, area: Rect, playing: bool) {
    let (x, y) = (area.x + area.w / 2.0, area.y + area.h / 2.0);
    if playing {
        canvas.rounded(Rect::new(x - 9.0, y - 11.0, 6.0, 22.0), 1.5, TEXT);
        canvas.rounded(Rect::new(x + 3.0, y - 11.0, 6.0, 22.0), 1.5, TEXT);
    } else {
        canvas.triangle([x - 8.0, y - 12.0], [x + 13.0, y], [x - 8.0, y + 12.0], TEXT);
    }
}

fn draw_skip(canvas: &mut Canvas, area: Rect, direction: f32) {
    let (x, y) = (area.x + area.w / 2.0, area.y + area.h / 2.0);
    for shift in [-11.0, 1.0] {
        let base = x + shift * direction;
        let tip = base + 12.0 * direction;
        canvas.triangle([base, y - 9.0], [tip, y], [base, y + 9.0], TEXT);
    }
    let bar = x + 14.0 * direction;
    canvas.rounded(Rect::new(bar - 1.5, y - 9.0, 3.0, 18.0), 1.0, TEXT);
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
