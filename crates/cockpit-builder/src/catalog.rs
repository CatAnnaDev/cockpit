use cockpit_proto::{
    Action, Channel, Icon, Kind, LampAction, MediaCommand, Metric, MetricStyle, Page, SoundAction,
    SystemAction, TextSize,
};

pub struct Entry {
    pub name: &'static str,
    pub size: (u16, u16),
    pub kind: fn() -> Kind,
}

const fn entry(name: &'static str, size: (u16, u16), kind: fn() -> Kind) -> Entry {
    Entry { name, size, kind }
}

const SYSTEM: &[Entry] = &[
    entry("Processor", (452, 186), || Kind::Processor { graph: true, cores: true }),
    entry("Processor, small", (222, 78), || metric(Metric::Processor)),
    entry("GPU", (222, 78), || metric(Metric::Gpu)),
    entry("Memory", (222, 78), || metric(Metric::Memory)),
    entry("Network", (222, 78), || metric(Metric::Network)),
    entry("Disk", (222, 78), || metric(Metric::Disk)),
    entry("Temperature", (222, 78), || metric(Metric::Temperature)),
    entry("Power", (222, 78), || metric(Metric::Power)),
    entry("Fan", (222, 78), || metric(Metric::Fan)),
    entry("Processes", (248, 250), || Kind::Processes),
    entry("Cargo build", (452, 164), || Kind::Build { always: true }),
    entry("Mac name", (260, 34), || Kind::Host),
    entry("Power and fan", (360, 34), || Kind::Power),
];
const MEDIA: &[Entry] = &[
    entry("Player", (460, 230), || Kind::Player { artwork: true, buttons: true }),
    entry("Sound volume", (350, 90), || Kind::Volume { channel: Channel::Output }),
    entry("Mic volume", (350, 90), || Kind::Volume { channel: Channel::Input }),
    entry("Safari video", (436, 358), || Kind::Video { speeds: true, windows: true }),
    entry("Safari tabs", (264, 358), || Kind::Tabs),
];
const HOME: &[Entry] = &[
    entry("Lamps", (248, 100), || Kind::Lamps),
    entry("Colors and scenes", (460, 358), || Kind::Looks {
        targets: true,
        colors: true,
        whites: true,
        scenes: true,
    }),
];
const CUSTOM: &[Entry] = &[
    entry("Button", (171, 112), || Kind::Button {
        label: "Button".into(),
        action: Action::Keys("cmd+c".into()),
        icon: None,
        hold: None,
    }),
    entry("App shortcuts", (460, 266), || Kind::Profile { title: true, columns: 0 }),
    entry("Mac actions", (460, 70), || Kind::Actions { columns: 0 }),
    entry("Text", (200, 34), || Kind::Text {
        text: "Text".into(),
        size: TextSize::Title,
        centered: false,
    }),
    entry("Command output", (222, 78), || Kind::Command {
        label: "Uptime".into(),
        script: "uptime | sed 's/.*up //; s/,.*//'".into(),
        seconds: 30,
        size: TextSize::Title,
    }),
];

pub const GROUPS: [(&str, &[Entry]); 4] =
    [("System", SYSTEM), ("Media", MEDIA), ("Lamps", HOME), ("Custom", CUSTOM)];

pub const PAGES: [(&str, fn() -> Page); 5] = [
    ("System", Page::system),
    ("Media", Page::media),
    ("Safari", Page::safari),
    ("Macropad", Page::macropad),
    ("Home", Page::home),
];

pub struct Ready {
    pub label: &'static str,
    pub icon: Icon,
    pub action: fn() -> Action,
}

const fn ready(label: &'static str, icon: Icon, action: fn() -> Action) -> Ready {
    Ready { label, icon, action }
}

macro_rules! keys {
    ($keys:literal) => {
        || Action::Keys($keys.into())
    };
}

