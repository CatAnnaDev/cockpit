use cockpit_proto::{Artwork, Process, TabId, ToMac, ToPhone};

use crate::canvas::{Canvas, Rect};
use crate::font::Face;
use crate::home::{self, HomePage};
use crate::lamps::{LampBoard, LampTouch};
use crate::macros::MacroPage;
use crate::media::{Control, MediaPage};
use crate::slider::SliderTouch;
use crate::system::{self, SystemPage};
use crate::theme::{AMBER, MUTED, RAISED, TEXT};
use crate::web::{TabScroll, VideoSlider, WebPage};
use crate::{HEIGHT, WIDTH};

const SYSTEM: usize = 0;
const MEDIA: usize = 1;
const WEB: usize = 2;
const MACROS: usize = 3;
const HOME: usize = 4;
const PAGES: usize = 5;
const SWIPE_THRESHOLD: f32 = 12.0;
const FLICK_SPEED: f32 = 350.0;
const LIGHT_PRESS: f32 = 0.3;
const HARD_PRESS: f32 = 0.85;
const NOTICE_SECONDS: f64 = 3.5;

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

#[derive(Default)]
enum Gesture {
    #[default]
    Idle,
    Pending {
        x: f32,
        y: f32,
        process: Option<Process>,
        depth: f32,
    },
    Swipe {
        start: f32,
        origin: f32,
        last: (f32, f64),
        speed: f32,
    },
    Lamp(LampTouch),
    Slider(SliderTouch<Control>),
    Video(TabId, SliderTouch<VideoSlider>),
    Tabs(TabScroll),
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
    system: SystemPage,
    media: MediaPage,
    web: WebPage,
    watching_web: bool,
    macros: MacroPage,
    home: HomePage,
    lamps: LampBoard,
    pager: Pager,
    gesture: Gesture,
    notice: Option<Notice>,
    artwork: Option<Artwork>,
    drawn_at: f64,
    outbox: Vec<ToMac>,
}

impl Dashboard {
    pub fn disconnect(&mut self) {
        let system = SystemPage::disconnected(self.system.dismissed());
        let pager = std::mem::take(&mut self.pager);
        let home = std::mem::take(&mut self.home);
        *self = Self { system, pager, home, drawn_at: self.drawn_at, ..Self::default() };
    }

    pub fn show_page(&mut self, page: usize) {
        let page = page.min(PAGES - 1);
        self.pager = Pager { page, position: page as f32 };
        self.watch_web();
    }

