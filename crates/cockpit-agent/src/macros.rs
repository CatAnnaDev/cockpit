use std::collections::HashMap;
use std::ffi::{c_char, c_int, c_void};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::SystemTime;

use cockpit_proto::{MacroKey, Macros};
use serde::Deserialize;

use crate::keyboard::{self, Layout};

const DEFAULT_CONFIG: &str = include_str!("default-config.toml");
const BUTTONS: usize = 8;
const ACTIONS: usize = 5;

#[derive(Debug, Clone, Deserialize)]

struct Button {
    label: String,
    #[serde(flatten)]
    action: Action,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Action {
    Keys(String),
    Run(String),
    System(SystemAction),
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum SystemAction {
    Lock,
    Sleep,
    DisplayOff,
}

#[derive(Debug, Clone, Deserialize)]
struct Profile {
    name: String,
    #[serde(default)]
    apps: Vec<String>,
    #[serde(default)]
    buttons: Vec<Button>,
}

#[derive(Debug, Clone, Default, Deserialize)]
struct Config {
    #[serde(default)]
    lamp_alert_on_failed_build: bool,
    #[serde(default)]
    actions: Vec<Button>,
    #[serde(default)]
    profiles: Vec<Profile>,
}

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

unsafe extern "C" {
    fn dlopen(path: *const c_char, mode: c_int) -> *mut c_void;
    fn dlsym(library: *mut c_void, name: *const c_char) -> *mut c_void;
}

pub fn config_path() -> PathBuf {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    home.join(".config/cockpit/config.toml")
}

fn modified(path: &Path) -> Option<SystemTime> {
    fs::metadata(path).and_then(|metadata| metadata.modified()).ok()
}

fn load_config(path: &Path) -> Result<Config, String> {
    if !path.exists() {
        if let Some(folder) = path.parent() {
            fs::create_dir_all(folder).map_err(|error| error.to_string())?;
        }
        fs::write(path, DEFAULT_CONFIG).map_err(|error| error.to_string())?;
    }
    let text = fs::read_to_string(path).map_err(|error| error.to_string())?;
    toml::from_str(&text).map_err(|error| error.message().to_owned())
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

fn lock_screen() -> Result<(), String> {
    let library = c"/System/Library/PrivateFrameworks/login.framework/login";
    let symbol = unsafe {
        let handle = dlopen(library.as_ptr(), libc::RTLD_NOW);
        if handle.is_null() { handle } else { dlsym(handle, c"SACLockScreenImmediate".as_ptr()) }
    };
    if symbol.is_null() {
        return Err("Locking is unavailable".into());
    }
    let lock: unsafe extern "C" fn() -> c_int = unsafe { std::mem::transmute(symbol) };
    unsafe { lock() };
    Ok(())
}

fn spawn(program: &str, arguments: &[&str]) -> Result<(), String> {
    let mut child = Command::new(program)
        .args(arguments)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| error.to_string())?;
    thread::spawn(move || child.wait());
    Ok(())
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
    layout: Arc<Layout>,
}

fn labels(buttons: &[Button], limit: usize) -> Vec<String> {
    buttons.iter().take(limit).map(|button| button.label.clone()).collect()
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
            layout: Arc::new(Layout::current()),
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
                Err(error) => failure = Some(format!("config.toml: {error}")),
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
            buttons: profile.map_or_else(Vec::new, |p| labels(&p.buttons, BUTTONS)),
            actions: labels(&state.config.actions, ACTIONS),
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

    pub fn press(&self, revision: u32, key: MacroKey) -> Result<(), String> {
        let action = {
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
            button.ok_or("Unknown button")?.action.clone()
        };
        match action {
            Action::Keys(keys) => {
                let shortcut =
                    self.layout.parse(&keys).ok_or_else(|| format!("Unknown shortcut: {keys}"))?;
                if !keyboard::is_authorized() {
                    return Err("Allow cockpit in Accessibility on the Mac".into());
                }
                keyboard::send(shortcut);
                Ok(())
            }
            Action::Run(script) => spawn("/bin/zsh", &["-lc", &script]),
            Action::System(SystemAction::Lock) => lock_screen(),
            Action::System(SystemAction::Sleep) => spawn("/usr/bin/pmset", &["sleepnow"]),
            Action::System(SystemAction::DisplayOff) => {
                spawn("/usr/bin/pmset", &["displaysleepnow"])
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_config_is_valid_and_fits_the_screen() {
        let config: Config = toml::from_str(DEFAULT_CONFIG).unwrap();
        assert!(config.lamp_alert_on_failed_build);
        assert!(config.actions.len() <= ACTIONS);
        assert!(config.profiles.iter().all(|profile| profile.buttons.len() <= BUTTONS));
        assert_eq!(config.profiles.iter().filter(|p| p.apps.is_empty()).count(), 1);
    }

    #[test]
    fn default_shortcuts_exist_on_the_current_layout() {
        let config: Config = toml::from_str(DEFAULT_CONFIG).unwrap();
        let layout = Layout::current();
        let buttons = config.profiles.iter().flat_map(|p| &p.buttons).chain(&config.actions);
        for button in buttons {
            if let Action::Keys(keys) = &button.action {
                assert!(layout.parse(keys).is_some(), "{keys}");
            }
        }
    }
}
