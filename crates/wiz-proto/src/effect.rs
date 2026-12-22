use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PulseParam {
    pub delta: i16,
    pub duration: u16,
}

impl PulseParam {
    pub fn new(delta: i16, duration: u16) -> Self {
        Self { delta, duration }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AmbienceSyncParam {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub r: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub g: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub b: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dimming: Option<u8>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExtendedStep {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cw: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ww: Option<u8>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExtendedLightMode {
    #[serde(rename = "extendedSceneId")]
    pub extended_scene_id: u32,
    pub steps: Vec<ExtendedStep>,
    pub duration: u32,
    pub transition: u32,
}
