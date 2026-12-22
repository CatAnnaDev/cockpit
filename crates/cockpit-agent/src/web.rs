use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Stdio};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;

use cockpit_proto::{Tab, TabId, ToPhone, Video, VideoCommand, Web, WebAccess};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::media::osascript;

const WATCHER: &str = concat!(include_str!("web-common.js"), include_str!("web-watch.js"));
const CONTROLLER: &str = concat!(include_str!("web-common.js"), include_str!("web-control.js"));

#[derive(Deserialize)]
struct Update {
    access: WebAccess,
    tabs: Vec<Tab>,
    video: Option<Video>,
}

struct Controller {
    child: Child,
    input: ChildStdin,
}

#[derive(Default)]
struct Processes {
    watcher: Option<Child>,
    controller: Option<Controller>,
}

fn stop(mut child: Child) {
    let _ = child.kill();
    let _ = child.wait();
}

impl Drop for Processes {
    fn drop(&mut self) {
        self.watcher.take().map(stop);
        self.controller.take().map(|controller| stop(controller.child));
    }
}

pub struct WebControl {
    processes: Arc<Mutex<Processes>>,
    phone: Sender<ToPhone>,
}

fn action(command: VideoCommand) -> (&'static str, Value) {
    match command {
        VideoCommand::Toggle => ("toggle", Value::Null),
        VideoCommand::Seek(seconds) => ("seek", json!(seconds.max(0.0))),
        VideoCommand::Volume(level) => ("volume", json!(level.clamp(0.0, 1.0))),
        VideoCommand::Muted(muted) => ("muted", json!(muted)),
        VideoCommand::Speed(speed) => ("speed", json!(speed.clamp(0.25, 4.0))),
        VideoCommand::PictureInPicture => ("picture", Value::Null),
        VideoCommand::Fullscreen => ("fullscreen", Value::Null),
    }
}

impl WebControl {
    pub fn new(phone: Sender<ToPhone>) -> Self {
        Self { processes: Arc::default(), phone }
    }

    pub fn watch(&self, enabled: bool) {
        let mut processes = self.processes.lock().unwrap_or_else(PoisonError::into_inner);
        processes.watcher.take().map(stop);
        if !enabled {
            return;
        }
        let Ok(mut child) = osascript(WATCHER).stdout(Stdio::piped()).spawn() else { return };
        let output = child.stdout.take();
        processes.watcher = Some(child);
        let phone = self.phone.clone();
        thread::spawn(move || {
            for line in output.into_iter().flat_map(|o| BufReader::new(o).lines().map_while(Result::ok)) {
                let Ok(Update { access, tabs, video }) = serde_json::from_str(&line) else {
                    continue;
                };
                if phone.send(ToPhone::Web(Web { access, tabs, video })).is_err() {
                    return;
                }
            }
        });
    }

    pub fn show(&self, tab: TabId) {
        self.send(json!({ "action": "show", "tab": tab }));
    }

    pub fn control(&self, tab: TabId, command: VideoCommand) {
        let (action, value) = action(command);
        self.send(json!({ "action": action, "tab": tab, "value": value }));
    }

    fn send(&self, command: Value) {
        let mut processes = self.processes.lock().unwrap_or_else(PoisonError::into_inner);
        let line = format!("{command}\n");
        if let Some(controller) = &mut processes.controller {
            if controller.input.write_all(line.as_bytes()).is_ok() {
                return;
            }
            processes.controller.take().map(|controller| stop(controller.child));
        }
        let spawned = osascript(CONTROLLER).stdin(Stdio::piped()).stdout(Stdio::null()).spawn();
        let Ok(mut child) = spawned else { return };
        let Some(mut input) = child.stdin.take() else { return stop(child) };
        let _ = input.write_all(line.as_bytes());
        processes.controller = Some(Controller { child, input });
    }
}