    fn watch_web(&mut self) {
        let wanted = self.connected && self.pager.page == WEB;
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
            ToPhone::Stats(stats) => self.system.push_stats(stats, now),
            ToPhone::Thermals(thermals) => self.system.set_thermals(thermals),
            ToPhone::Processes(processes) => self.system.set_processes(processes),
            ToPhone::Build(build) => {
                let project = build.project.clone();
                let cue = self.system.update_build(build, now)?;
                if self.pager.page != SYSTEM {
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

    fn begin(&self, x: f32, y: f32, now: f64) -> Gesture {
        let lamp = match self.pager.page {
            SYSTEM => self.lamps.begin(system::LAMPS, x, y),
            HOME => self.lamps.begin(home::LAMPS, x, y),
            _ => None,
        };
        if let Some(lamp) = lamp {
            return Gesture::Lamp(lamp);
        }
        if self.pager.page == MEDIA
            && let Some(slider) = self.media.begin(x, y)
        {
            return Gesture::Slider(slider);
        }
        if self.pager.page == WEB
            && let Some((tab, slider)) = self.web.begin(x, y)
        {
            return Gesture::Video(tab, slider);
        }
        let process = (self.pager.page == SYSTEM)
            .then(|| self.system.process_at(x, y, now).cloned())
            .flatten();
        Gesture::Pending { x, y, process, depth: 0.0 }
    }

    fn moved(&mut self, touch: Touch, now: f64) -> Option<Cue> {
        match &mut self.gesture {
            Gesture::Pending { x, y, process, depth } => {
                if (touch.x - *x).abs() > SWIPE_THRESHOLD {
                    self.gesture = Gesture::Swipe {
                        start: touch.x,
                        origin: self.pager.position,
                        last: (touch.x, now),
                        speed: 0.0,
                    };
                    return None;
                }
                if self.pager.page == WEB
                    && (touch.y - *y).abs() > SWIPE_THRESHOLD
                    && let Some(scroll) = self.web.begin_scroll(*x, *y)
                {
                    self.gesture = Gesture::Tabs(scroll);
                    return None;
                }
                let held = process.as_ref()?;
                *depth = ((touch.force - LIGHT_PRESS) / (HARD_PRESS - LIGHT_PRESS)).clamp(0.0, 1.0);
                if *depth < 1.0 {
                    return None;
                }
                let (pid, started_us) = (held.pid, held.started_us);
                self.outbox.push(ToMac::Kill { pid, started_us, force: true });
                self.gesture = Gesture::Idle;
                Some(Cue::Heavy)
            }
            Gesture::Swipe { start, origin, last, speed } => {
                let elapsed = (now - last.1).max(1e-3) as f32;
                *speed = (touch.x - last.0) / elapsed;
                *last = (touch.x, now);
                let position = *origin - (touch.x - *start) / WIDTH;
                self.pager.position = position.clamp(-0.15, PAGES as f32 - 0.85);
                None
            }
            Gesture::Lamp(lamp) => {
                self.lamps.drag(lamp, touch.x, now, false, &mut self.outbox);
                None
            }
            Gesture::Slider(slider) => {
                self.media.drag(slider, touch.x, now, false, &mut self.outbox);
                None
            }
            Gesture::Video(tab, slider) => {
                self.web.drag(*tab, slider, touch.x, now, false, &mut self.outbox);
                None
            }
            Gesture::Tabs(scroll) => {
                self.web.scroll(scroll, touch.y);
                None
            }
            Gesture::Idle => None,
        }
    }

    fn ended(&mut self, touch: Touch, now: f64) -> Option<Cue> {
        match std::mem::take(&mut self.gesture) {
            Gesture::Pending { x, y, .. } => self.tap(x, y, now),
            Gesture::Swipe { last, speed, .. } => {
                self.settle(if now - last.1 < 0.1 { speed } else { 0.0 });
                None
            }
            Gesture::Lamp(lamp) => {
                self.lamps.finish(lamp, touch.x, now, &mut self.outbox).then_some(Cue::Tap)
            }
            Gesture::Slider(mut slider) => {
                self.media.drag(&mut slider, touch.x, now, true, &mut self.outbox);
                Some(Cue::Tap)
            }
            Gesture::Video(tab, mut slider) => {
                self.web.drag(tab, &mut slider, touch.x, now, true, &mut self.outbox);
                Some(Cue::Tap)
            }
            Gesture::Tabs(_) | Gesture::Idle => None,
        }
    }

    fn settle(&mut self, speed: f32) {
        let position = self.pager.position;
        let target = if speed.abs() > FLICK_SPEED {
            if speed < 0.0 { position.ceil() } else { position.floor() }
        } else {
            position.round()
        };
        self.pager.page = target.clamp(0.0, (PAGES - 1) as f32) as usize;
        self.watch_web();
    }

    fn tap(&mut self, x: f32, y: f32, now: f64) -> Option<Cue> {
        match self.pager.page {
            SYSTEM => self.system.tap(x, y, now, &mut self.outbox),
            MEDIA => self.media.tap(x, y, now, &mut self.outbox),
            WEB => self.web.tap(x, y, now, &mut self.outbox),
            MACROS => self.macros.tap(x, y, &mut self.outbox),
            _ => self.home.tap(x, y, &mut self.lamps, now, &mut self.outbox),
        }
    }

    pub fn draw(&mut self, canvas: &mut Canvas, now: f64) {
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
        let press = match &self.gesture {
            Gesture::Pending { x, y, process, depth } => Press {
                point: Some((*x, *y)),
                process: process.as_ref().map(|process| (process, *depth)).filter(|p| p.1 > 0.0),
            },
            _ => Press::default(),
        };
        for page in 0..PAGES {
            let offset = page as f32 - self.pager.position;
            if offset.abs() >= 1.0 {
                continue;
            }
            canvas.origin_x = offset * WIDTH;
            match page {
                SYSTEM => self.system.draw(canvas, &self.lamps, press, now),
                MEDIA => self.media.draw(canvas, press, now),
                WEB => self.web.draw(canvas, press, now),
                MACROS => self.macros.draw(canvas, press),
                _ => self.home.draw(canvas, &self.lamps, press),
            }
        }
        canvas.origin_x = 0.0;
        self.system.draw_header(canvas);
        self.draw_dots(canvas);
        self.draw_notice(canvas, now);
    }

    fn draw_dots(&self, canvas: &mut Canvas) {
        let left = WIDTH / 2.0 - (PAGES - 1) as f32 * 7.0;
        for page in 0..PAGES {
            let nearness = 1.0 - (page as f32 - self.pager.position).abs().min(1.0);
            let width = 4.0 + 8.0 * nearness;
            let x = left + page as f32 * 14.0;
            let area = Rect::new(x - width / 2.0, HEIGHT - 9.0, width, 4.0);
            canvas.rounded(area, 2.0, if nearness > 0.5 { AMBER } else { MUTED.alpha(0.6) });
        }
    }

    fn draw_notice(&self, canvas: &mut Canvas, now: f64) {
        let Some(notice) = self.notice.as_ref().filter(|notice| notice.until > now) else { return };
        let width = canvas.fonts.width(Face::Body, &notice.text).min(WIDTH - 80.0);
        let area = Rect::new((WIDTH - width) / 2.0 - 16.0, HEIGHT - 58.0, width + 32.0, 36.0);
        canvas.rounded(area, 10.0, AMBER);
        canvas.rounded(area.inset(1.0), 9.0, RAISED);
        canvas.text_fitted(Face::Body, area.x + 16.0, area.y + 23.0, width + 1.0, TEXT, &notice.text);
    }
}

fn draw_waiting(canvas: &mut Canvas, now: f64) {
    let (x, y) = (WIDTH / 2.0, HEIGHT / 2.0);
    let sweep = ((now * 0.45).fract() * std::f64::consts::TAU).cos() as f32;
    canvas.rounded(Rect::new(x - 90.0, y + 34.0, 180.0, 2.0), 1.0, RAISED);
    canvas.rounded(Rect::new(x - 20.0 + sweep * 70.0, y + 34.0, 40.0, 2.0), 1.0, AMBER);
    canvas.text_centered(Face::Title, x, y - 8.0, TEXT, "Waiting for the Mac");
    canvas.text_centered(Face::Body, x, y + 14.0, MUTED, "Plug in the cable once, then the same Wi-Fi is enough");
}

#[cfg(test)]
mod tests {
    use std::net::Ipv4Addr;

    use cockpit_proto::{
        Audio, AudioDevice, Build, BuildState, Channel, Host, Lamp, Look, MacroKey, Macros, Media,
        MediaCommand, Tab, Video, VideoCommand, Web, WebAccess,
    };

    use super::*;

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
        let end = 500.0 + system::LAMPS.w / 2.0;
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
            buttons: vec!["a".into(), "b".into()],
            actions: vec!["c".into()],
        };
        dashboard.apply(ToPhone::Macros(macros), 0.0);
        dashboard.show_page(MACROS);
        assert!(commands(&mut dashboard).is_empty());
        tap(&mut dashboard, (250.0, 120.0), 1.0);
        let press = ToMac::Press { revision: 4, key: MacroKey::Button(1) };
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
}
