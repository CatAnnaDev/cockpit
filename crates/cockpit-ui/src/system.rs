use cockpit_proto::{Build, BuildState, Host, Process, Stats, Thermals, ToMac};

use crate::canvas::{Canvas, Color, Rect};
use crate::dashboard::{Cue, Press};
use crate::font::Face;
use crate::format::{bytes, duration};
use crate::history::{History, Series};
use crate::lamps::LampBoard;
use crate::theme::{AMBER, GREEN, MUTED, PANEL, RAISED, RED, TEAL, TEXT};

const CPU: Rect = Rect::new(14.0, 42.0, 452.0, 186.0);
const LOWER: Rect = Rect::new(14.0, 236.0, 452.0, 164.0);
const PROCESSES: Rect = Rect::new(474.0, 42.0, 248.0, 250.0);
pub const LAMPS: Rect = Rect::new(474.0, 300.0, 248.0, 100.0);
const GAP: f32 = 8.0;
const ROW_TOP: f32 = 28.0;
const ROW_HEIGHT: f32 = 24.0;
const ROWS: usize = 9;

const CONFIRM_SECONDS: f64 = 4.0;
const BUILD_LINGER: f64 = 20.0;
const GRAPH_WINDOW: f64 = 60.0;
const TILE_WINDOW: f64 = 30.0;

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

