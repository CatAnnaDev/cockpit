use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Serialize)]
pub struct Request<'a> {
    pub method: &'a str,
    pub params: Value,
}

impl<'a> Request<'a> {
    pub fn new(method: &'a str, params: Value) -> Self {
        Self { method, params }
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        serde_json::to_vec(self).unwrap_or_default()
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct Response {
    #[serde(default)]
    pub method: String,
    #[serde(default)]
    pub env: Option<String>,
    #[serde(default)]
    pub result: Option<Value>,
    #[serde(default)]
    pub error: Option<ResponseError>,
    #[serde(default)]
    pub params: Option<Value>,
}

impl Response {
    pub fn payload(&self) -> Option<&Value> {
        self.result.as_ref().or(self.params.as_ref())
    }

    pub fn parse<T: for<'de> Deserialize<'de>>(&self) -> Option<T> {
        self.payload()
            .and_then(|v| serde_json::from_value(v.clone()).ok())
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct ResponseError {
    #[serde(default)]
    pub code: i64,
    #[serde(default)]
    pub message: String,
}
