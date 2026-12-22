use serde::Deserialize;

#[derive(Debug, Clone, Default, Deserialize)]
pub struct SystemConfig {
    #[serde(default)]
    pub mac: Option<String>,
    #[serde(rename = "homeId", default)]
    pub home_id: Option<i64>,
    #[serde(rename = "roomId", default)]
    pub room_id: Option<i64>,
    #[serde(rename = "fwVersion", default)]
    pub fw_version: Option<String>,
    #[serde(rename = "moduleName", default)]
    pub module_name: Option<String>,
    #[serde(rename = "groupId", default)]
    pub group_id: Option<i64>,
    #[serde(default)]
    pub rssi: Option<i32>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct ModelConfig {
    #[serde(rename = "cctRange", default)]
    pub cct_range: Option<Vec<u16>>,
    #[serde(default)]
    pub white_channels: Option<u8>,
    #[serde(default)]
    pub white_to_color_ratio: Option<u8>,
}

impl SystemConfig {
    pub fn module_name(&self) -> &str {
        self.module_name.as_deref().unwrap_or("")
    }

    pub fn supports_rgb(&self) -> bool {
        self.module_name().contains("RGB")
    }

    pub fn supports_tunable_white(&self) -> bool {
        let name = self.module_name();
        name.contains("RGB") || name.contains("TW")
    }

    pub fn is_socket(&self) -> bool {
        self.module_name().contains("SOCKET")
    }
}
