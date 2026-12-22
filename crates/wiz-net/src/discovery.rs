use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::time::{Duration, Instant};

use serde_json::json;
use wiz_proto::{PilotState, Request, Response, WIZ_PORT};

use crate::Result;

#[derive(Debug, Clone)]
pub struct Discovered {
    pub ip: IpAddr,
    pub mac: Option<String>,
    pub state: PilotState,
}

pub fn discover(timeout: Duration) -> Result<Vec<Discovered>> {
    let mut targets = vec![Ipv4Addr::BROADCAST];
    if let Some(local) = local_ipv4() {
        let octets = local.octets();
        targets.push(Ipv4Addr::new(octets[0], octets[1], octets[2], 255));
    }
    discover_targets(&targets, timeout)
}

pub fn discover_on(broadcast: Ipv4Addr, timeout: Duration) -> Result<Vec<Discovered>> {
    discover_targets(&[broadcast], timeout)
}

pub fn local_ipv4() -> Option<Ipv4Addr> {
    let probe = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    probe.connect((Ipv4Addr::new(8, 8, 8, 8), 53)).ok()?;
    match probe.local_addr().ok()?.ip() {
        IpAddr::V4(ip) if !ip.is_unspecified() => Some(ip),
        _ => None,
    }
}

fn discover_targets(broadcasts: &[Ipv4Addr], timeout: Duration) -> Result<Vec<Discovered>> {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))?;
    socket.set_broadcast(true)?;
    socket.set_read_timeout(Some(Duration::from_millis(150)))?;

    let local_port = socket.local_addr()?.port();
    let params = json!({
        "phoneMac": "000000000000",
        "register": false,
        "phoneIp": "0.0.0.0",
        "id": local_port,
    });
    let probe = Request::new("registration", params).to_bytes();
    let mut sent = false;
    let mut last_err = None;
    for b in broadcasts {
        match socket.send_to(&probe, SocketAddr::new(IpAddr::V4(*b), WIZ_PORT)) {
            Ok(_) => sent = true,
            Err(e) => last_err = Some(e),
        }
    }
    if !sent {
        return Err(last_err.map(Into::into).unwrap_or(crate::NetError::NoReply));
    }

    let mut found: HashMap<IpAddr, Discovered> = HashMap::new();
    let deadline = Instant::now() + timeout;
    let mut buf = [0u8; 2048];

    while Instant::now() < deadline {
        match socket.recv_from(&mut buf) {
            Ok((n, from)) => {
                if from.port() != WIZ_PORT {
                    continue;
                }
                let Ok(resp) = serde_json::from_slice::<Response>(&buf[..n]) else {
                    continue;
                };
                let state: PilotState = resp.parse().unwrap_or_default();
                found.entry(from.ip()).or_insert(Discovered {
                    ip: from.ip(),
                    mac: state.mac.clone(),
                    state,
                });
            }
            Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {
                continue;
            }
            Err(e) => return Err(e.into()),
        }
    }

    let mut out: Vec<Discovered> = found.into_values().collect();
    out.sort_by_key(|d| d.ip);
    Ok(out)
}
