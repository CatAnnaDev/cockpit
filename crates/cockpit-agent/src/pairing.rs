use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::path::PathBuf;
use std::time::Duration;

use cockpit_proto::{Key, WIRELESS_PORT};
use serde::{Deserialize, Serialize};

const TCP_RXT_CONNDROPTIME: libc::c_int = 0x80;
static UNREACHABLE_SECONDS: libc::c_int = 6;
const CONNECT_TIMEOUT: Duration = Duration::from_millis(1500);

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Pairing {
    pub key: Key,
    pub host: String,
}

fn path() -> PathBuf {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    home.join("Library/Application Support/cockpit/pairing.json")
}

fn drop_when_unreachable(stream: &TcpStream) -> io::Result<()> {
    let status = unsafe {
        libc::setsockopt(
            stream.as_raw_fd(),
            libc::IPPROTO_TCP,
            TCP_RXT_CONNDROPTIME,
            (&raw const UNREACHABLE_SECONDS).cast(),
            size_of::<libc::c_int>() as libc::socklen_t,
        )
    };
    if status == 0 { Ok(()) } else { Err(io::Error::last_os_error()) }
}

fn is_host_name(host: &str) -> bool {
    !host.is_empty() && host.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

impl Pairing {
    pub fn load() -> Option<Self> {
        serde_json::from_slice(&fs::read(path()).ok()?).ok()
    }

    pub fn with_host(host: &str) -> io::Result<Self> {
        let host = host.trim_end_matches(".local");
        if !is_host_name(host) {
            return Err(io::Error::other("invalid iPhone name"));
        }
        let previous = Self::load();
        let key = match &previous {
            Some(pairing) => pairing.key,
            None => {
                let mut key = Key::default();
                File::open("/dev/urandom")?.read_exact(&mut key)?;
                key
            }
        };
        let pairing = Self { key, host: host.to_owned() };
        if previous.as_ref() != Some(&pairing) {
            pairing.save()?;
        }
        Ok(pairing)
    }

    fn save(&self) -> io::Result<()> {
        let path = path();
        if let Some(folder) = path.parent() {
            fs::create_dir_all(folder)?;
        }
        let mut file =
            OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(path)?;
        file.write_all(&serde_json::to_vec(self)?)
    }

    pub fn reach(&self) -> io::Result<TcpStream> {
        let mut last = io::Error::new(io::ErrorKind::NotFound, "iPhone not found on Wi-Fi");
        for address in (format!("{}.local", self.host), WIRELESS_PORT).to_socket_addrs()? {
            match TcpStream::connect_timeout(&address, CONNECT_TIMEOUT) {
                Ok(stream) => {
                    drop_when_unreachable(&stream)?;
                    return Ok(stream);
                }
                Err(error) => last = error,
            }
        }
        Err(last)
    }
}