pub const READY: [(&str, &[Ready]); 6] = [
    ("Editing", &[
        ready("Copy", Icon::Copy, keys!("cmd+c")),
        ready("Paste", Icon::Paste, keys!("cmd+v")),
        ready("Cut", Icon::Cut, keys!("cmd+x")),
        ready("Undo", Icon::Undo, keys!("cmd+z")),
        ready("Redo", Icon::Redo, keys!("cmd+shift+z")),
        ready("Save", Icon::Save, keys!("cmd+s")),
        ready("Select all", Icon::Grid, keys!("cmd+a")),
        ready("Find", Icon::Search, keys!("cmd+f")),
        ready("Paste twice", Icon::Paste, || {
            Action::Steps(vec![
                Action::Keys("cmd+v".into()),
                Action::Wait(150),
                Action::Keys("cmd+v".into()),
            ])
        }),
    ]),
    ("Windows", &[
        ready("New tab", Icon::Plus, keys!("cmd+t")),
        ready("Close", Icon::Close, keys!("cmd+w")),
        ready("Minimize", Icon::Minus, keys!("cmd+m")),
        ready("Fullscreen", Icon::Screen, keys!("ctrl+cmd+f")),
        ready("Next app", Icon::Right, keys!("cmd+tab")),
        ready("Left space", Icon::Left, keys!("ctrl+left")),
        ready("Right space", Icon::Right, keys!("ctrl+right")),
        ready("Mission Control", Icon::Window, || Action::System(SystemAction::MissionControl)),
        ready("Spotlight", Icon::Search, keys!("cmd+space")),
    ]),
    ("Mac", &[
        ready("Lock", Icon::Lock, || Action::System(SystemAction::Lock)),
        ready("Sleep", Icon::Moon, || Action::System(SystemAction::Sleep)),
        ready("Display off", Icon::Screen, || Action::System(SystemAction::DisplayOff)),
        ready("Screen saver", Icon::Star, || Action::System(SystemAction::ScreenSaver)),
        ready("Dark mode", Icon::Sun, || Action::System(SystemAction::DarkMode)),
        ready("Screenshot", Icon::Camera, keys!("cmd+shift+3")),
        ready("Capture area", Icon::Cut, keys!("cmd+shift+4")),
        ready("Record screen", Icon::Video, keys!("cmd+shift+5")),
        ready("Downloads", Icon::Folder, || Action::Open("~/Downloads".into())),
    ]),
    ("Music and sound", &[
        ready("Play / pause", Icon::Play, || Action::Media(MediaCommand::Toggle)),
        ready("Next", Icon::Next, || Action::Media(MediaCommand::Next)),
        ready("Previous", Icon::Previous, || Action::Media(MediaCommand::Previous)),
        ready("Volume up", Icon::Volume, || Action::Sound(SoundAction::Up)),
        ready("Volume down", Icon::Minus, || Action::Sound(SoundAction::Down)),
        ready("Mute", Icon::Mute, || Action::Sound(SoundAction::Mute)),
        ready("Mute mic", Icon::MicOff, || Action::Sound(SoundAction::MicMute)),
    ]),
    ("Lamps", &[
        ready("Lamps", Icon::Lamp, || Action::Lamps(LampAction::Toggle)),
        ready("Lamps on", Icon::Sun, || Action::Lamps(LampAction::On)),
        ready("Lamps off", Icon::Moon, || Action::Lamps(LampAction::Off)),
        ready("Brighter", Icon::Plus, || Action::Lamps(LampAction::Brighter)),
        ready("Dimmer", Icon::Minus, || Action::Lamps(LampAction::Dimmer)),
    ]),
    ("Apps", &[
        ready("Safari", Icon::Globe, || Action::Open("Safari".into())),
        ready("Mail", Icon::Mail, || Action::Open("Mail".into())),
        ready("Messages", Icon::Chat, || Action::Open("Messages".into())),
        ready("Notes", Icon::Edit, || Action::Open("Notes".into())),
        ready("Terminal", Icon::Terminal, || Action::Open("Terminal".into())),
        ready("Settings", Icon::Gear, || Action::Open("System Settings".into())),
    ]),
];

fn metric(metric: Metric) -> Kind {
    Kind::Metric { metric, style: MetricStyle::Graph }
}

pub fn describe(kind: &Kind) -> String {
    let name = match kind {
        Kind::Host => "Mac name",
        Kind::Power => "Power and fan",
        Kind::Processor { .. } => "Processor",
        Kind::Metric { metric, .. } => match metric {
            Metric::Processor => "Processor, small",
            Metric::Gpu => "GPU",
            Metric::Memory => "Memory",
            Metric::Network => "Network",
            Metric::Disk => "Disk",
            Metric::Temperature => "Temperature",
            Metric::Power => "Power",
            Metric::Fan => "Fan",
        },
        Kind::Processes => "Processes",
        Kind::Build { .. } => "Cargo build",
        Kind::Lamps => "Lamps",
        Kind::Looks { .. } => "Colors and scenes",
        Kind::Player { .. } => "Player",
        Kind::Volume { channel: Channel::Output } => "Sound volume",
        Kind::Volume { channel: Channel::Input } => "Mic volume",
        Kind::Video { .. } => "Safari video",
        Kind::Tabs => "Safari tabs",
        Kind::Profile { .. } => "App shortcuts",
        Kind::Actions { .. } => "Mac actions",
        Kind::Button { label, icon, .. } => {
            let name = if label.is_empty() { icon.map_or("", Icon::name) } else { label };
            return format!("Button: {name}");
        }
        Kind::Text { text, .. } => {
            return format!("Text: {}", text.lines().next().unwrap_or_default());
        }
        Kind::Command { label, .. } => return format!("Command: {label}"),
    };
    name.into()
}
