use std::io::{self, BufReader};
use std::net::{Ipv4Addr, Shutdown, TcpListener, TcpStream};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::Duration;

use cockpit_proto::{PORT, ToMac, ToPhone, VERSION, read_frame, write_frame};

const REBIND_DELAY: Duration = Duration::from_millis(500);

pub enum Event {
    Message(ToPhone),
    Disconnected,
}

type Outgoing = Arc<Mutex<Option<TcpStream>>>;

pub struct Link {
    pub events: Receiver<Event>,
    outgoing: Outgoing,
    scratch: Vec<u8>,
}

fn serve(mut stream: TcpStream, events: &Sender<Event>, outgoing: &Outgoing) -> io::Result<()> {
    stream.set_nodelay(true)?;
    stream.set_write_timeout(Some(Duration::from_millis(200)))?;
    let mut scratch = Vec::new();
    write_frame(&mut stream, &ToMac::Ready { version: VERSION }, &mut scratch)?;
    *outgoing.lock().unwrap_or_else(PoisonError::into_inner) = Some(stream.try_clone()?);
    let mut reader = BufReader::new(stream);
    loop {
        let message = read_frame(&mut reader, &mut scratch)?;
        events.send(Event::Message(message)).map_err(io::Error::other)?;
    }
}

fn listen(events: &Sender<Event>, outgoing: &Outgoing) -> io::Result<()> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, PORT))?;
    loop {
        let (stream, _) = listener.accept()?;
        let _ = serve(stream, events, outgoing);
        *outgoing.lock().unwrap_or_else(PoisonError::into_inner) = None;
        let _ = events.send(Event::Disconnected);
    }
}

impl Link {
    pub fn start() -> Self {
        let (sender, events) = channel();
        let outgoing = Outgoing::default();
        let shared = outgoing.clone();
        thread::spawn(move || {
            loop {
                let _ = listen(&sender, &shared);
                thread::sleep(REBIND_DELAY);
            }
        });
        Self { events, outgoing, scratch: Vec::new() }
    }

    pub fn send(&mut self, command: &ToMac) {
        let mut outgoing = self.outgoing.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(stream) = outgoing.as_mut()
            && write_frame(stream, command, &mut self.scratch).is_err()
        {
            let _ = stream.shutdown(Shutdown::Both);
            *outgoing = None;
        }
    }
}
