mod config;
mod effect;
mod message;
mod pilot;
mod scene;

pub use config::{ModelConfig, SystemConfig};
pub use effect::{AmbienceSyncParam, ExtendedLightMode, ExtendedStep, PulseParam};
pub use message::{Request, Response, ResponseError};
pub use pilot::PilotState;
pub use scene::Scene;

pub const WIZ_PORT: u16 = 38899;
pub const WIZ_LISTEN_PORT: u16 = 38900;

pub const TEMP_MIN_KELVIN: u16 = 2200;
pub const TEMP_MAX_KELVIN: u16 = 6500;
pub const DIMMING_MIN: u8 = 10;
pub const DIMMING_MAX: u8 = 100;
pub const SPEED_MIN: u16 = 20;
pub const SPEED_MAX: u16 = 200;
