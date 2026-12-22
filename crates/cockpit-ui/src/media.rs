use cockpit_proto::{Audio, AudioDevice, Channel, Media, MediaCommand, ToMac};

use crate::canvas::{Canvas, Rect};
use crate::dashboard::{Cue, Press};
use crate::font::Face;
use crate::format::clock;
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
const SEND_INTERVAL: f64 = 0.08;
const HOLD: f64 = 1.2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Control {
    Seek,
    Level(Channel),
}

pub struct SliderTouch {
    control: Control,
    value: f32,
    sent_at: f64,
}

struct Held {
    control: Control,
    value: f32,
    until: f64,
}

#[derive(Default)]
pub struct MediaPage {
    media: Option<Media>,
    received_at: f64,
    audio: Audio,
    has_artwork: bool,
    held: Option<Held>,
}

fn transport(index: usize) -> Rect {
    Rect::new(LEFT + index as f32 * 84.0, BUTTONS_Y, 76.0, 60.0)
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

    fn held(&self, control: Control, now: f64) -> Option<f32> {
        self.held
            .as_ref()
            .filter(|held| held.control == control && held.until > now)
            .map(|held| held.value)
    }

    pub fn begin(&self, x: f32, y: f32) -> Option<SliderTouch> {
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
        Some(SliderTouch { control, value: 0.0, sent_at: 0.0 })
    }

    pub fn drag(
        &mut self,
        touch: &mut SliderTouch,
        x: f32,
        now: f64,
        last: bool,
        outbox: &mut Vec<ToMac>,
    ) {
        let area = track(touch.control);
        touch.value = ((x - area.x) / area.w).clamp(0.0, 1.0);
        self.held = Some(Held { control: touch.control, value: touch.value, until: now + HOLD });
        match touch.control {
            Control::Seek if last => {
                if let Some(media) = &self.media {
                    let seconds = f64::from(touch.value) * media.duration;
                    outbox.push(ToMac::Media(MediaCommand::Seek(seconds)));
                }
            }
            Control::Level(channel) if last || now - touch.sent_at >= SEND_INTERVAL => {
                touch.sent_at = now;
                outbox.push(ToMac::SetLevel { channel, level: touch.value });
            }
            _ => {}
        }
    }

    pub fn tap(&mut self, x: f32, y: f32, outbox: &mut Vec<ToMac>) -> Option<Cue> {
        for channel in [Channel::Output, Channel::Input] {
            if let Some(muted) = self.device(channel).muted
                && mute_button(channel).contains(x, y)
            {
                outbox.push(ToMac::SetMuted { channel, muted: !muted });
                return Some(Cue::Tap);
            }
        }
        let media = self.media.as_mut()?;
        let index = (0..3).find(|&index| transport(index).contains(x, y))?;
        let command = [MediaCommand::Previous, MediaCommand::Toggle, MediaCommand::Next][index];
        if command == MediaCommand::Toggle {
            media.playing = !media.playing;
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

        if media.duration > 0.0 {
            let since = if media.playing { now - self.received_at } else { 0.0 };
            let elapsed = (media.elapsed + since * f64::from(media.rate)).min(media.duration);
            let held = self.held(Control::Seek, now);
            let position = held.unwrap_or((elapsed / media.duration) as f32).clamp(0.0, 1.0);
            canvas.rounded(PROGRESS, 3.0, RAISED);
            canvas.rounded(Rect { w: PROGRESS.w * position, ..PROGRESS }, 3.0, AMBER);
            let knob = PROGRESS.x + PROGRESS.w * position;
            canvas.rounded(Rect::new(knob - 6.0, PROGRESS.y - 3.0, 12.0, 12.0), 6.0, TEXT);
            let shown = clock(f64::from(position) * media.duration);
            canvas.text(Face::Small, LEFT, PROGRESS.y + 24.0, MUTED, &shown);
            let total = clock(media.duration);
            canvas.text_right(Face::Small, LEFT + WIDTH, PROGRESS.y + 24.0, MUTED, &total);
        }
        for index in 0..3 {
            let area = transport(index);
            canvas.rounded(area, 8.0, if press.is_on(area) { PRESSED } else { RAISED });
        }
        draw_skip(canvas, transport(0), -1.0);
        draw_skip(canvas, transport(2), 1.0);
        let area = transport(1);
        let (x, y) = (area.x + area.w / 2.0, area.y + area.h / 2.0);
        if media.playing {
            canvas.rounded(Rect::new(x - 9.0, y - 11.0, 6.0, 22.0), 1.5, TEXT);
            canvas.rounded(Rect::new(x + 3.0, y - 11.0, 6.0, 22.0), 1.5, TEXT);
        } else {
            canvas.triangle([x - 8.0, y - 12.0], [x + 13.0, y], [x - 8.0, y + 12.0], TEXT);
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
        let level = self.held(Control::Level(channel), now).unwrap_or(level);
        let color = if device.muted == Some(true) { MUTED } else { TEAL };
        canvas.rounded(track, 6.0, RAISED);
        canvas.rounded(Rect { w: track.w * level, ..track }, 6.0, color.alpha(0.55));
        let right = track.x + track.w - 8.0;
        canvas.text_right(Face::Body, right, track.y + 16.0, TEXT, &percent(level));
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

fn wrap<'a>(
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
