use serde::{Deserialize, Serialize};

use crate::{DIMMING_MAX, DIMMING_MIN, SPEED_MAX, SPEED_MIN, TEMP_MAX_KELVIN, TEMP_MIN_KELVIN};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PilotState {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub state: Option<bool>,

    #[serde(skip_serializing_if = "Option::is_none")]
    pub r: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub g: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub b: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub c: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub w: Option<u8>,

    #[serde(skip_serializing_if = "Option::is_none")]
    pub dimming: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub temp: Option<u16>,
    #[serde(rename = "sceneId", skip_serializing_if = "Option::is_none")]
    pub scene_id: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub speed: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ratio: Option<u8>,

    #[serde(skip_serializing_if = "Option::is_none")]
    pub mac: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rssi: Option<i32>,
    #[serde(rename = "src", skip_serializing_if = "Option::is_none")]
    pub src: Option<String>,
}

impl PilotState {
    pub fn on() -> Self {
        Self { state: Some(true), ..Default::default() }
    }

    pub fn off() -> Self {
        Self { state: Some(false), ..Default::default() }
    }

    pub fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { state: Some(true), r: Some(r), g: Some(g), b: Some(b), ..Default::default() }
    }

    pub fn rgbw(r: u8, g: u8, b: u8, w: u8) -> Self {
        Self { state: Some(true), r: Some(r), g: Some(g), b: Some(b), w: Some(w), ..Default::default() }
    }

    pub fn white(kelvin: u16, dimming: u8) -> Self {
        Self {
            state: Some(true),
            temp: Some(kelvin.clamp(TEMP_MIN_KELVIN, TEMP_MAX_KELVIN)),
            dimming: Some(dimming.clamp(DIMMING_MIN, DIMMING_MAX)),
            ..Default::default()
        }
    }

    pub fn brightness(dimming: u8) -> Self {
        Self {
            state: Some(true),
            dimming: Some(dimming.clamp(DIMMING_MIN, DIMMING_MAX)),
            ..Default::default()
        }
    }

    pub fn scene(id: u16, dimming: Option<u8>, speed: Option<u16>) -> Self {
        Self {
            state: Some(true),
            scene_id: Some(id),
            dimming: dimming.map(|d| d.clamp(DIMMING_MIN, DIMMING_MAX)),
            speed: speed.map(|s| s.clamp(SPEED_MIN, SPEED_MAX)),
            ..Default::default()
        }
    }

    pub fn is_on(&self) -> bool {
        self.state.unwrap_or(false)
    }

    pub fn with_dimming(mut self, dimming: u8) -> Self {
        self.dimming = Some(dimming.clamp(DIMMING_MIN, DIMMING_MAX));
        self
    }
}
