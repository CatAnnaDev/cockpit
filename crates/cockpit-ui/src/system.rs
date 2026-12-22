use cockpit_proto::{
    Build, BuildState, Host, Metric, MetricStyle, Process, Stats, Thermals, ToMac,
};

use crate::canvas::{Canvas, Color, Rect};
use crate::dashboard::{Cue, Press};
use crate::font::Face;
use crate::format::{bytes, duration};
use crate::history::{History, Series};
use crate::theme::{GREEN, Palette, RED};

const ROW_TOP: f32 = 28.0;
const ROW_HEIGHT: f32 = 24.0;

const CONFIRM_SECONDS: f64 = 4.0;
const BUILD_LINGER: f64 = 20.0;
const GRAPH_WINDOW: f64 = 60.0;
const TILE_WINDOW: f64 = 30.0;

const HOTTEST: f32 = 110.0;
const FASTEST_FAN: f32 = 5000.0;

struct Reading {
    value: String,
    note: String,
    level: f32,
    series: Series,
    maximum: f32,
}

struct Confirmation {
    process: Process,
    until: f64,
}

struct FinishedBuild {
    hide_at: f64,
}

#[derive(Default)]
struct Gauges {
    cores: Vec<f32>,
    cpu: f32,
    gpu: f32,
    watts: f32,
    build: f32,
}

#[derive(Default)]
pub struct SystemPage {
    host: Option<Host>,
    stats: Stats,
    thermals: Thermals,
    history: History,
    processes: Vec<Process>,
    build: Option<Build>,
    finished: Option<FinishedBuild>,
    dismissed: Option<u32>,
    confirmation: Option<Confirmation>,
    gauges: Gauges,
    drawn_at: f64,
}

fn approach(value: &mut f32, target: f32, blend: f32) {
    *value += (target - *value) * blend;
}

pub fn percent(value: f32) -> String {
    format!("{:.0}%", value * 100.0)
}

fn short_name(name: &str) -> &str {
    name.strip_prefix("com.apple.").unwrap_or(name)
}

fn load_color(load: f32, base: Color) -> Color {
    if load > 0.9 { RED } else { base }
}

fn row(area: Rect, index: usize) -> Rect {
    let y = ROW_TOP + index as f32 * ROW_HEIGHT;
    Rect::new(4.0, y, area.w - 8.0, ROW_HEIGHT)
}

fn rows(area: Rect) -> usize {
    ((area.h - ROW_TOP - 4.0) / ROW_HEIGHT).max(0.0) as usize
}

fn row_at(area: Rect, x: f32, y: f32) -> Option<usize> {
    (0..rows(area)).find(|&index| row(area, index).contains(x, y))
}

fn quit_button(row: Rect) -> Rect {
    Rect::new(row.x + row.w - 66.0, row.y + 1.0, 64.0, row.h - 2.0)
}

impl SystemPage {
    pub fn connect(host: Host, dismissed: Option<u32>) -> Self {
        Self { host: Some(host), dismissed, ..Self::default() }
    }

    pub fn disconnected(dismissed: Option<u32>) -> Self {
        Self { dismissed, ..Self::default() }
    }

    pub fn dismissed(&self) -> Option<u32> {
        self.dismissed
    }

    pub fn set_thermals(&mut self, thermals: Thermals) {
        self.thermals = thermals;
    }

    pub fn set_processes(&mut self, processes: Vec<Process>) {
        self.processes = processes;
    }

    pub fn push_stats(&mut self, stats: Stats, now: f64) {
        let average = stats.cores.iter().sum::<f32>() / stats.cores.len().max(1) as f32;
        let total = self.host.as_ref().map_or(1, |host| host.memory_bytes.max(1));
        self.history.push(
            now,
            [
                average,
                stats.gpu,
                (stats.memory_used as f64 / total as f64) as f32,
                stats.net_down,
                stats.net_up,
                stats.disk_read,
                stats.disk_write,
                self.thermals.cpu_celsius.unwrap_or(0.0),
                stats.system_watts.unwrap_or(0.0),
                self.thermals.fan_rpm.unwrap_or(0.0),
            ],
        );
        self.stats = stats;
    }

