use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::SystemTime;

use cockpit_config::{ACTIONS, BUTTONS, Button, Config, config_path, load_config};
use cockpit_proto::{Action, KeyCap, MacroKey, Macros};

#[repr(C)]
#[derive(Default)]
struct ProcessSerial {
    high: u32,
    low: u32,
}

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    fn GetFrontProcess(serial: *mut ProcessSerial) -> i16;
    fn GetProcessPID(serial: *const ProcessSerial, pid: *mut i32) -> i32;
}

pub fn modified(path: &Path) -> Option<SystemTime> {
    fs::metadata(path).and_then(|metadata| metadata.modified()).ok()
}

fn front_pid() -> Option<i32> {
    let (mut serial, mut pid) = (ProcessSerial::default(), 0);
    let found =
        unsafe { GetFrontProcess(&mut serial) == 0 && GetProcessPID(&serial, &mut pid) == 0 };
    (found && pid > 0).then_some(pid)
}

fn bundle_identifier(pid: i32) -> Option<String> {
    let mut buffer = [0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    let length =
        unsafe { libc::proc_pidpath(pid, buffer.as_mut_ptr().cast(), buffer.len() as u32) };
    let path = std::str::from_utf8(buffer.get(..usize::try_from(length).ok()?)?).ok()?;
    let bundle = Path::new(path).ancestors().find(|p| p.extension().is_some_and(|e| e == "app"))?;
    let info = plist::Value::from_file(bundle.join("Contents/Info.plist")).ok()?;
    Some(info.as_dictionary()?.get("CFBundleIdentifier")?.as_string()?.to_owned())
}

struct State {
    config: Config,
    modified: Option<SystemTime>,
    published: Macros,
    profile: usize,
    bundles: HashMap<i32, Option<String>>,
}

#[derive(Clone)]
pub struct MacroPad {
    state: Arc<Mutex<State>>,
}

fn caps(buttons: &[Button], limit: usize) -> Vec<KeyCap> {
    buttons.iter().take(limit).map(Button::cap).collect()
}

impl MacroPad {
    pub fn new() -> Self {
        Self {
            state: Arc::new(Mutex::new(State {
                config: Config::default(),
                modified: None,
                published: Macros::default(),
                profile: 0,
                bundles: HashMap::new(),
            })),
        }
    }

    pub fn alerts_lamps(&self) -> bool {
        let state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.config.lamp_alert_on_failed_build
    }

    pub fn refresh(&self) -> Result<Option<Macros>, String> {
        let path = config_path();
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let state = &mut *state;
        let mut failure = None;
        let stamp = modified(&path);
        if stamp.is_none() || stamp != state.modified {
            match load_config(&path) {
                Ok(config) => state.config = config,
                Err(error) => failure = Some(error),
            }
            state.modified = modified(&path);
        }
        let bundle = front_pid().and_then(|pid| {
            state.bundles.entry(pid).or_insert_with(|| bundle_identifier(pid)).clone()
        });
        let profiles = &state.config.profiles;
        state.profile = bundle
            .and_then(|bundle| profiles.iter().position(|p| p.apps.contains(&bundle)))
            .or_else(|| profiles.iter().position(|p| p.apps.is_empty()))
            .unwrap_or(profiles.len());
        let profile = profiles.get(state.profile);
        let mut current = Macros {
            revision: state.published.revision,
            profile: profile.map_or_else(String::new, |profile| profile.name.clone()),
            buttons: profile.map_or_else(Vec::new, |p| caps(&p.buttons, BUTTONS)),
            actions: caps(&state.config.actions, ACTIONS),
        };
        if let Some(failure) = failure {
            return Err(failure);
        }
        if current == state.published {
            return Ok(None);
        }
        current.revision += 1;
        state.published = current.clone();
        Ok(Some(current))
    }

    pub fn action(&self, revision: u32, key: MacroKey, hold: bool) -> Result<Action, String> {
        let state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if revision != state.published.revision {
            return Err("The active app changed, try again".into());
        }
        let button = match key {
            MacroKey::Button(index) => state
                .config
                .profiles
                .get(state.profile)
                .and_then(|profile| profile.buttons.get(usize::from(index))),
            MacroKey::Action(index) => state.config.actions.get(usize::from(index)),
        };
        let button = button.ok_or("Unknown button")?;
        crate::actions::chosen(&button.action, button.hold.as_ref(), hold)
    }
}
