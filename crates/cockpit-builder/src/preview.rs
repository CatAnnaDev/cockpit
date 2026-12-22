use std::collections::HashMap;

use cockpit_proto::{BuildState, Kind, Macros, Slot, ToPhone};
use cockpit_ui::demo::{self, TIME};
use cockpit_ui::{Dashboard, Snapshot, Touch, TouchPhase};
use eframe::egui::{ColorImage, Context, TextureHandle, TextureOptions};

use crate::document::Document;

const PIXELS: [usize; 2] = [1472, 828];
const STEP: f64 = 0.1;

pub struct Preview {
    snapshot: Snapshot,
    editing: Dashboard,
    building: Dashboard,
    live: Option<Live>,
    drawn: Option<(Document, usize, usize, bool)>,
    outputs: HashMap<String, String>,
    pub texture: TextureHandle,
}

struct Live {
    dashboard: Dashboard,
    started: f64,
    ticked: f64,
}

fn dashboard(is_building: bool) -> Dashboard {
    let mut dashboard = Dashboard::default();
    demo::feed(&mut dashboard);
    if is_building {
        dashboard.apply(ToPhone::Build(demo::build(BuildState::Running)), TIME);
    }
    dashboard
}

fn load(
    dashboard: &mut Dashboard,
    document: &Document,
    profile: usize,
    outputs: &HashMap<String, String>,
) {
    let layout = document.layout.clone();
    for (page, content) in (0..).zip(&layout.pages) {
        for (widget, item) in (0..).zip(&content.widgets) {
            if let Kind::Command { script, .. } = &item.kind {
                let text = outputs.get(script).map_or("Press Test", String::as_str).to_owned();
                let slot = Slot { page, widget };
                dashboard.apply(ToPhone::Output { revision: 1, slot, text }, TIME);
            }
        }
    }
    let profile = document.config.profiles.get(profile);
    let caps = |buttons: &[cockpit_config::Button], limit| {
        buttons.iter().take(limit).map(cockpit_config::Button::cap).collect()
    };
    let macros = Macros {
        revision: 1,
        profile: profile.map_or_else(String::new, |profile| profile.name.clone()),
        buttons: profile
            .map_or_else(Vec::new, |profile| caps(&profile.buttons, cockpit_config::BUTTONS)),
        actions: caps(&document.config.actions, cockpit_config::ACTIONS),
    };
    dashboard.apply(ToPhone::Macros(macros), TIME);
}

impl Preview {
    pub fn new(context: &Context) -> Result<Self, String> {
        let mut snapshot = Snapshot::new(PIXELS)?;
        let [mut editing, mut building] = [false, true].map(dashboard);
        for dashboard in [&mut building, &mut editing] {
            for frame in 0..60 {
                snapshot.render(dashboard, TIME - 1.0 + f64::from(frame) / 60.0);
            }
        }
        let blank = ColorImage::filled(PIXELS, eframe::egui::Color32::BLACK);
        let texture = context.load_texture("preview", blank, TextureOptions::LINEAR);
        let (live, drawn, outputs) = (None, None, HashMap::new());
        Ok(Self { snapshot, editing, building, live, drawn, outputs, texture })
    }

    pub fn set_output(&mut self, script: String, text: String) {
        self.outputs.insert(script, text);
        self.drawn = None;
    }

    pub fn show(&mut self, document: &Document, page: usize, profile: usize, is_building: bool) {
        let is_current = self.drawn.as_ref().is_some_and(|drawn| {
            (drawn.1, drawn.2, drawn.3) == (page, profile, is_building) && drawn.0 == *document
        });
        if is_current {
            return;
        }
        self.live = None;
        let dashboard = if is_building { &mut self.building } else { &mut self.editing };
        dashboard.set_layout(1, document.layout.clone());
        load(dashboard, document, profile, &self.outputs);
        dashboard.show_page(page);
        dashboard.take_commands();
        if let Some(pixels) = self.snapshot.render(dashboard, TIME) {
            let image = ColorImage::from_rgba_unmultiplied(PIXELS, pixels);
            self.texture.set(image, TextureOptions::LINEAR);
        }
        self.drawn = Some((document.clone(), page, profile, is_building));
    }

    pub fn play(&mut self, document: &Document, page: usize, profile: usize, now: f64) -> usize {
        let live = self.live.get_or_insert_with(|| {
            let mut dashboard = dashboard(false);
            dashboard.set_layout(1, document.layout.clone());
            load(&mut dashboard, document, profile, &self.outputs);
            dashboard.show_page(page);
            Live { dashboard, started: now, ticked: TIME }
        });
        let time = TIME + now - live.started;
        while live.ticked + STEP <= time {
            live.ticked += STEP;
            demo::tick(&mut live.dashboard, live.ticked);
        }
        live.dashboard.advance(time);
        live.dashboard.take_commands();
        if let Some(pixels) = self.snapshot.render(&mut live.dashboard, time) {
            let image = ColorImage::from_rgba_unmultiplied(PIXELS, pixels);
            self.texture.set(image, TextureOptions::LINEAR);
        }
        self.drawn = None;
        live.dashboard.page()
    }

    pub fn touch(&mut self, phase: TouchPhase, x: f32, y: f32, now: f64) {
        if let Some(live) = &mut self.live {
            let time = TIME + now - live.started;
            live.dashboard.touch(Touch { phase, x, y, force: 0.1 }, time);
        }
    }
}