    pub fn update_build(&mut self, build: Build, now: f64) -> Option<Cue> {
        let is_new = self.build.as_ref().is_none_or(|current| current.id != build.id);
        if is_new {
            self.gauges.build = 0.0;
            self.finished = None;
        }
        let cue = match build.state {
            BuildState::Running => None,
            _ if self.finished.is_some() || self.dismissed == Some(build.id) => None,
            BuildState::Succeeded => Some(Cue::Success),
            BuildState::Failed => Some(Cue::Failure),
        };
        if cue.is_some() {
            self.finished = Some(FinishedBuild { hide_at: now + BUILD_LINGER });
        }
        self.build = Some(build);
        cue
    }

    fn visible_build(&self, now: f64) -> Option<&Build> {
        let build = self.build.as_ref()?;
        let expired = self.finished.as_ref().is_some_and(|finished| now >= finished.hide_at);
        (!expired && self.dismissed != Some(build.id)).then_some(build)
    }

    pub fn shows_build(&self, now: f64) -> bool {
        self.visible_build(now).is_some()
    }

    pub fn dismiss_build(&mut self, now: f64) -> Option<Cue> {
        self.finished.as_ref()?;
        self.dismissed = Some(self.visible_build(now)?.id);
        Some(Cue::Tap)
    }

    pub fn tap_process(
        &mut self,
        area: Rect,
        x: f32,
        y: f32,
        now: f64,
        outbox: &mut Vec<ToMac>,
    ) -> Option<Cue> {
        let pending = self.confirmation.take().filter(|pending| pending.until > now);
        let index = row_at(area, x, y)?;
        if let Some(pending) = pending {
            if index == 0 && quit_button(row(area, 0)).contains(x, y) {
                let Process { pid, started_us, .. } = pending.process;
                outbox.push(ToMac::Kill { pid, started_us, force: false });
            }
            return Some(Cue::Tap);
        }
        let process = self.processes.get(index).filter(|process| process.killable)?;
        self.confirmation =
            Some(Confirmation { process: process.clone(), until: now + CONFIRM_SECONDS });
        Some(Cue::Tap)
    }

    pub fn process_at(&self, area: Rect, x: f32, y: f32, now: f64) -> Option<&Process> {
        if self.confirmation.as_ref().is_some_and(|pending| pending.until > now) {
            return None;
        }
        self.processes.get(row_at(area, x, y)?).filter(|process| process.killable)
    }

    pub fn animate(&mut self, now: f64) {
        let elapsed = (now - self.drawn_at).clamp(0.0, 0.25) as f32;
        self.drawn_at = now;
        let blend = 1.0 - (-elapsed * 9.0).exp();
        self.gauges.cores.resize(self.stats.cores.len(), 0.0);
        for (gauge, &load) in self.gauges.cores.iter_mut().zip(&self.stats.cores) {
            approach(gauge, load, blend);
        }
        let slow = 1.0 - (-elapsed * 4.0).exp();
        approach(&mut self.gauges.cpu, self.history.latest(Series::Cpu), slow);
        approach(&mut self.gauges.gpu, self.stats.gpu, slow);
        approach(&mut self.gauges.watts, self.stats.system_watts.unwrap_or(0.0), slow);
        if let Some(build) = &self.build {
            let progress = build.done as f32 / build.total.max(1) as f32;
            approach(&mut self.gauges.build, progress, blend);
        }
    }

    pub fn draw_host(&self, canvas: &mut Canvas, area: Rect) {
        let Some(host) = &self.host else { return };
        let Palette { text, muted, .. } = canvas.palette;
        let baseline = area.h / 2.0 + 7.0;
        let end = canvas.text(Face::Title, 0.0, baseline, text, &host.name);
        canvas.text(Face::Body, end + 10.0, baseline, muted, &host.chip);
    }

    pub fn draw_power(&self, canvas: &mut Canvas, area: Rect) {
        let Palette { text, muted, .. } = canvas.palette;
        let baseline = area.h / 2.0 + 7.0;
        let mut right = area.w;
        let watts = self.stats.system_watts.map(|_| format!("{:.0} W", self.gauges.watts));
        let gpu = self.thermals.gpu_watts.map(|w| format!("{w:.1} W"));
        let fan = self.thermals.fan_rpm.map(|rpm| format!("{rpm:.0} rpm"));
        for (label, value) in [("Total", watts), ("GPU", gpu), ("Fan", fan)] {
            let Some(value) = value else { continue };
            canvas.text_right(Face::Title, right, baseline, text, &value);
            right -= canvas.fonts.width(Face::Title, &value) + 6.0;
            canvas.text_right(Face::Body, right, baseline, muted, label);
            right -= canvas.fonts.width(Face::Body, label) + 18.0;
        }
    }

