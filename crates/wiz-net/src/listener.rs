use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::time::Duration;

use serde_json::json;
use wiz_proto::{PilotState, Request, Response, WIZ_PORT};

use crate::Result;

pub struct PushListener {
    socket: UdpSocket,
    phone_ip: Ipv4Addr,
    port: u16,
}

impl PushListener {
    pub fn bind(phone_ip: Ipv4Addr) -> Result<Self> {
        let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))?;
        socket.set_broadcast(true)?;
        socket.set_read_timeout(Some(Duration::from_millis(200)))?;
        let port = socket.local_addr()?.port();
        Ok(Self { socket, phone_ip, port })
    }

    pub fn register(&self, device_ip: IpAddr) -> Result<()> {
        let params = json!({
            "phoneMac": "000000000000",
            "register": true,
            "phoneIp": self.phone_ip.to_string(),
            "id": self.port,
        });
        let bytes = Request::new("registration", params).to_bytes();
        self.socket.send_to(&bytes, SocketAddr::new(device_ip, WIZ_PORT))?;
        Ok(())
    }

    pub fn poll(&self) -> Result<Option<(IpAddr, PilotState)>> {
        let mut buf = [0u8; 2048];
        match self.socket.recv_from(&mut buf) {
            Ok((n, from)) => {
                let Ok(resp) = serde_json::from_slice::<Response>(&buf[..n]) else {
                    return Ok(None);
                };
                if resp.method != "syncPilot" {
                    return Ok(None);
                }
                let state: PilotState = resp.parse().unwrap_or_default();
                Ok(Some((from.ip(), state)))
            }
            Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {
                Ok(None)
            }
            Err(e) => Err(e.into()),
        }
    }
}