fn row(index: usize) -> Rect {
    let y = PROCESSES.y + ROW_TOP + index as f32 * ROW_HEIGHT;
    Rect::new(PROCESSES.x + 4.0, y, PROCESSES.w - 8.0, ROW_HEIGHT)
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

    pub fn tap(&mut self, x: f32, y: f32, now: f64, outbox: &mut Vec<ToMac>) -> Option<Cue> {
        if LOWER.contains(x, y)
            && self.finished.is_some()
            && let Some(id) = self.visible_build(now).map(|build| build.id)
        {
            self.dismissed = Some(id);
            return Some(Cue::Tap);
        }
        let pending = self.confirmation.take().filter(|pending| pending.until > now);
        let index = (0..ROWS).find(|&index| row(index).contains(x, y))?;
        if let Some(pending) = pending {
            if index == 0 && quit_button(row(0)).contains(x, y) {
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

    pub fn process_at(&self, x: f32, y: f32, now: f64) -> Option<&Process> {
        if self.confirmation.as_ref().is_some_and(|pending| pending.until > now) {
            return None;
        }
        let index = (0..ROWS).find(|&index| row(index).contains(x, y))?;
        self.processes.get(index).filter(|process| process.killable)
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

    pub fn draw(&mut self, canvas: &mut Canvas, lamps: &LampBoard, press: Press<'_>, now: f64) {
        self.draw_cpu(canvas, now);
        if self.visible_build(now).is_some() {
            self.draw_build(canvas);
        } else {
            self.draw_tiles(canvas, now);
        }
        self.draw_processes(canvas, press, now);
        lamps.draw(canvas, LAMPS);
    }

    pub fn draw_header(&self, canvas: &mut Canvas) {
        let Some(host) = &self.host else { return };
        let end = canvas.text(Face::Title, CPU.x, 31.0, TEXT, &host.name);
        canvas.text(Face::Body, end + 10.0, 31.0, MUTED, &host.chip);
        let mut right = PROCESSES.x + PROCESSES.w;
        let watts = self.stats.system_watts.map(|_| format!("{:.0} W", self.gauges.watts));
        let gpu = self.thermals.gpu_watts.map(|w| format!("{w:.1} W"));
        let fan = self.thermals.fan_rpm.map(|rpm| format!("{rpm:.0} rpm"));
        for (label, value) in [("Total", watts), ("GPU", gpu), ("Fan", fan)] {
            let Some(value) = value else { continue };
            canvas.text_right(Face::Title, right, 31.0, TEXT, &value);
            right -= canvas.fonts.width(Face::Title, &value) + 6.0;
            canvas.text_right(Face::Body, right, 31.0, MUTED, label);
            right -= canvas.fonts.width(Face::Body, label) + 18.0;
        }
    }

    fn draw_cpu(&mut self, canvas: &mut Canvas, now: f64) {
        canvas.rounded(CPU, 8.0, PANEL);
        let left = CPU.x + 14.0;
        canvas.text(Face::Body, left, CPU.y + 23.0, MUTED, "Processor");
        let load = self.gauges.cpu;
        let end = canvas.text(
            Face::Huge,
            left - 2.0,
            CPU.y + 78.0,
            load_color(load, TEXT),
            &format!("{:.0}", load * 100.0),
        );
        canvas.text(Face::Title, end + 3.0, CPU.y + 78.0, MUTED, "%");
        if let Some(celsius) = self.thermals.cpu_celsius {
            let color = if celsius > 95.0 { RED } else { MUTED };
            canvas.text(Face::Body, left, CPU.y + 100.0, color, &format!("{celsius:.0} °C"));
        }
        let graph = Rect::new(CPU.x + 122.0, CPU.y + 14.0, CPU.w - 136.0, 92.0);
        for step in 0..=2 {
            let y = graph.y + graph.h * step as f32 / 2.0;
            canvas.rounded(Rect::new(graph.x, y, graph.w, 0.5), 0.0, MUTED.alpha(0.25));
        }
        self.history.draw(canvas, graph, Series::Cpu, (AMBER, 1.6), (GRAPH_WINDOW, 1.0), now);

        let efficiency = self.host.as_ref().map_or(0, |host| usize::from(host.efficiency_cores));
        let count = self.gauges.cores.len().max(1);
        let area = Rect::new(left, CPU.y + 118.0, CPU.w - 28.0, 40.0);
        let split = if efficiency > 0 && efficiency < count { 12.0 } else { 0.0 };
        let gap = 5.0;
        let width = (area.w - split - gap * (count - 1) as f32) / count as f32;
        for (index, &load) in self.gauges.cores.iter().enumerate() {
            let performance = index >= efficiency;
            let shift = if performance { split } else { 0.0 };
            let x = area.x + index as f32 * (width + gap) + shift;
            canvas.rounded(Rect::new(x, area.y, width, area.h), 3.0, RAISED);
            let height = (load.clamp(0.0, 1.0) * area.h).max(2.0);
            let color = load_color(load, if performance { AMBER } else { TEAL });
            canvas.rounded(Rect::new(x, area.y + area.h - height, width, height), 3.0, color);
        }
        let label = area.y + area.h + 17.0;
        if split > 0.0 {
            canvas.text(Face::Small, area.x, label, MUTED, "Efficiency");
            let x = area.x + efficiency as f32 * (width + gap) + split;
            canvas.text(Face::Small, x, label, MUTED, "Performance");
        }
    }

    fn draw_tiles(&mut self, canvas: &mut Canvas, now: f64) {
        let width = (LOWER.w - GAP) / 2.0;
        let height = (LOWER.h - GAP) / 2.0;
        let tile = |column: f32, line: f32| {
            Rect::new(
                LOWER.x + column * (width + GAP),
                LOWER.y + line * (height + GAP),
                width,
                height,
            )
        };
        let total = self.host.as_ref().map_or(0, |host| host.memory_bytes);
        let gpu_note = self
            .thermals
            .gpu_celsius
            .map_or_else(String::new, |celsius| format!("{celsius:.0} °C"));
        self.draw_load_tile(
            canvas,
            tile(0.0, 0.0),
            ("GPU", &percent(self.gauges.gpu), &gpu_note),
            Series::Gpu,
            now,
        );
        let used = bytes(self.stats.memory_used as f64);
        let note = if self.stats.swap_used > 0 {
            format!("swap {}", bytes(self.stats.swap_used as f64))
        } else {
            format!("of {}", bytes(total as f64))
        };
        self.draw_load_tile(
            canvas,
            tile(1.0, 0.0),
            ("Memory", &used, &note),
            Series::Memory,
            now,
        );
        self.draw_flow_tile(
            canvas,
            tile(0.0, 1.0),
            ("Network", "down", "up"),
            [Series::Down, Series::Up],
            now,
        );
        self.draw_flow_tile(
            canvas,
            tile(1.0, 1.0),
            ("Disk", "read", "write"),
            [Series::Read, Series::Write],
            now,
        );
    }

    fn draw_load_tile(
        &mut self,
        canvas: &mut Canvas,
        tile: Rect,
        (label, value, note): (&str, &str, &str),
        series: Series,
        now: f64,
    ) {
        canvas.rounded(tile, 8.0, PANEL);
        let left = tile.x + 14.0;
        canvas.text(Face::Body, left, tile.y + 21.0, MUTED, label);
        canvas.text(Face::Title, left, tile.y + 45.0, TEXT, value);
        canvas.text(Face::Small, left, tile.y + 64.0, MUTED, note);
        let graph = Rect::new(tile.x + 96.0, tile.y + 12.0, tile.w - 108.0, tile.h - 24.0);
        self.history.draw(canvas, graph, series, (AMBER, 1.4), (TILE_WINDOW, 1.0), now);
    }

    fn draw_flow_tile(
        &mut self,
        canvas: &mut Canvas,
        tile: Rect,
        (label, first, second): (&str, &str, &str),
        series: [Series; 2],
        now: f64,
    ) {
        canvas.rounded(tile, 8.0, PANEL);
        let left = tile.x + 14.0;
        canvas.text(Face::Body, left, tile.y + 21.0, MUTED, label);
        let graph = Rect::new(tile.x + 112.0, tile.y + 12.0, tile.w - 124.0, tile.h - 24.0);
        let maximum = self.history.peak(&series, now, TILE_WINDOW).max(64.0 * 1024.0) * 1.1;
        for (index, (name, color)) in [(first, AMBER), (second, TEAL)].into_iter().enumerate() {
            let baseline = tile.y + 43.0 + index as f32 * 20.0;
            let rate = format!("{}/s", bytes(f64::from(self.history.latest(series[index]))));
            let end = canvas.text(Face::Body, left, baseline, color, &rate);
            canvas.text(Face::Small, end + 5.0, baseline, MUTED, name);
            let range = (TILE_WINDOW, maximum);
            self.history.draw(canvas, graph, series[index], (color, 1.4), range, now);
        }
    }

    fn draw_build(&self, canvas: &mut Canvas) {
        let Some(build) = &self.build else { return };
        canvas.rounded(LOWER, 8.0, PANEL);
        let (left, right) = (LOWER.x + 14.0, LOWER.x + LOWER.w - 14.0);
        let (color, status) = match build.state {
            BuildState::Running => (AMBER, "Building"),
            BuildState::Succeeded => (GREEN, "Done"),
            BuildState::Failed => (RED, "Failed"),
        };
        canvas.text(Face::Body, left, LOWER.y + 23.0, color, status);
        canvas.text_right(Face::Body, right, LOWER.y + 23.0, MUTED, &duration(build.elapsed_ms));
        canvas.text_fitted(Face::Title, left, LOWER.y + 50.0, 170.0, TEXT, &build.project);
        canvas.text_fitted(Face::Body, left + 182.0, LOWER.y + 50.0, 242.0, MUTED, &build.command);

        let bar = Rect::new(left, LOWER.y + 66.0, right - left, 14.0);
        canvas.rounded(bar, 4.0, RAISED);
        let progress = self.gauges.build.clamp(0.0, 1.0);
        canvas.rounded(Rect { w: bar.w * progress, ..bar }, 4.0, color);

        if build.total > 0 {
            let counts = format!("{} / {}", build.done, build.total);
            canvas.text_right(Face::Body, right, LOWER.y + 104.0, TEXT, &counts);
        }
        canvas.text_fitted(Face::Body, left, LOWER.y + 104.0, 320.0, MUTED, &build.current);
        let plural = |count: u32, word: &str| {
            format!("{count} {word}{}", if count > 1 { "s" } else { "" })
        };
        let mut pen = left;
        if build.errors > 0 {
            pen = canvas.text(Face::Body, pen, LOWER.y + 128.0, RED, &plural(build.errors, "error"));
            pen += 14.0;
        }
        if build.warnings > 0 {
            let warnings = plural(build.warnings, "warning");
            canvas.text(Face::Body, pen, LOWER.y + 128.0, AMBER, &warnings);
        }
        if let Some(error) = &build.first_error {
            canvas.text_fitted(Face::Body, left, LOWER.y + 150.0, right - left, TEXT, error);
        }
    }

    fn draw_processes(&self, canvas: &mut Canvas, press: Press<'_>, now: f64) {
        canvas.rounded(PROCESSES, 8.0, PANEL);
        canvas.text(Face::Body, PROCESSES.x + 14.0, PROCESSES.y + 21.0, MUTED, "Processes");
        let confirmation = self.confirmation.as_ref().filter(|pending| pending.until > now);
        if let Some(pending) = confirmation {
            let area = row(0);
            let button = quit_button(area);
            canvas.rounded(area, 5.0, RAISED);
            canvas.rounded(button, 5.0, RED);
            canvas.text_centered(
                Face::Body,
                button.x + button.w / 2.0,
                button.y + 16.0,
                Color::hex(0x1a0504),
                "Quit",
            );
            let width = button.x - area.x - 16.0;
            let name = short_name(&pending.process.name);
            canvas.text_fitted(Face::Body, area.x + 10.0, area.y + 17.0, width, TEXT, name);
        }
        let first = usize::from(confirmation.is_some());
        let listed = self
            .processes
            .iter()
            .filter(|p| confirmation.is_none_or(|c| c.process.pid != p.pid));
        for (index, process) in (first..ROWS).zip(listed) {
            let area = row(index);
            let baseline = area.y + 17.0;
            let bar = Rect::new(area.x, area.y + 1.0, area.w * process.cpu.min(1.0), area.h - 2.0);
            canvas.rounded(bar, 4.0, AMBER.alpha(0.14));
            if let Some((_, depth)) = press.process.filter(|(held, _)| {
                (held.pid, held.started_us) == (process.pid, process.started_us)
            }) {
                let fill = Rect::new(area.x, area.y + 1.0, area.w * depth, area.h - 2.0);
                canvas.rounded(area, 4.0, RAISED);
                canvas.rounded(fill, 4.0, RED.alpha(0.75));
            }
            let color = if process.killable { TEXT } else { MUTED };
            canvas.text_fitted(Face::Body, area.x + 10.0, baseline, 116.0, color, short_name(&process.name));
            let memory = bytes(process.memory as f64);
            canvas.text_right(Face::Small, area.x + 180.0, baseline, MUTED, &memory);
            canvas.text_right(Face::Body, area.x + area.w - 10.0, baseline, TEXT, &percent(process.cpu));
        }
    }
}