    pub fn draw_processor(
        &mut self,
        canvas: &mut Canvas,
        area: Rect,
        (title, graph, cores): (&str, bool, bool),
        now: f64,
    ) {
        let Palette { text, muted, accent, .. } = canvas.palette;
        let left = 14.0;
        canvas.text(Face::Body, left, 23.0, muted, title);
        let load = self.gauges.cpu;
        let figure = format!("{:.0}", load * 100.0);
        let color = load_color(load, text);
        let end = canvas.text(Face::Huge, left - 2.0, 78.0, color, &figure);
        canvas.text(Face::Title, end + 3.0, 78.0, muted, "%");
        if let Some(celsius) = self.thermals.cpu_celsius {
            let color = if celsius > 95.0 { RED } else { muted };
            canvas.text(Face::Body, left, 100.0, color, &format!("{celsius:.0} °C"));
        }
        let bottom = if cores { area.h - 80.0 } else { area.h - 14.0 };
        let frame = Rect::new(122.0, 14.0, area.w - 136.0, bottom - 14.0);
        if graph && frame.w > 40.0 && frame.h > 16.0 {
            for step in 0..=2 {
                let y = frame.y + frame.h * step as f32 / 2.0;
                canvas.rounded(Rect::new(frame.x, y, frame.w, 0.5), 0.0, muted.alpha(0.25));
            }
            let range = (GRAPH_WINDOW, 1.0);
            self.history.draw(canvas, frame, Series::Cpu, (accent, 1.6), range, now);
        }
        if cores {
            self.draw_cores(canvas, Rect::new(left, area.h - 68.0, area.w - 28.0, 40.0));
        }
    }

    fn draw_cores(&self, canvas: &mut Canvas, area: Rect) {
        let Palette { raised, muted, accent, secondary, .. } = canvas.palette;
        let efficiency = self.host.as_ref().map_or(0, |host| usize::from(host.efficiency_cores));
        let count = self.gauges.cores.len().max(1);
        let split = if efficiency > 0 && efficiency < count { 12.0 } else { 0.0 };
        let gap = 5.0;
        let width = (area.w - split - gap * (count - 1) as f32) / count as f32;
        for (index, &load) in self.gauges.cores.iter().enumerate() {
            let performance = index >= efficiency;
            let shift = if performance { split } else { 0.0 };
            let x = area.x + index as f32 * (width + gap) + shift;
            canvas.rounded(Rect::new(x, area.y, width, area.h), 3.0, raised);
            let height = (load.clamp(0.0, 1.0) * area.h).max(2.0);
            let color = load_color(load, if performance { accent } else { secondary });
            canvas.rounded(Rect::new(x, area.y + area.h - height, width, height), 3.0, color);
        }
        if split > 0.0 {
            let label = area.y + area.h + 17.0;
            canvas.text(Face::Small, area.x, label, muted, "Efficiency");
            let x = area.x + efficiency as f32 * (width + gap) + split;
            canvas.text(Face::Small, x, label, muted, "Performance");
        }
    }

    fn reading(&self, metric: Metric, now: f64) -> Option<Reading> {
        let degrees = |celsius: Option<f32>| {
            celsius.map_or_else(String::new, |celsius| format!("{celsius:.0} °C"))
        };
        let Thermals { cpu_celsius, gpu_celsius, gpu_watts, fan_rpm } = self.thermals;
        let missing = || "\u{2026}".to_owned();
        let load = |value: f32, celsius, series| Reading {
            value: percent(value),
            note: degrees(celsius),
            level: value,
            series,
            maximum: 1.0,
        };
        Some(match metric {
            Metric::Processor => load(self.gauges.cpu, cpu_celsius, Series::Cpu),
            Metric::Gpu => load(self.gauges.gpu, gpu_celsius, Series::Gpu),
            Metric::Memory => {
                let total = self.host.as_ref().map_or(0, |host| host.memory_bytes);
                let note = if self.stats.swap_used > 0 {
                    format!("swap {}", bytes(self.stats.swap_used as f64))
                } else {
                    format!("of {}", bytes(total as f64))
                };
                Reading {
                    value: bytes(self.stats.memory_used as f64),
                    note,
                    level: self.history.latest(Series::Memory),
                    series: Series::Memory,
                    maximum: 1.0,
                }
            }
            Metric::Temperature => Reading {
                value: cpu_celsius.map_or_else(missing, |_| degrees(cpu_celsius)),
                note: gpu_celsius.map_or_else(String::new, |gpu| format!("GPU {gpu:.0} °C")),
                level: cpu_celsius.unwrap_or(0.0) / HOTTEST,
                series: Series::Temperature,
                maximum: HOTTEST,
            },
            Metric::Power => {
                let peak = self.history.peak(&[Series::Power], now, GRAPH_WINDOW);
                let maximum = (peak * 1.25).max(20.0);
                let watts = self.stats.system_watts;
                Reading {
                    value: watts.map_or_else(missing, |_| format!("{:.0} W", self.gauges.watts)),
                    note: gpu_watts.map_or_else(String::new, |gpu| format!("GPU {gpu:.1} W")),
                    level: self.gauges.watts / maximum,
                    series: Series::Power,
                    maximum,
                }
            }
            Metric::Fan => Reading {
                value: fan_rpm.map_or_else(missing, |rpm| format!("{rpm:.0} rpm")),
                note: String::new(),
                level: fan_rpm.unwrap_or(0.0) / FASTEST_FAN,
                series: Series::Fan,
                maximum: FASTEST_FAN,
            },
            Metric::Network | Metric::Disk => return None,
        })
    }

