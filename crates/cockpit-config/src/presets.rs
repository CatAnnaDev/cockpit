use std::fs;
use std::path::PathBuf;

use cockpit_proto::{
    Action, Area, Channel, Icon, Kind, Layout, Metric, MetricStyle, Page,
    SystemAction, TextSize, Theme, Widget,
};

use crate::{folder, load_layout, save_layout};

pub struct Preset {
    pub name: String,
    pub layout: Layout,
}

fn page(name: &str, widgets: Vec<Widget>) -> Page {
    Page { name: name.into(), widgets }
}

fn widget(area: (u16, u16, u16, u16), kind: Kind) -> Widget {
    Widget::new(Area::new(area.0, area.1, area.2, area.3), kind)
}

fn metric(metric: Metric) -> Kind {
    Kind::Metric { metric, style: MetricStyle::Graph }
}

fn button(label: &str, icon: Icon, action: Action) -> Kind {
    Kind::Button { label: label.into(), action, icon: Some(icon), hold: None }
}

fn minimal() -> Layout {
    let mut processor = widget((14, 14, 708, 190), Kind::Processor { graph: true, cores: false });
    processor.panel = false;
    let tiles = [
        ((14, 212, 350, 90), Metric::Gpu),
        ((372, 212, 350, 90), Metric::Memory),
        ((14, 310, 350, 90), Metric::Network),
        ((372, 310, 350, 90), Metric::Disk),
    ];
    let mut widgets = vec![processor];
    widgets.extend(tiles.map(|(area, kind)| Widget { panel: false, ..widget(area, metric(kind)) }));
    Layout {
        theme: Theme {
            background: [0; 3],
            accent: [0xe9, 0xed, 0xf0],
            secondary: [0x84, 0x91, 0x9e],
            ..Theme::default()
        },
        header: false,
        pages: vec![page("Overview", widgets)],
    }
}

fn gauges() -> Layout {
    let tiles = [
        (Metric::Processor, MetricStyle::Ring, [0xff, 0xb2, 0x24]),
        (Metric::Gpu, MetricStyle::Ring, [0x7a, 0xa2, 0xff]),
        (Metric::Memory, MetricStyle::Ring, [0x45, 0xc4, 0xb9]),
        (Metric::Temperature, MetricStyle::Ring, [0xff, 0x7a, 0x59]),
        (Metric::Power, MetricStyle::Number, [0xff, 0xb2, 0x24]),
        (Metric::Fan, MetricStyle::Bar, [0x7a, 0xa2, 0xff]),
        (Metric::Network, MetricStyle::Bar, [0xff, 0xb2, 0x24]),
        (Metric::Disk, MetricStyle::Ring, [0xff, 0x7a, 0x59]),
    ];
    let widgets = (0..).zip(tiles).map(|(index, (metric, style, accent)): (u16, _)| {
        let area = if index < 4 {
            (14 + index * 179, 14, 171, 184)
        } else {
            (14 + index % 2 * 358, 206 + (index - 4) / 2 * 99, 350, 91)
        };
        Widget { accent: Some(accent), ..widget(area, Kind::Metric { metric, style }) }
    });
    let pages = vec![page("Gauges", widgets.collect()), Page::macropad()];
    Layout { header: false, pages, ..Layout::classic() }
}

fn developer() -> Layout {
    let load = Kind::Command {
        label: "Load".into(),
        script: "uptime | sed 's/.*averages*: //'".into(),
        seconds: 5,
        size: TextSize::Title,
    };
    let disk = Kind::Command {
        label: "Free space".into(),
        script: "df -h / | awk 'NR==2 {print $4}'".into(),
        seconds: 60,
        size: TextSize::Title,
    };
    let mut theme = Theme::default();
    theme.accent = [0x7a, 0xa2, 0xff];
    Layout {
        theme,
        header: true,
        pages: vec![
            page(
                "Build",
                vec![
                    widget((14, 42, 452, 164), Kind::Build { always: true }),
                    widget((14, 214, 452, 186), Kind::Processor { graph: true, cores: true }),
                    widget((474, 42, 248, 202), Kind::Processes),
                    widget((474, 252, 248, 70), load),
                    widget((474, 330, 248, 70), disk),
                ],
            ),
            Page::macropad(),
            Page::system(),
        ],
    }
}

