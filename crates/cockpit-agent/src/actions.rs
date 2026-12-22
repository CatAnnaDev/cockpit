use std::ffi::{c_char, c_int, c_void};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::mpsc::Sender;
use std::thread;
use std::time::Duration;

use cockpit_proto::{Action, Channel, Hold, SoundAction, SystemAction, ToPhone};

use crate::keyboard::{self, Layout};
use crate::lamps::LampCommand;
use crate::{audio, media};

const VOLUME_STEP: f32 = 0.06;
const STEPS: usize = 64;
const LONGEST_WAIT: u16 = 10_000;
const TOGGLE_DARK_MODE: &str = "tell application \"System Events\" to tell appearance \
    preferences to set dark mode to not dark mode";

unsafe extern "C" {
    fn dlopen(path: *const c_char, mode: c_int) -> *mut c_void;
    fn dlsym(library: *mut c_void, name: *const c_char) -> *mut c_void;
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

fn open(target: &str) -> Result<(), String> {
    let target = target.trim();
    if let Some(rest) = target.strip_prefix("~/") {
        let home = std::env::var("HOME").map_err(|error| error.to_string())?;
        return spawn("/usr/bin/open", &["--", &format!("{home}/{rest}")]);
    }
    if target.contains("://") || target.starts_with('/') {
        return spawn("/usr/bin/open", &["--", target]);
    }
    spawn("/usr/bin/open", &["-a", target])
}

#[derive(Clone)]
pub struct Actions {
    layout: Arc<Layout>,
    lamps: Sender<LampCommand>,
    phone: Sender<ToPhone>,
}

pub fn chosen(action: &Action, hold: Option<&Hold>, is_held: bool) -> Result<Action, String> {
    match (is_held, hold) {
        (false, _) => Ok(action.clone()),
        (true, Some(Hold::Action(action))) => Ok(action.clone()),
        (true, _) => Err("Nothing to do on a long press".into()),
    }
}

fn authorize_keyboard() -> Result<(), String> {
    keyboard::is_authorized()
        .then_some(())
        .ok_or_else(|| "Allow cockpit in Accessibility on the Mac".into())
}

fn change_sound(action: SoundAction) -> Result<(), String> {
    let channel = if action == SoundAction::MicMute { Channel::Input } else { Channel::Output };
    let audio = audio::snapshot();
    let device = if channel == Channel::Input { audio.input } else { audio.output };
    let is_done = match action {
        SoundAction::Up | SoundAction::Down => {
            let step = if action == SoundAction::Up { VOLUME_STEP } else { -VOLUME_STEP };
            device.level.is_some_and(|level| audio::set_level(channel, level + step))
        }
        SoundAction::Mute | SoundAction::MicMute => {
            device.muted.is_some_and(|muted| audio::set_muted(channel, !muted))
        }
    };
    is_done.then_some(()).ok_or_else(|| format!("macOS cannot change {}", device.name))
}

impl Actions {
    pub fn new(lamps: Sender<LampCommand>, phone: Sender<ToPhone>) -> Self {
        Self { layout: Arc::new(Layout::current()), lamps, phone }
    }

    pub fn perform(&self, action: Result<Action, String>) {
        let result = action.and_then(|action| match action {
            Action::Steps(steps) => {
                let actions = self.clone();
                thread::spawn(move || {
                    let result =
                        steps.iter().take(STEPS).try_for_each(|step| actions.execute(step));
                    actions.report(result);
                });
                Ok(())
            }
            action => self.execute(&action),
        });
        self.report(result);
    }

    fn report(&self, result: Result<(), String>) {
        if let Err(reason) = result {
            let _ = self.phone.send(ToPhone::Notice(reason));
        }
    }

    fn execute(&self, action: &Action) -> Result<(), String> {
        match action {
            Action::Keys(keys) => {
                let shortcut =
                    self.layout.parse(keys).ok_or_else(|| format!("Unknown shortcut: {keys}"))?;
                authorize_keyboard()?;
                keyboard::send(shortcut);
                Ok(())
            }
            Action::Type(text) => {
                authorize_keyboard()?;
                keyboard::type_text(text);
                Ok(())
            }
            Action::Run(script) => spawn("/bin/zsh", &["-lc", script]),
            Action::Open(target) => open(target),
            Action::Shortcut(name) => spawn("/usr/bin/shortcuts", &["run", "--", name]),
            Action::Media(command) => {
                media::control(*command);
                Ok(())
            }
            Action::Sound(sound) => change_sound(*sound),
            Action::Lamps(lamps) => {
                self.lamps.send(LampCommand::All(*lamps)).map_err(|_| "Lamps are unavailable".into())
            }
            Action::Wait(milliseconds) => {
                thread::sleep(Duration::from_millis((*milliseconds).min(LONGEST_WAIT).into()));
                Ok(())
            }
            Action::System(system) => match system {
                SystemAction::Lock => lock_screen(),
                SystemAction::Sleep => spawn("/usr/bin/pmset", &["sleepnow"]),
                SystemAction::DisplayOff => spawn("/usr/bin/pmset", &["displaysleepnow"]),
                SystemAction::ScreenSaver => spawn("/usr/bin/open", &["-a", "ScreenSaverEngine"]),
                SystemAction::MissionControl => {
                    spawn("/usr/bin/open", &["-a", "Mission Control"])
                }
                SystemAction::DarkMode => spawn("/usr/bin/osascript", &["-e", TOGGLE_DARK_MODE]),
            },
            Action::Page(_) => Err("Page buttons only work outside the macropad".into()),
            Action::Steps(_) => Err("Steps cannot contain other steps".into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use cockpit_config::Config;

    use super::*;


    #[test]
    fn default_shortcuts_exist_on_the_current_layout() {
        let config: Config = toml::from_str(cockpit_config::DEFAULT_CONFIG).unwrap();
        let layout = Layout::current();
        let buttons = config.profiles.iter().flat_map(|p| &p.buttons).chain(&config.actions);
        for button in buttons {
            if let Action::Keys(keys) = &button.action {
                assert!(layout.parse(&keys).is_some(), "{keys}");
            }
        }
    }
}
