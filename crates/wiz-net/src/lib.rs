mod device;
mod discovery;
mod listener;
mod sign;

pub use device::Device;
pub use discovery::{discover, discover_on, local_ipv4, Discovered};
pub use listener::PushListener;
pub use sign::{NoSignature, Signer};

use thiserror::Error;

#[derive(Debug, Error)]
pub enum NetError {
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("json: {0}")]
    Json(#[from] serde_json::Error),
    #[error("timed out waiting for device response")]
    Timeout,
    #[error("device returned error {code}: {message}")]
    Device { code: i64, message: String },
    #[error("no device replied to discovery")]
    NoReply,
}

pub type Result<T> = std::result::Result<T, NetError>;