    pub fn draw_metric(
        &mut self,
        canvas: &mut Canvas,
        area: Rect,
        title: Option<&str>,
        (metric, style): (Metric, MetricStyle),
        now: f64,
    ) {
        let title = title.unwrap_or(match metric {
            Metric::Processor => "Processor",
            Metric::Gpu => "GPU",
            Metric::Memory => "Memory",
            Metric::Network => "Network",
            Metric::Disk => "Disk",
            Metric::Temperature => "Temperature",
            Metric::Power => "Power",
            Metric::Fan => "Fan",
        });
        let Some(reading) = self.reading(metric, now) else {
            let flow = if metric == Metric::Network {
                [("down", Series::Down), ("up", Series::Up)]
            } else {
                [("read", Series::Read), ("write", Series::Write)]
            };
            self.draw_flow(canvas, area, title, flow, style, now);
            return;
        };
        let Palette { text, muted, accent, raised, .. } = canvas.palette;
        let color = load_color(reading.level, accent);
        let Reading { value, note, level, .. } = &reading;
        let is_square = area.w < area.h * 1.5;
        match style {
            MetricStyle::Ring if is_square => {
                let radius = ((area.w - 28.0).min(area.h - 38.0) / 2.0).max(8.0);
                let center = (area.w / 2.0, 28.0 + radius);
                let thickness = (radius * 0.18).max(3.0);
                canvas.text_centered(Face::Body, center.0, 20.0, muted, title);
                canvas.arc(center, radius - thickness / 2.0, 1.0, (thickness, raised));
                canvas.arc(center, radius - thickness / 2.0, *level, (thickness, color));
                let inside = Rect::new(center.0 - radius, center.1 - 14.0, radius * 2.0, 28.0);
                canvas.label(Face::Title, inside, thickness + 2.0, text, value);
                canvas.text_centered(Face::Small, center.0, center.1 + 22.0, muted, note);
            }
            MetricStyle::Bar => {
                let width = canvas.fonts.width(Face::Title, value);
                canvas.text_fitted(Face::Body, 14.0, 23.0, area.w - width - 36.0, muted, title);
                canvas.text_right(Face::Title, area.w - 14.0, 25.0, text, value);
                let height = (area.h - 62.0).clamp(8.0, 40.0);
                let bar = Rect::new(14.0, 36.0, area.w - 28.0, height);
                canvas.rounded(bar, 4.0, raised);
                canvas.rounded(Rect { w: bar.w * level.clamp(0.0, 1.0), ..bar }, 4.0, color);
                canvas.text(Face::Small, 14.0, bar.y + height + 17.0, muted, note);
            }
            MetricStyle::Number => {
                canvas.text(Face::Body, 14.0, 21.0, muted, title);
                let digits = value.find(|c: char| !c.is_ascii_digit() && c != '.');
                let (figure, unit) = value.split_at(digits.unwrap_or(value.len()));
                let width = canvas.fonts.width(Face::Huge, figure)
                    + canvas.fonts.width(Face::Title, unit);
                let color = if *level > 0.9 { RED } else { text };
                if figure.is_empty() || area.h < 74.0 || width > area.w - 26.0 {
                    canvas.text(Face::Title, 14.0, 45.0, color, value);
                    canvas.text(Face::Small, 14.0, 64.0, muted, note);
                } else {
                    let baseline = (area.h / 2.0 + 28.0).max(68.0);
                    let end = canvas.text(Face::Huge, 12.0, baseline, color, figure);
                    let unit = unit.trim_start();
                    let end = canvas.text(Face::Title, end + 3.0, baseline, muted, unit);
                    if baseline + 24.0 <= area.h {
                        canvas.text(Face::Small, 14.0, baseline + 20.0, muted, note);
                    } else {
                        let room = area.w - end - 26.0;
                        canvas.text_fitted(Face::Small, end + 12.0, baseline, room, muted, note);
                    }
                }
            }
            MetricStyle::Graph | MetricStyle::Ring => {
                canvas.text(Face::Body, 14.0, 21.0, muted, title);
                canvas.text(Face::Title, 14.0, 45.0, text, value);
                canvas.text(Face::Small, 14.0, 64.0, muted, note);
                if style == MetricStyle::Ring {
                    let radius = (area.h / 2.0 - 10.0).min(area.w / 4.0).max(8.0);
                    let center = (area.w - 14.0 - radius, area.h / 2.0 + radius * 0.1);
                    let thickness = (radius * 0.24).max(3.0);
                    canvas.arc(center, radius - thickness / 2.0, 1.0, (thickness, raised));
                    canvas.arc(center, radius - thickness / 2.0, *level, (thickness, color));
                    return;
                }
                let frame = Rect::new(96.0, 12.0, area.w - 108.0, area.h - 24.0);
                if frame.w > 30.0 {
                    let range = (TILE_WINDOW, reading.maximum);
                    self.history.draw(canvas, frame, reading.series, (accent, 1.4), range, now);
                }
            }
        }
    }