fn media() -> Layout {
    let mut theme = Theme::default();
    theme.accent = [0xff, 0x5c, 0x8a];
    theme.radius = 14.0;
    Layout {
        theme,
        header: false,
        pages: vec![
            page(
                "Now playing",
                vec![
                    widget((14, 14, 708, 288), Kind::Player { artwork: true, buttons: true }),
                    widget((14, 310, 350, 90), Kind::Volume { channel: Channel::Output }),
                    widget((372, 310, 350, 90), Kind::Volume { channel: Channel::Input }),
                ],
            ),
            page(
                "Safari",
                vec![
                    widget((14, 14, 436, 386), Kind::Video { speeds: true, windows: true }),
                    widget((458, 14, 264, 386), Kind::Tabs),
                ],
            ),
        ],
    }
}

fn control_deck() -> Layout {
    let keys = |label, icon, keys: &str| button(label, icon, Action::Keys(keys.into()));
    let buttons = [
        keys("Copy", Icon::Copy, "cmd+c"),
        keys("Paste", Icon::Paste, "cmd+v"),
        keys("Undo", Icon::Undo, "cmd+z"),
        keys("Save", Icon::Save, "cmd+s"),
        button("Mission Control", Icon::Window, Action::System(SystemAction::MissionControl)),
        keys("Spotlight", Icon::Search, "cmd+space"),
        keys("Screenshot", Icon::Camera, "cmd+shift+4"),
        button("Downloads", Icon::Folder, Action::Open("~/Downloads".into())),
        button("Lock", Icon::Lock, Action::System(SystemAction::Lock)),
        button("Display off", Icon::Screen, Action::System(SystemAction::DisplayOff)),
        button("Sleep", Icon::Moon, Action::System(SystemAction::Sleep)),
        button("App shortcuts", Icon::Grid, Action::Page(2)),
    ];
    let accents = [None, Some([0x43, 0xc6, 0xb9]), Some([0xff, 0xb2, 0x24])];
    let widgets = buttons.into_iter().zip(0_u16..).map(|(kind, index)| {
        let area = (14 + index % 4 * 179, 14 + index / 4 * 131, 171, 123);
        Widget { accent: accents[usize::from(index / 4)], ..widget(area, kind) }
    });
    Layout {
        theme: Theme { radius: 14.0, ..Theme::default() },
        header: false,
        pages: vec![page("Deck", widgets.collect()), Page::macropad()],
    }
}

fn lights() -> Layout {
    let looks = Kind::Looks { targets: true, colors: true, whites: true, scenes: true };
    Layout {
        theme: Theme { radius: 14.0, ..Theme::default() },
        header: false,
        pages: vec![page(
            "Lights",
            vec![widget((14, 14, 200, 386), Kind::Lamps), widget((222, 14, 500, 386), looks)],
        )],
    }
}

pub fn built_in() -> Vec<Preset> {
    let presets = [
        ("Classic", Layout::classic()),
        ("Minimal", minimal()),
        ("Gauges", gauges()),
        ("Developer", developer()),
        ("Media", media()),
        ("Control deck", control_deck()),
        ("Lights", lights()),
    ];
    presets.map(|(name, layout)| Preset { name: name.into(), layout }).into()
}

fn preset_path(name: &str) -> Result<PathBuf, String> {
    let name = name.trim();
    if name.is_empty() || name.starts_with('.') || name.contains(['/', ':', '\0']) {
        return Err("Choose a name without / or :".into());
    }
    Ok(folder().join("presets").join(format!("{name}.json")))
}

pub fn saved_presets() -> Vec<String> {
    let entries = fs::read_dir(folder().join("presets")).into_iter().flatten().flatten();
    let mut names: Vec<_> = entries
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|extension| extension == "json"))
        .filter_map(|path| Some(path.file_stem()?.to_str()?.to_owned()))
        .collect();
    names.sort_unstable_by_key(|name| name.to_lowercase());
    names
}

pub fn save_preset(name: &str, layout: &Layout) -> Result<(), String> {
    save_layout(&preset_path(name)?, layout)
}

pub fn load_preset(name: &str) -> Result<Layout, String> {
    let path = preset_path(name)?;
    if !path.exists() {
        return Err(format!("{name} no longer exists"));
    }
    load_layout(&path)
}

pub fn delete_preset(name: &str) -> Result<(), String> {
    fs::remove_file(preset_path(name)?).map_err(|error| error.to_string())
}
