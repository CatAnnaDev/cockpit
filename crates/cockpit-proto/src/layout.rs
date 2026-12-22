use serde::{Deserialize, Serialize};

use crate::{Channel, Icon, Look, MediaCommand};

pub const SCREEN: (u16, u16) = (736, 414);
pub const MAX_PAGES: usize = 12;
pub const MAX_WIDGETS: usize = 64;
pub const SCALES: (f32, f32) = (0.6, 3.0);
const SMALLEST: u16 = 20;

pub type Rgb = [u8; 3];

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Area {
    pub x: u16,
    pub y: u16,
    pub w: u16,
    pub h: u16,
}

impl Area {
    pub const fn new(x: u16, y: u16, w: u16, h: u16) -> Self {
        Self { x, y, w, h }
    }

    pub fn fitted(self) -> Self {
        let w = self.w.clamp(SMALLEST, SCREEN.0);
        let h = self.h.clamp(SMALLEST, SCREEN.1);
        Self { x: self.x.min(SCREEN.0 - w), y: self.y.min(SCREEN.1 - h), w, h }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Theme {
    pub background: Rgb,
    pub panel: Rgb,
    pub raised: Rgb,
    pub text: Rgb,
    pub muted: Rgb,
    pub accent: Rgb,
    pub secondary: Rgb,
    pub radius: f32,
}

impl Default for Theme {
    fn default() -> Self {
        Self {
            background: [6, 8, 10],
            panel: [0x11, 0x16, 0x1c],
            raised: [0x1d, 0x25, 0x2e],
            text: [0xe9, 0xed, 0xf0],
            muted: [0x84, 0x91, 0x9e],
            accent: [0xff, 0xb2, 0x24],
            secondary: [0x43, 0xc6, 0xb9],
            radius: 8.0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SystemAction {
    Lock,
    Sleep,
    DisplayOff,
    ScreenSaver,
    MissionControl,
    DarkMode,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SoundAction {
    Up,
    Down,
    Mute,
    MicMute,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LampAction {
    Toggle,
    On,
    Off,
    Brighter,
    Dimmer,
    Look(Look),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Hold {
    Repeat,
    Action(Action),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Action {
    Keys(String),
    Run(String),
    Open(String),
    System(SystemAction),
    Page(u8),
    Type(String),
    Shortcut(String),
    Media(MediaCommand),
    Sound(SoundAction),
    Lamps(LampAction),
    Wait(u16),
    Steps(Vec<Action>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Metric {
    Processor,
    Gpu,
    Memory,
    Network,
    Disk,
    Temperature,
    Power,
    Fan,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MetricStyle {
    #[default]
    Graph,
    Bar,
    Ring,
    Number,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TextSize {
    Small,
    #[default]
    Body,
    Title,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    Host,
    Power,
    Processor { graph: bool, cores: bool },
    Metric {
        metric: Metric,
        #[serde(default)]
        style: MetricStyle,
    },
    Processes,
    Build { always: bool },
    Lamps,
    Looks { targets: bool, colors: bool, whites: bool, scenes: bool },
    Player { artwork: bool, buttons: bool },
    Volume { channel: Channel },
    Video { speeds: bool, windows: bool },
    Tabs,
    Profile { title: bool, columns: u8 },
    Actions { columns: u8 },
    Button {
        label: String,
        action: Action,
        #[serde(default)]
        icon: Option<Icon>,
        #[serde(default)]
        hold: Option<Hold>,
    },
    Text { text: String, size: TextSize, centered: bool },
    Command { label: String, script: String, seconds: u16, size: TextSize },
}

impl Kind {
    pub fn has_panel(&self) -> bool {
        !matches!(
            self,
            Self::Host
                | Self::Power
                | Self::Build { .. }
                | Self::Lamps
                | Self::Profile { .. }
                | Self::Actions { .. }
                | Self::Button { .. }
                | Self::Text { .. }
        )
    }

    pub fn watches_safari(&self) -> bool {
        matches!(self, Self::Video { .. } | Self::Tabs)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Widget {
    pub area: Area,
    pub kind: Kind,
    #[serde(default = "one")]
    pub scale: f32,
    #[serde(default)]
    pub panel: bool,
    #[serde(default)]
    pub accent: Option<Rgb>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub fill: Option<Rgb>,
    #[serde(default)]
    pub ink: Option<Rgb>,
    #[serde(default)]
    pub border: Option<Rgb>,
    #[serde(default)]
    pub radius: Option<f32>,
    #[serde(default)]
    pub hidden: bool,
    #[serde(default)]
    pub locked: bool,
}

fn one() -> f32 {
    1.0
}

impl Action {
    pub fn visit(&mut self, visitor: &mut impl FnMut(&mut Self)) {
        visitor(self);
        if let Self::Steps(steps) = self {
            for step in steps {
                step.visit(visitor);
            }
        }
    }
}

impl Kind {
    pub fn visit_actions(&mut self, visitor: &mut impl FnMut(&mut Action)) {
        if let Self::Button { action, hold, .. } = self {
            action.visit(visitor);
            if let Some(Hold::Action(held)) = hold {
                held.visit(visitor);
            }
        }
    }
}

impl Widget {
    pub fn new(area: Area, kind: Kind) -> Self {
        Self {
            area,
            panel: kind.has_panel(),
            kind,
            scale: 1.0,
            accent: None,
            title: None,
            fill: None,
            ink: None,
            border: None,
            radius: None,
            hidden: false,
            locked: false,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Page {
    pub name: String,
    #[serde(default)]
    pub widgets: Vec<Widget>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Layout {
    #[serde(default)]
    pub theme: Theme,
    #[serde(default)]
    pub header: bool,
    pub pages: Vec<Page>,
}

impl Default for Layout {
    fn default() -> Self {
        Self::classic()
    }
}

impl Page {
    fn new(name: &str, widgets: impl IntoIterator<Item = (Area, Kind)>) -> Self {
        let widgets = widgets.into_iter().map(|(area, kind)| Widget::new(area, kind)).collect();
        Self { name: name.into(), widgets }
    }

    pub fn system() -> Self {
        let metric = |metric| Kind::Metric { metric, style: MetricStyle::Graph };
        Self::new(
            "System",
            [
                (Area::new(14, 42, 452, 186), Kind::Processor { graph: true, cores: true }),
                (Area::new(14, 236, 222, 78), metric(Metric::Gpu)),
                (Area::new(244, 236, 222, 78), metric(Metric::Memory)),
                (Area::new(14, 322, 222, 78), metric(Metric::Network)),
                (Area::new(244, 322, 222, 78), metric(Metric::Disk)),
                (Area::new(14, 236, 452, 164), Kind::Build { always: false }),
                (Area::new(474, 42, 248, 250), Kind::Processes),
                (Area::new(474, 300, 248, 100), Kind::Lamps),
            ],
        )
    }

    pub fn media() -> Self {
        Self::new(
            "Media",
            [
                (Area::new(14, 42, 708, 260), Kind::Player { artwork: true, buttons: true }),
                (Area::new(14, 310, 350, 90), Kind::Volume { channel: Channel::Output }),
                (Area::new(372, 310, 350, 90), Kind::Volume { channel: Channel::Input }),
            ],
        )
    }

    pub fn safari() -> Self {
        Self::new(
            "Safari",
            [
                (Area::new(14, 42, 436, 358), Kind::Video { speeds: true, windows: true }),
                (Area::new(458, 42, 264, 358), Kind::Tabs),
            ],
        )
    }

    pub fn macropad() -> Self {
        let label = Kind::Text { text: "Mac".into(), size: TextSize::Body, centered: false };
        Self::new(
            "Macropad",
            [
                (Area::new(14, 42, 708, 266), Kind::Profile { title: true, columns: 4 }),
                (Area::new(14, 308, 708, 20), label),
                (Area::new(14, 330, 708, 70), Kind::Actions { columns: 0 }),
            ],
        )
    }

    pub fn home() -> Self {
        let looks = Kind::Looks { targets: true, colors: true, whites: true, scenes: true };
        Self::new(
            "Home",
            [(Area::new(14, 42, 240, 358), Kind::Lamps), (Area::new(262, 42, 460, 358), looks)],
        )
    }
}

impl Layout {
    pub fn classic() -> Self {
        Self {
            theme: Theme::default(),
            header: true,
            pages: vec![
                Page::system(),
                Page::media(),
                Page::safari(),
                Page::macropad(),
                Page::home(),
            ],
        }
    }

    pub fn sanitized(mut self) -> Self {
        self.pages.truncate(MAX_PAGES);
        if self.pages.is_empty() {
            self.pages.push(Page { name: "Page 1".into(), widgets: Vec::new() });
        }
        for page in &mut self.pages {
            page.widgets.truncate(MAX_WIDGETS);
            for widget in &mut page.widgets {
                widget.area = widget.area.fitted();
                widget.scale = if widget.scale.is_finite() {
                    widget.scale.clamp(SCALES.0, SCALES.1)
                } else {
                    1.0
                };
                widget.radius = widget
                    .radius
                    .filter(|radius| radius.is_finite())
                    .map(|radius| radius.clamp(0.0, 200.0));
            }
        }
        let radius = self.theme.radius;
        self.theme.radius = if radius.is_finite() { radius.clamp(0.0, 40.0) } else { 8.0 };
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hostile_layouts_are_brought_back_on_screen() {
        let mut layout = Layout::classic();
        layout.pages.clear();
        layout.theme.radius = f32::NAN;
        let layout = layout.sanitized();
        assert_eq!(layout.pages.len(), 1);
        assert_eq!(layout.theme.radius, 8.0);
        let area = Area::new(900, 65_000, 0, 5_000).fitted();
        assert!(area.x + area.w <= SCREEN.0 && area.y + area.h <= SCREEN.1);
        assert_eq!(area.w, SMALLEST);
    }

    #[test]
    fn layouts_saved_before_the_new_options_still_load() {
        let old = r#"{"header":true,"pages":[{"name":"p","widgets":[
            {"area":{"x":1,"y":2,"w":30,"h":40},"kind":{"metric":{"metric":"gpu","graph":true}},
             "scale":1.0,"panel":true,"accent":null},
            {"area":{"x":1,"y":2,"w":30,"h":40},
             "kind":{"button":{"label":"b","action":{"keys":"cmd+c"}}}}]}]}"#;
        let layout: Layout = serde_json::from_str(old).unwrap();
        let kinds: Vec<_> = layout.pages[0].widgets.iter().map(|widget| &widget.kind).collect();
        let metric = Kind::Metric { metric: Metric::Gpu, style: MetricStyle::Graph };
        assert_eq!(*kinds[0], metric);
        assert!(matches!(kinds[1], Kind::Button { icon: None, hold: None, .. }));
    }

    #[test]
    fn classic_survives_sanitizing_and_the_wire() {
        let layout = Layout::classic();
        assert_eq!(layout.clone().sanitized(), layout);
        let bytes = postcard::to_stdvec(&layout).unwrap();
        assert_eq!(postcard::from_bytes::<Layout>(&bytes).unwrap(), layout);
    }
}