    fn draw_flow(
        &mut self,
        canvas: &mut Canvas,
        area: Rect,
        title: &str,
        flow: [(&str, Series); 2],
        style: MetricStyle,
        now: f64,
    ) {
        let Palette { muted, accent, secondary, raised, .. } = canvas.palette;
        canvas.text(Face::Body, 14.0, 21.0, muted, title);
        let frame = Rect::new(112.0, 12.0, area.w - 124.0, area.h - 24.0);
        let series = flow.map(|(_, series)| series);
        let maximum = self.history.peak(&series, now, TILE_WINDOW).max(64.0 * 1024.0) * 1.1;
        for (index, ((name, series), color)) in
            flow.into_iter().zip([accent, secondary]).enumerate()
        {
            let baseline = 43.0 + index as f32 * 20.0;
            let latest = self.history.latest(series);
            let rate = format!("{}/s", bytes(f64::from(latest)));
            let end = canvas.text(Face::Body, 14.0, baseline, color, &rate);
            canvas.text(Face::Small, end + 5.0, baseline, muted, name);
            if frame.w <= 30.0 {
                continue;
            }
            let level = (latest / maximum).clamp(0.0, 1.0);
            match style {
                MetricStyle::Graph => {
                    let range = (TILE_WINDOW, maximum);
                    self.history.draw(canvas, frame, series, (color, 1.4), range, now);
                }
                MetricStyle::Bar => {
                    let bar = Rect::new(frame.x, baseline - 10.0, frame.w, 10.0);
                    canvas.rounded(bar, 4.0, raised);
                    canvas.rounded(Rect { w: bar.w * level, ..bar }, 4.0, color);
                }
                MetricStyle::Ring => {
                    let outer = (area.h / 2.0 - 10.0).min(frame.w / 2.0).max(8.0);
                    let center = (area.w - 14.0 - outer, area.h / 2.0 + outer * 0.1);
                    let thickness = (outer * 0.2).max(2.5);
                    let radius = outer - thickness / 2.0 - index as f32 * thickness * 1.5;
                    canvas.arc(center, radius, 1.0, (thickness, raised));
                    canvas.arc(center, radius, level, (thickness, color));
                }
                MetricStyle::Number => {}
            }
        }
    }

