use std::net::{IpAddr, SocketAddr, UdpSocket};
use std::time::Duration;

use serde_json::{Value, json};
use wiz_proto::{ModelConfig, PilotState, Request, Response, SystemConfig, WIZ_PORT};

use crate::sign::{NoSignature, Signer};
use crate::{NetError, Result};

pub struct Device {
    addr: SocketAddr,
    socket: UdpSocket,
    signer: Box<dyn Signer>,
}

impl Device {
    pub fn connect(ip: IpAddr) -> Result<Self> {
        Self::with_timeout(ip, Duration::from_millis(600))
    }

    pub fn with_timeout(ip: IpAddr, timeout: Duration) -> Result<Self> {
        let socket = UdpSocket::bind((IpAddr::from([0, 0, 0, 0]), 0))?;
        socket.set_read_timeout(Some(timeout))?;
        Ok(Self {
            addr: SocketAddr::new(ip, WIZ_PORT),
            socket,
            signer: Box::new(NoSignature),
        })
    }

    pub fn set_signer(&mut self, signer: Box<dyn Signer>) {
        self.signer = signer;
    }

    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    pub fn call(&self, method: &str, params: Value) -> Result<Response> {
        let bytes = self.signer.sign(Request::new(method, params).to_bytes());
        self.socket.send_to(&bytes, self.addr)?;
        let mut buf = [0u8; 2048];
        let (n, _) = self.socket.recv_from(&mut buf).map_err(|e| {
            if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) {
                NetError::Timeout
            } else {
                NetError::Io(e)
            }
        })?;
        let resp: Response = serde_json::from_slice(&buf[..n])?;
        if let Some(err) = &resp.error {
            return Err(NetError::Device { code: err.code, message: err.message.clone() });
        }
        Ok(resp)
    }

    pub fn set_pilot(&self, pilot: &PilotState) -> Result<Response> {
        self.call("setPilot", serde_json::to_value(pilot)?)
    }

    pub fn get_pilot(&self) -> Result<PilotState> {
        let resp = self.call("getPilot", json!({}))?;
        Ok(resp.parse().unwrap_or_default())
    }

    pub fn get_system_config(&self) -> Result<SystemConfig> {
        let resp = self.call("getSystemConfig", json!({}))?;
        Ok(resp.parse().unwrap_or_default())
    }

    pub fn get_model_config(&self) -> Result<ModelConfig> {
        let resp = self.call("getModelConfig", json!({}))?;
        Ok(resp.parse().unwrap_or_default())
    }

    pub fn turn_on(&self) -> Result<Response> {
        self.set_pilot(&PilotState::on())
    }

    pub fn turn_off(&self) -> Result<Response> {
        self.set_pilot(&PilotState::off())
    }

    pub fn reboot(&self) -> Result<Response> {
        self.call("reboot", json!({}))
    }
}
