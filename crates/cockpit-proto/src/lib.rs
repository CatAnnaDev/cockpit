mod icon;
mod layout;
mod secure;

use std::io::{self, Read, Write};
use std::net::Ipv4Addr;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

pub const PORT: u16 = 7878;
pub use icon::Icon;
pub use layout::{
    Action, Area, Hold, Kind, LampAction, Layout, MAX_PAGES, MAX_WIDGETS, Metric, MetricStyle,
    Page, Rgb, SCALES, SCREEN, SoundAction, SystemAction, TextSize, Theme, Widget,
};
pub use secure::{Key, SecureReader, SecureWriter, accept, connect};

pub const WIRELESS_PORT: u16 = 7880;
pub const LAUNCHER_PORT: u16 = 7879;
pub const LAUNCHED: u8 = 0;
pub const VERSION: u16 = 7;
const HEADER: usize = 4;
const MAX_FRAME: usize = 1 << 20;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ToPhone {
    Hello(Host),
    Stats(Stats),
    Thermals(Thermals),
    Processes(Vec<Process>),
    Build(Build),
    Lamps(Vec<Lamp>),
    Media(Option<Media>),
    Artwork(Option<Artwork>),
    Audio(Audio),
    Macros(Macros),
    Notice(String),
    Pair(Key),
    Web(Web),
    Layout { revision: u32, layout: Layout },
    Output { revision: u32, slot: Slot, text: String },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ToMac {
    Ready { version: u16, host: String },
    Kill { pid: i32, started_us: u64, force: bool },
    SetLamp { ip: Ipv4Addr, on: bool, dimming: Option<u8> },
    SetLook { ip: Ipv4Addr, look: Look },
    Media(MediaCommand),
    SetLevel { channel: Channel, level: f32 },
    SetMuted { channel: Channel, muted: bool },
    Press { revision: u32, key: MacroKey, hold: bool },
    Trigger { revision: u32, slot: Slot, hold: bool },
    WatchWeb(bool),
    ShowTab(TabId),
    Video { tab: TabId, command: VideoCommand },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Slot {
    pub page: u8,
    pub widget: u8,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TabId {
    pub window: u32,
    pub index: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum VideoCommand {
    Toggle,
    Seek(f64),
    Volume(f32),
    Muted(bool),
    Speed(f32),
    PictureInPicture,
    Fullscreen,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WebAccess {
    #[default]
    Closed,
    Denied,
    Unscripted,
    Full,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Tab {
    pub id: TabId,
    pub title: String,
    pub site: String,
    pub active: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Video {
    pub tab: TabId,
    pub title: String,
    pub site: String,
    pub playing: bool,
    pub elapsed: f64,
    pub duration: f64,
    pub volume: f32,
    pub muted: bool,
    pub speed: f32,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Web {
    pub access: WebAccess,
    pub tabs: Vec<Tab>,
    pub video: Option<Video>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Look {
    Color([u8; 3]),
    White(u16),
    Scene(u16),
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MediaCommand {
    Toggle,
    Next,
    Previous,
    Shuffle,
    Repeat,
    Seek(f64),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Channel {
    Output,
    Input,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MacroKey {
    Button(u8),
    Action(u8),
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Media {
    pub application: String,
    pub title: String,
    pub artist: String,
    pub playing: bool,
    pub elapsed: f64,
    pub duration: f64,
    pub rate: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Artwork {
    pub side: u16,
    pub rgba: Vec<u8>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct AudioDevice {
    pub name: String,
    pub level: Option<f32>,
    pub muted: Option<bool>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Audio {
    pub output: AudioDevice,
    pub input: AudioDevice,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Macros {
    pub revision: u32,
    pub profile: String,
    pub buttons: Vec<KeyCap>,
    pub actions: Vec<KeyCap>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum HoldMode {
    #[default]
    None,
    Once,
    Repeat,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct KeyCap {
    pub label: String,
    pub icon: Option<Icon>,
    pub color: Option<Rgb>,
    pub hold: HoldMode,
}

impl From<Option<&Hold>> for HoldMode {
    fn from(hold: Option<&Hold>) -> Self {
        match hold {
            None => Self::None,
            Some(Hold::Repeat) => Self::Repeat,
            Some(Hold::Action(_)) => Self::Once,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Host {
    pub version: u16,
    pub name: String,
    pub chip: String,
    pub efficiency_cores: u8,
    pub performance_cores: u8,
    pub memory_bytes: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Stats {
    pub cores: Vec<f32>,
    pub gpu: f32,
    pub memory_used: u64,
    pub swap_used: u64,
    pub net_down: f32,
    pub net_up: f32,
    pub disk_read: f32,
    pub disk_write: f32,
    pub system_watts: Option<f32>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Thermals {
    pub cpu_celsius: Option<f32>,
    pub gpu_celsius: Option<f32>,
    pub gpu_watts: Option<f32>,
    pub fan_rpm: Option<f32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Process {
    pub pid: i32,
    pub started_us: u64,
    pub name: String,
    pub cpu: f32,
    pub memory: u64,
    pub killable: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BuildState {
    Running,
    Succeeded,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Build {
    pub id: u32,
    pub project: String,
    pub command: String,
    pub state: BuildState,
    pub done: u32,
    pub total: u32,
    pub current: String,
    pub errors: u32,
    pub warnings: u32,
    pub first_error: Option<String>,
    pub elapsed_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Lamp {
    pub ip: Ipv4Addr,
    pub on: bool,
    pub dimming: Option<u8>,
    pub look: Option<Look>,
}

fn invalid(error: impl Into<Box<dyn std::error::Error + Send + Sync>>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, error)
}

pub fn write_frame<T: Serialize>(
    writer: &mut impl Write,
    message: &T,
    scratch: &mut Vec<u8>,
) -> io::Result<()> {
    scratch.clear();
    scratch.extend_from_slice(&[0; HEADER]);
    *scratch = postcard::to_extend(message, std::mem::take(scratch)).map_err(invalid)?;
    let length = scratch.len() - HEADER;
    if length > MAX_FRAME {
        return Err(invalid("frame too large"));
    }
    scratch[..HEADER].copy_from_slice(&(length as u32).to_le_bytes());
    writer.write_all(scratch)
}

pub fn read_frame<T: DeserializeOwned>(
    reader: &mut impl Read,
    scratch: &mut Vec<u8>,
) -> io::Result<T> {
    let mut header = [0; HEADER];
    reader.read_exact(&mut header)?;
    let length = u32::from_le_bytes(header) as usize;
    if length > MAX_FRAME {
        return Err(invalid("frame too large"));
    }
    scratch.resize(length, 0);
    reader.read_exact(scratch)?;
    postcard::from_bytes(scratch).map_err(invalid)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_round_trip_back_to_back() {
        let first = ToMac::Kill { pid: 42, started_us: 7, force: false };
        let second = ToMac::SetLamp { ip: Ipv4Addr::new(10, 0, 0, 2), on: true, dimming: Some(60) };
        let (mut wire, mut scratch) = (Vec::new(), Vec::new());
        write_frame(&mut wire, &first, &mut scratch).unwrap();
        write_frame(&mut wire, &second, &mut scratch).unwrap();
        let mut reader = wire.as_slice();
        assert_eq!(read_frame::<ToMac>(&mut reader, &mut scratch).unwrap(), first);
        assert_eq!(read_frame::<ToMac>(&mut reader, &mut scratch).unwrap(), second);
        assert!(reader.is_empty());
    }

    #[test]
    fn oversized_and_truncated_frames_are_rejected() {
        let mut scratch = Vec::new();
        assert!(read_frame::<ToMac>(&mut [0xff; 8].as_slice(), &mut scratch).is_err());
        assert!(read_frame::<ToMac>(&mut [9, 0, 0, 0, 1].as_slice(), &mut scratch).is_err());
    }
}
