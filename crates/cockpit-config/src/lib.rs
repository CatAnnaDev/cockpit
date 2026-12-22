mod presets;
mod script;

use std::fs;
use std::path::{Path, PathBuf};

use cockpit_proto::{Action, Hold, HoldMode, Icon, KeyCap, Layout, Rgb};
use serde::{Deserialize, Serialize};

pub use presets::{Preset, built_in, delete_preset, load_preset, save_preset, saved_presets};
pub use script::run_script;

pub const DEFAULT_CONFIG: &str = include_str!("default-config.toml");
pub const BUTTONS: usize = 24;
pub const ACTIONS: usize = 12;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Button {
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<Icon>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<Rgb>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hold: Option<Hold>,
    #[serde(flatten)]
    pub action: Action,
}

pub fn suggested_icon(label: &str) -> Option<Icon> {
    Some(match label.to_lowercase().as_str() {
        "lock" => Icon::Lock,
        "display off" => Icon::Screen,
        "sleep" => Icon::Moon,
        "screenshot" => Icon::Camera,
        "downloads" => Icon::Folder,
        "copy" => Icon::Copy,
        "paste" => Icon::Paste,
        "cut" => Icon::Cut,
        "undo" | "reopen tab" => Icon::Undo,
        "redo" => Icon::Redo,
        "save" => Icon::Save,
        "spotlight" | "find" | "go to" | "search all" => Icon::Search,
        "mission control" | "new window" => Icon::Window,
        "left space" | "back" => Icon::Left,
        "right space" | "forward" => Icon::Right,
        "new tab" => Icon::Plus,
        "interrupt" | "stop" => Icon::Close,
        "clear" => Icon::Trash,
        "history" => Icon::Clock,
        "enter" | "mark read" | "test" => Icon::Check,
        "reload" => Icon::Refresh,
        "address" => Icon::Globe,
        "private window" => Icon::Eye,
        "mic" => Icon::Mic,
        "deafen" => Icon::Mute,
        "run" => Icon::Play,
        "debug" => Icon::Bug,
        "build" => Icon::Gear,
        "format" => Icon::Code,
        "rename" => Icon::Edit,
        "terminal" | "commands" => Icon::Terminal,
        "file" => Icon::File,
        "sidebar" => Icon::Grid,
        _ => return None,
    })
}

impl Button {
    pub fn new(label: &str, icon: Option<Icon>, action: Action) -> Self {
        Self { label: label.into(), icon, color: None, hold: None, action }
    }

