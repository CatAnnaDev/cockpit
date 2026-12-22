use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use cockpit_config::{layout_path, load_layout, run_script};
use cockpit_proto::{Action, Kind, Layout, Slot, ToPhone};

use crate::macros::modified;

const TICK: Duration = Duration::from_millis(250);

#[derive(Default)]
struct State {
    checked: bool,
    modified: Option<SystemTime>,
    layout: Layout,
}

#[derive(Clone, Default)]
pub struct Layouts {
    state: Arc<Mutex<State>>,
    revision: Arc<AtomicU32>,
}

impl Layouts {
    pub fn refresh(&self, phone: &Sender<ToPhone>) -> Result<(), String> {
        let path = layout_path();
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let stamp = modified(&path);
        if state.checked && stamp == state.modified {
            return Ok(());
        }
        let is_first = !std::mem::replace(&mut state.checked, true);
        state.modified = stamp;
        let loaded = load_layout(&path);
        match &loaded {
            Ok(layout) if is_first || *layout != state.layout => state.layout = layout.clone(),
            Err(_) if is_first => {}
            _ => return loaded.map(drop),
        }
        let revision = self.revision.fetch_add(1, Ordering::Relaxed) + 1;
        let _ = phone.send(ToPhone::Layout { revision, layout: state.layout.clone() });
        self.run_commands(revision, &state.layout, phone);
        loaded.map(drop)
    }

    pub fn action(&self, revision: u32, slot: Slot, hold: bool) -> Result<Action, String> {
        let state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if revision != self.revision.load(Ordering::Relaxed) {
            return Err("The layout changed, try again".into());
        }
        let page = state.layout.pages.get(usize::from(slot.page));
        match page.and_then(|page| page.widgets.get(usize::from(slot.widget))).map(|w| &w.kind) {
            Some(Kind::Button { action, hold: held, .. }) => {
                crate::actions::chosen(action, held.as_ref(), hold)
            }
            _ => Err("Unknown button".into()),
        }
    }

    pub fn stop(&self) {
        self.revision.fetch_add(1, Ordering::Relaxed);
    }

    fn run_commands(&self, revision: u32, layout: &Layout, phone: &Sender<ToPhone>) {
        for (page, content) in (0..).zip(&layout.pages) {
            for (widget, item) in (0..).zip(&content.widgets) {
                let Kind::Command { script, seconds, .. } = &item.kind else { continue };
                let (script, period) = (script.clone(), Duration::from_secs((*seconds).max(1).into()));
                let (current, phone) = (self.revision.clone(), phone.clone());
                let slot = Slot { page, widget };
                thread::spawn(move || {
                    let mut published = None;
                    let is_current = || current.load(Ordering::Relaxed) == revision;
                    while is_current() {
                        let started = Instant::now();
                        let text = run_script(&script);
                        if published.as_ref() != Some(&text) {
                            published = Some(text.clone());
                            let output = ToPhone::Output { revision, slot, text };
                            if !is_current() || phone.send(output).is_err() {
                                return;
                            }
                        }
                        while is_current() && started.elapsed() < period {
                            thread::sleep(TICK);
                        }
                    }
                });
            }
        }
    }
}