    pub fn draw_build(&self, canvas: &mut Canvas, area: Rect, always: bool, now: f64) {
        let Palette { raised, text, muted, accent, .. } = canvas.palette;
        let Some(build) = self.visible_build(now) else {
            if always {
                canvas.panel(area);
                let (x, y) = area.center();
                canvas.text_centered(Face::Title, x, y, text, "No build");
                canvas.text_centered(Face::Body, x, y + 21.0, muted, "Run: cockpit cargo build");
            }
            return;
        };
        canvas.panel(area);
        let (left, right) = (14.0, area.w - 14.0);
        let inner = right - left;
        let (color, status) = match build.state {
            BuildState::Running => (accent, "Building"),
            BuildState::Succeeded => (GREEN, "Done"),
            BuildState::Failed => (RED, "Failed"),
        };
        canvas.text(Face::Body, left, 23.0, color, status);
        canvas.text_right(Face::Body, right, 23.0, muted, &duration(build.elapsed_ms));
        canvas.text_fitted(Face::Title, left, 50.0, inner * 0.4, text, &build.project);
        let command = left + inner * 0.43;
        canvas.text_fitted(Face::Body, command, 50.0, right - command, muted, &build.command);

        let bar = Rect::new(left, 66.0, inner, 14.0);
        canvas.rounded(bar, 4.0, raised);
        let progress = self.gauges.build.clamp(0.0, 1.0);
        canvas.rounded(Rect { w: bar.w * progress, ..bar }, 4.0, color);

        if build.total > 0 {
            let counts = format!("{} / {}", build.done, build.total);
            canvas.text_right(Face::Body, right, 104.0, text, &counts);
        }
        canvas.text_fitted(Face::Body, left, 104.0, inner - 104.0, muted, &build.current);
        let plural = |count: u32, word: &str| {
            format!("{count} {word}{}", if count > 1 { "s" } else { "" })
        };
        let mut pen = left;
        if build.errors > 0 {
            pen = canvas.text(Face::Body, pen, 128.0, RED, &plural(build.errors, "error")) + 14.0;
        }
        if build.warnings > 0 {
            canvas.text(Face::Body, pen, 128.0, accent, &plural(build.warnings, "warning"));
        }
        if let Some(error) = &build.first_error {
            canvas.text_fitted(Face::Body, left, 150.0, inner, text, error);
        }
    }

    pub fn draw_processes(
        &self,
        canvas: &mut Canvas,
        area: Rect,
        title: &str,
        press: Press<'_>,
        now: f64,
    ) {
        let Palette { raised, text, muted, accent, .. } = canvas.palette;
        canvas.text(Face::Body, 14.0, 21.0, muted, title);
        let confirmation = self.confirmation.as_ref().filter(|pending| pending.until > now);
        if let Some(pending) = confirmation {
            let line = row(area, 0);
            let button = quit_button(line);
            canvas.rounded(line, 5.0, raised);
            canvas.rounded(button, 5.0, RED);
            let ink = Color::hex(0x1a0504);
            canvas.text_centered(Face::Body, button.center().0, button.y + 16.0, ink, "Quit");
            let width = button.x - line.x - 16.0;
            let name = short_name(&pending.process.name);
            canvas.text_fitted(Face::Body, line.x + 10.0, line.y + 17.0, width, text, name);
        }
        let first = usize::from(confirmation.is_some());
        let listed = self
            .processes
            .iter()
            .filter(|p| confirmation.is_none_or(|c| c.process.pid != p.pid));
        for (index, process) in (first..rows(area)).zip(listed) {
            let line = row(area, index);
            let baseline = line.y + 17.0;
            let bar = Rect::new(line.x, line.y + 1.0, line.w * process.cpu.min(1.0), line.h - 2.0);
            canvas.rounded(bar, 4.0, accent.alpha(0.14));
            if let Some((_, depth)) = press.process.filter(|(held, _)| {
                (held.pid, held.started_us) == (process.pid, process.started_us)
            }) {
                let fill = Rect::new(line.x, line.y + 1.0, line.w * depth, line.h - 2.0);
                canvas.rounded(line, 4.0, raised);
                canvas.rounded(fill, 4.0, RED.alpha(0.75));
            }
            let color = if process.killable { text } else { muted };
            let shows_memory = line.w >= 200.0;
            let width = line.w - if shows_memory { 124.0 } else { 58.0 };
            let name = short_name(&process.name);
            canvas.text_fitted(Face::Body, line.x + 10.0, baseline, width, color, name);
            if shows_memory {
                let memory = bytes(process.memory as f64);
                canvas.text_right(Face::Small, line.x + line.w - 60.0, baseline, muted, &memory);
            }
            let right = line.x + line.w - 10.0;
            canvas.text_right(Face::Body, right, baseline, text, &percent(process.cpu));
        }
    }
}