    pub fn cap(&self) -> KeyCap {
        KeyCap {
            label: self.label.clone(),
            icon: self.icon,
            color: self.color,
            hold: HoldMode::from(self.hold.as_ref()),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Profile {
    pub name: String,
    #[serde(default)]
    pub apps: Vec<String>,
    #[serde(default)]
    pub buttons: Vec<Button>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Config {
    #[serde(default)]
    pub lamp_alert_on_failed_build: bool,
    #[serde(default)]
    pub actions: Vec<Button>,
    #[serde(default)]
    pub profiles: Vec<Profile>,
}

pub fn folder() -> PathBuf {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    home.join(".config/cockpit")
}

pub fn config_path() -> PathBuf {
    folder().join("config.toml")
}

pub fn layout_path() -> PathBuf {
    folder().join("layout.json")
}

pub fn write_atomically(path: &Path, text: &str) -> Result<(), String> {
    let write = || {
        if let Some(folder) = path.parent() {
            fs::create_dir_all(folder)?;
        }
        let temporary = path.with_extension(format!("{}.tmp", std::process::id()));
        fs::write(&temporary, text)?;
        fs::rename(&temporary, path)
    };
    write().map_err(|error| format!("{}: {error}", path.display()))
}

fn read(path: &Path) -> Result<String, String> {
    fs::read_to_string(path).map_err(|error| format!("{}: {error}", path.display()))
}

pub fn load_config(path: &Path) -> Result<Config, String> {
    if !path.exists() {
        write_atomically(path, DEFAULT_CONFIG)?;
    }
    toml::from_str(&read(path)?).map_err(|error| format!("config.toml: {}", error.message()))
}

pub fn save_config(path: &Path, config: &Config) -> Result<(), String> {
    let text = toml::to_string_pretty(config).map_err(|error| error.to_string())?;
    write_atomically(path, &text)
}

pub fn load_layout(path: &Path) -> Result<Layout, String> {
    if !path.exists() {
        return Ok(Layout::classic());
    }
    serde_json::from_str::<Layout>(&read(path)?)
        .map(Layout::sanitized)
        .map_err(|error| format!("{}: {error}", path.file_name().unwrap_or_default().display()))
}

pub fn save_layout(path: &Path, layout: &Layout) -> Result<(), String> {
    let text = serde_json::to_string_pretty(layout).map_err(|error| error.to_string())?;
    write_atomically(path, &text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_config_survives_saving() {
        let config: Config = toml::from_str(DEFAULT_CONFIG).unwrap();
        assert!(config.lamp_alert_on_failed_build);
        assert!(config.actions.len() <= ACTIONS);
        assert!(config.profiles.iter().all(|profile| profile.buttons.len() <= BUTTONS));
        assert_eq!(config.profiles.iter().filter(|p| p.apps.is_empty()).count(), 1);
        let text = toml::to_string_pretty(&config).unwrap();
        assert_eq!(toml::from_str::<Config>(&text).unwrap(), config);
    }

    #[test]
    fn every_kind_of_button_survives_saving() {
        use cockpit_proto::{LampAction, Look, MediaCommand, SoundAction, SystemAction};
        let steps = vec![Action::Keys("cmd+c".into()), Action::Wait(200), Action::Type("a".into())];
        let actions = [
            Action::Steps(steps),
            Action::Sound(SoundAction::MicMute),
            Action::Media(MediaCommand::Toggle),
            Action::Lamps(LampAction::Look(Look::Color([1, 2, 3]))),
            Action::Lamps(LampAction::Toggle),
            Action::System(SystemAction::DarkMode),
            Action::Shortcut("Focus".into()),
        ];
        let buttons = actions.iter().map(|action| Button {
            color: Some([9, 8, 7]),
            hold: Some(Hold::Action(action.clone())),
            ..Button::new("b", Some(Icon::MicOff), action.clone())
        });
        let mut repeated = Button::new("r", None, Action::Keys("up".into()));
        repeated.hold = Some(Hold::Repeat);
        let config =
            Config { actions: buttons.chain([repeated]).collect(), ..Config::default() };
        let text = toml::to_string_pretty(&config).unwrap();
        assert_eq!(toml::from_str::<Config>(&text).unwrap(), config);
    }

    #[test]
    fn every_built_in_preset_fits_the_screen_and_survives_saving() {
        for Preset { name, layout } in built_in() {
            assert_eq!(layout.clone().sanitized(), layout, "{name}");
            let text = serde_json::to_string(&layout).unwrap();
            assert_eq!(serde_json::from_str::<Layout>(&text).unwrap(), layout, "{name}");
        }
    }

    #[test]
    fn saved_layouts_load_back_and_broken_ones_are_reported() {
        let folder = std::env::temp_dir().join(format!("cockpit-test-{}", std::process::id()));
        let path = folder.join("layout.json");
        assert_eq!(load_layout(&path).unwrap(), Layout::classic());
        let mut layout = Layout::classic();
        layout.pages.truncate(2);
        save_layout(&path, &layout).unwrap();
        assert_eq!(load_layout(&path).unwrap(), layout);
        write_atomically(&path, "{").unwrap();
        assert!(load_layout(&path).is_err());
        fs::remove_dir_all(folder).unwrap();
    }
}
