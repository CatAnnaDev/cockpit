use std::ffi::CStr;
use std::fs::{self, OpenOptions};
use std::io::{self, BufReader, Read, Write};
use std::net::{Ipv4Addr, Shutdown, TcpListener, TcpStream};
use std::os::unix::fs::OpenOptionsExt;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::Duration;

use cockpit_proto::{
    Key, PORT, ToMac, ToPhone, VERSION, WIRELESS_PORT, accept, read_frame, write_frame,
};

const REBIND_DELAY: Duration = Duration::from_millis(500);
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(3);
const SILENCE_TIMEOUT: Duration = Duration::from_secs(5);
const WRITE_TIMEOUT: Duration = Duration::from_millis(200);

pub enum Event {
    Message(ToPhone),
    Disconnected,
}

struct Active {
    writer: Box<dyn Write + Send>,
    socket: TcpStream,
}

#[derive(Default)]
struct State {
    session: u64,
    active: Option<Active>,
    key: Option<Key>,
}

type Shared = Arc<Mutex<State>>;

pub struct Link {
    pub events: Receiver<Event>,
    shared: Shared,
    scratch: Vec<u8>,
}

struct Session {
    reader: Box<dyn Read + Send>,
    writer: Box<dyn Write + Send>,
    socket: TcpStream,
    trusted: bool,
}

fn lock(shared: &Shared) -> MutexGuard<'_, State> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

fn key_path() -> PathBuf {
    let home = std::env::var_os("HOME").map_or_else(|| "/var/mobile".into(), PathBuf::from);
    home.join("Library/Application Support/dev.catanna.cockpit/pairing.key")
}

fn load_key() -> Option<Key> {
    fs::read(key_path()).ok()?.try_into().ok()
}

fn save_key(key: &Key) -> io::Result<()> {
    let path = key_path();
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder)?;
    }
    let mut file =
        OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(path)?;
    file.write_all(key)
}

fn host_name() -> String {
    let mut buffer = [0_u8; 256];
    let status = unsafe { libc::gethostname(buffer.as_mut_ptr().cast(), buffer.len() - 1) };
    let name = CStr::from_bytes_until_nul(&buffer).ok().filter(|_| status == 0);
    name.map(|name| name.to_string_lossy().into_owned()).unwrap_or_default()
}

fn open(stream: TcpStream, key: Option<&Key>) -> io::Result<Session> {
    stream.set_nodelay(true)?;
    stream.set_read_timeout(Some(HANDSHAKE_TIMEOUT))?;
    stream.set_write_timeout(Some(WRITE_TIMEOUT))?;
    let socket = stream.try_clone()?;
    let (reader, writer): (Box<dyn Read + Send>, Box<dyn Write + Send>) = match key {
        Some(key) => {
            let (reader, writer) = accept(stream, key)?;
            (Box::new(reader), Box::new(writer))
        }
        None => (Box::new(stream.try_clone()?), Box::new(stream)),
    };
    Ok(Session { reader, writer, socket, trusted: key.is_none() })
}

fn serve(session: Session, events: &Sender<Event>, shared: &Shared) -> io::Result<()> {
    let Session { reader, mut writer, socket, trusted } = session;
    let mut scratch = Vec::new();
    let ready = ToMac::Ready { version: VERSION, host: host_name() };
    write_frame(&mut writer, &ready, &mut scratch)?;
    let mut reader = BufReader::new(reader);
    let first: ToPhone = read_frame(&mut reader, &mut scratch)?;
    socket.set_read_timeout(Some(SILENCE_TIMEOUT))?;
    let number = {
        let mut state = lock(shared);
        if let Some(previous) = state.active.replace(Active { writer, socket }) {
            let _ = previous.socket.shutdown(Shutdown::Both);
        }
        state.session += 1;
        let _ = events.send(Event::Message(first));
        state.session
    };
    let (events, shared) = (events.clone(), shared.clone());
    thread::spawn(move || {
        while let Ok(message) = read_frame(&mut reader, &mut scratch) {
            let mut state = lock(&shared);
            if state.session != number {
                return;
            }
            if let ToPhone::Pair(key) = message {
                if trusted && state.key != Some(key) && save_key(&key).is_ok() {
                    state.key = Some(key);
                }
            } else if events.send(Event::Message(message)).is_err() {
                return;
            }
        }
        let mut state = lock(&shared);
        if state.session == number {
            if let Some(active) = state.active.take() {
                let _ = active.socket.shutdown(Shutdown::Both);
            }
            let _ = events.send(Event::Disconnected);
        }
    });
    Ok(())
}

fn listen_usb(events: &Sender<Event>, shared: &Shared) -> io::Result<()> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, PORT))?;
    loop {
        let (stream, _) = listener.accept()?;
        let _ = open(stream, None).and_then(|session| serve(session, events, shared));
    }
}

fn listen_wireless(events: &Sender<Event>, shared: &Shared) -> io::Result<()> {
    if lock(shared).key.is_none() {
        return Ok(());
    }
    let listener = TcpListener::bind((Ipv4Addr::UNSPECIFIED, WIRELESS_PORT))?;
    loop {
        let (stream, _) = listener.accept()?;
        let Some(key) = lock(shared).key else { continue };
        let _ = open(stream, Some(&key)).and_then(|session| serve(session, events, shared));
    }
}

impl Link {
    pub fn start() -> Self {
        let (sender, events) = channel();
        let shared = Shared::default();
        lock(&shared).key = load_key();
        for listen in [listen_usb, listen_wireless] {
            let (sender, shared) = (sender.clone(), shared.clone());
            thread::spawn(move || {
                loop {
                    let _ = listen(&sender, &shared);
                    thread::sleep(REBIND_DELAY);
                }
            });
        }
        Self { events, shared, scratch: Vec::new() }
    }

    pub fn send(&mut self, command: &ToMac) {
        let mut state = lock(&self.shared);
        if let Some(active) = state.active.as_mut()
            && write_frame(&mut active.writer, command, &mut self.scratch).is_err()
        {
            let _ = active.socket.shutdown(Shutdown::Both);
        }
    }
}
