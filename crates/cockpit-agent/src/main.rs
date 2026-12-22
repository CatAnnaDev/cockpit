mod actions;
mod audio;
mod build;
mod energy;
mod image;
mod iokit;
mod keyboard;
mod lamps;
mod layouts;
mod macros;
mod media;
mod pairing;
mod processes;
mod system;
mod usbmux;
mod web;

use std::collections::HashSet;
use std::ffi::OsString;
use std::io::{self, BufReader, Read, Write};
use std::net::Shutdown;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use cockpit_proto::{
    Build, BuildState, LAUNCHED, LAUNCHER_PORT, PORT, ToMac, ToPhone, VERSION, read_frame, write_frame,
};

use crate::actions::Actions;
use crate::layouts::Layouts;
use crate::lamps::LampCommand;
use crate::macros::MacroPad;
use crate::pairing::Pairing;
use crate::processes::ProcessSampler;
use crate::system::{StatsSampler, ThermalSampler};
use crate::web::WebControl;

const STATS_INTERVAL: Duration = Duration::from_millis(100);
const CONTROL_INTERVAL: Duration = Duration::from_millis(300);
const SLOW_INTERVAL: Duration = Duration::from_secs(1);
const RETRY_INTERVAL: Duration = Duration::from_secs(1);
const HANDSHAKE_TIMEOUT: Duration = Duration::from_millis(1500);
const WIRELESS_INTERVAL: Duration = Duration::from_secs(3);
const LAUNCH_TIMEOUT: Duration = Duration::from_secs(5);
const WRITE_TIMEOUT: Duration = Duration::from_secs(3);

#[derive(Default)]
struct Hub {
    session: u64,
    connection: Option<ActiveConnection>,
    phone: Option<Sender<ToPhone>>,
    lamps: Option<Sender<LampCommand>>,
    macros: Option<MacroPad>,
    last_build: Option<Build>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Route {
    Usb,
    Wireless,
}

struct ActiveConnection {
    route: Route,
    close: Box<dyn Fn() + Send>,
}

struct Connection {
    route: Route,
    reader: Box<dyn Read + Send>,
    writer: Box<dyn Write + Send>,
    close: Box<dyn Fn() + Send>,
    pairing: Option<Pairing>,
}

type SharedHub = Arc<Mutex<Hub>>;

fn lock(hub: &SharedHub) -> MutexGuard<'_, Hub> {
    hub.lock().unwrap_or_else(PoisonError::into_inner)
}

pub fn socket_path() -> PathBuf {
    std::env::temp_dir().join("cockpit.sock")
}

fn every(interval: Duration, phone: Sender<ToPhone>, mut sample: impl FnMut() -> ToPhone) {
    let mut next = Instant::now() + interval;
    loop {
        thread::sleep(next.saturating_duration_since(Instant::now()));
        next = (next + interval).max(Instant::now());
        if phone.send(sample()).is_err() {
            return;
        }
    }
}

fn spawn_samplers(phone: &Sender<ToPhone>) {
    let stats = phone.clone();
    thread::spawn(move || {
        let mut sampler = StatsSampler::new();
        every(STATS_INTERVAL, stats, || ToPhone::Stats(sampler.sample()));
    });
    let thermals = phone.clone();
    thread::spawn(move || {
        let mut sampler = ThermalSampler::new();
        every(SLOW_INTERVAL, thermals, || ToPhone::Thermals(sampler.sample()));
    });
    let processes = phone.clone();
    thread::spawn(move || {
        let mut sampler = ProcessSampler::new();
        every(SLOW_INTERVAL, processes, || ToPhone::Processes(sampler.sample()));
    });
}

fn watch_controls(phone: &Sender<ToPhone>, macros: MacroPad, layouts: Layouts) {
    let sender = phone.clone();
    thread::spawn(move || {
        let mut published = None;
        loop {
            let current = audio::snapshot();
            if published.as_ref() != Some(&current) {
                published = Some(current.clone());
                if sender.send(ToPhone::Audio(current)).is_err() {
                    return;
                }
            }
            if let Err(error) = layouts.refresh(&sender)
                && sender.send(ToPhone::Notice(error)).is_err()
            {
                return;
            }
            let update = match macros.refresh() {
                Ok(update) => update.map(ToPhone::Macros),
                Err(error) => Some(ToPhone::Notice(error)),
            };
            if update.is_some_and(|update| sender.send(update).is_err()) {
                return;
            }
            thread::sleep(CONTROL_INTERVAL);
        }
    });
    let media = phone.clone();
    thread::spawn(move || media::run(media));
}

fn receive(
    stream: Box<dyn Read + Send>,
    lamps: Sender<LampCommand>,
    phone: Sender<ToPhone>,
    macros: MacroPad,
    layouts: Layouts,
) -> io::Result<()> {
    let web = WebControl::new(phone.clone());
    let actions = Actions::new(lamps.clone(), phone.clone());
    let mut reader = BufReader::new(stream);
    let mut scratch = Vec::new();
    loop {
        match read_frame(&mut reader, &mut scratch)? {
            ToMac::Ready { .. } => {}
            ToMac::Kill { pid, started_us, force } => {
                match processes::terminate(pid, started_us, force) {
                    Ok(()) => println!("terminated {pid}, force: {force}"),
                    Err(reason) => {
                        eprintln!("kill {pid}: {reason}");
                        let _ = phone.send(ToPhone::Notice("This process could not be quit".into()));
                    }
                }
            }
            ToMac::SetLamp { ip, on, dimming } => {
                let _ = lamps.send(LampCommand::Switch { ip, on, dimming });
            }
            ToMac::SetLook { ip, look } => {
                let _ = lamps.send(LampCommand::Look { ip, look });
            }
            ToMac::Media(command) => media::control(command),
            ToMac::Trigger { revision, slot, hold } => {
                actions.perform(layouts.action(revision, slot, hold));
            }
            ToMac::WatchWeb(enabled) => web.watch(enabled),
            ToMac::ShowTab(tab) => web.show(tab),
            ToMac::Video { tab, command } => web.control(tab, command),
            ToMac::SetLevel { channel, level } => {
                audio::set_level(channel, level);
            }
            ToMac::SetMuted { channel, muted } => {
                audio::set_muted(channel, muted);
            }
            ToMac::Press { revision, key, hold } => {
                actions.perform(macros.action(revision, key, hold));
            }
        }
    }
}

fn transmit(mut stream: Box<dyn Write + Send>, messages: Receiver<ToPhone>) -> io::Result<()> {
    let mut scratch = Vec::new();
    for message in messages {
        write_frame(&mut stream, &message, &mut scratch)?;
    }
    Ok(())
}

fn read_host(stream: &mut impl Read) -> io::Result<String> {
    match read_frame(stream, &mut Vec::new())? {
        ToMac::Ready { version: VERSION, host } => Ok(host),
        _ => Err(io::Error::other("the iPhone app and the agent have different versions")),
    }
}

fn open_usb(device: u64) -> io::Result<Connection> {
    let mut stream = usbmux::connect(device, PORT)?;
    stream.set_read_timeout(Some(HANDSHAKE_TIMEOUT))?;
    stream.set_write_timeout(Some(WRITE_TIMEOUT))?;
    let host = read_host(&mut stream)?;
    stream.set_read_timeout(None)?;
    let pairing = Pairing::with_host(&host)
        .inspect_err(|error| eprintln!("wireless pairing: {error}"))
        .ok();
    let closer = stream.try_clone()?;
    Ok(Connection {
        route: Route::Usb,
        reader: Box::new(stream.try_clone()?),
        writer: Box::new(stream),
        close: Box::new(move || {
            let _ = closer.shutdown(Shutdown::Both);
        }),
        pairing,
    })
}

fn open_wireless(pairing: &Pairing) -> io::Result<Connection> {
    let stream = pairing.reach()?;
    stream.set_nodelay(true)?;
    stream.set_read_timeout(Some(HANDSHAKE_TIMEOUT))?;
    stream.set_write_timeout(Some(WRITE_TIMEOUT))?;
    let closer = stream.try_clone()?;
    let (mut reader, writer) = cockpit_proto::connect(stream, &pairing.key)?;
    read_host(&mut reader)?;
    closer.set_read_timeout(None)?;
    Ok(Connection {
        route: Route::Wireless,
        reader: Box::new(reader),
        writer: Box::new(writer),
        close: Box::new(move || {
            let _ = closer.shutdown(Shutdown::Both);
        }),
        pairing: None,
    })
}

fn launch_app(device: u64) -> io::Result<bool> {
    let mut stream = usbmux::connect(device, LAUNCHER_PORT)?;
    stream.set_read_timeout(Some(LAUNCH_TIMEOUT))?;
    let mut status = [0];
    stream.read_exact(&mut status)?;
    Ok(status[0] == LAUNCHED)
}

fn serve_phone(connection: Connection, hub: &SharedHub) -> io::Result<()> {
    let Connection { route, reader, writer, close, pairing } = connection;
    let (phone, messages) = channel();
    let (lamp_commands, lamp_queue) = channel();
    let macros = MacroPad::new();
    let layouts = Layouts::default();
    let _ = phone.send(ToPhone::Hello(system::host()));
    if let Some(pairing) = pairing {
        let _ = phone.send(ToPhone::Pair(pairing.key));
    }
    if let Err(error) = layouts.refresh(&phone) {
        let _ = phone.send(ToPhone::Notice(error));
    }
    let session = {
        let mut hub = lock(hub);
        if let Some(previous) = hub.connection.take() {
            (previous.close)();
        }
        if let Some(build) = &hub.last_build {
            let _ = phone.send(ToPhone::Build(build.clone()));
        }
        hub.session += 1;
        hub.connection = Some(ActiveConnection { route, close });
        hub.phone = Some(phone.clone());
        hub.lamps = Some(lamp_commands.clone());
        hub.macros = Some(macros.clone());
        hub.session
    };
    spawn_samplers(&phone);
    watch_controls(&phone, macros.clone(), layouts.clone());
    let notices = phone.clone();
    thread::spawn(move || lamps::run(lamp_queue, phone));
    let incoming = hub.clone();
    let received = layouts.clone();
    thread::spawn(move || {
        let _ = receive(reader, lamp_commands, notices, macros, received);
        end_session(&incoming, session);
    });
    let result = transmit(writer, messages);
    layouts.stop();
    end_session(hub, session);
    result
}

fn end_session(hub: &SharedHub, session: u64) {
    let mut hub = lock(hub);
    if hub.session != session {
        return;
    }
    if let Some(connection) = hub.connection.take() {
        (connection.close)();
    }
    hub.phone = None;
    hub.lamps = None;
    hub.macros = None;
}

fn start_session(connection: Connection, hub: &SharedHub) {
    let route = connection.route;
    let hub = hub.clone();
    println!("iPhone connected: {route:?}");
    thread::spawn(move || {
        let reason = serve_phone(connection, &hub);
        println!("iPhone disconnected: {route:?}, {reason:?}");
    });
}

fn relay_builds(listener: UnixListener, hub: SharedHub) {
    for stream in listener.incoming().flatten() {
        let hub = hub.clone();
        thread::spawn(move || {
            let mut reader = BufReader::new(stream);
            let mut scratch = Vec::new();
            let mut running = None;
            while let Ok(build) = read_frame::<Build>(&mut reader, &mut scratch) {
                let mut hub = lock(&hub);
                running = (build.state == BuildState::Running).then(|| build.clone());
                if build.state == BuildState::Failed
                    && !build::is_cancelled(&build)
                    && hub.macros.as_ref().is_some_and(MacroPad::alerts_lamps)
                    && let Some(lamps) = &hub.lamps
                {
                    let _ = lamps.send(LampCommand::Alert);
                }
                if let Some(phone) = &hub.phone {
                    let _ = phone.send(ToPhone::Build(build.clone()));
                }
                hub.last_build = Some(build);
            }
            if let Some(build) = running.map(build::cancelled) {
                let mut hub = lock(&hub);
                if let Some(phone) = &hub.phone {
                    let _ = phone.send(ToPhone::Build(build.clone()));
                }
                hub.last_build = Some(build);
            }
        });
    }
}

fn run_agent() -> io::Result<ExitCode> {
    let path = socket_path();
    if UnixStream::connect(&path).is_ok() {
        return Err(io::Error::new(io::ErrorKind::AddrInUse, "cockpit is already running"));
    }
    let _ = std::fs::remove_file(&path);
    let listener = UnixListener::bind(&path)?;
    let hub = SharedHub::default();
    let relay = hub.clone();
    thread::spawn(move || relay_builds(listener, relay));
    println!("waiting for the iPhone");
    let mut opened = HashSet::new();
    let mut searched_at: Option<Instant> = None;
    loop {
        let devices = usbmux::devices().unwrap_or_default();
        opened.retain(|device| devices.contains(device));
        let route = || lock(&hub).connection.as_ref().map(|connection| connection.route);
        for device in devices {
            if route() == Some(Route::Usb) {
                break;
            }
            if let Ok(connection) = open_usb(device) {
                opened.insert(device);
                start_session(connection, &hub);
            } else if !opened.contains(&device) && launch_app(device).unwrap_or(false) {
                opened.insert(device);
                println!("opened Cockpit on the iPhone");
            }
        }
        thread::sleep(RETRY_INTERVAL);
        if route().is_none() && searched_at.is_none_or(|at| at.elapsed() >= WIRELESS_INTERVAL) {
            if let Some(Ok(connection)) = Pairing::load().map(|pairing| open_wireless(&pairing)) {
                start_session(connection, &hub);
                thread::sleep(RETRY_INTERVAL);
            }
            searched_at = Some(Instant::now());
        }
    }
}

fn dump() -> ExitCode {
    let (phone, messages) = channel();
    let (_commands, queue) = channel();
    println!("{:?}", system::host());
    spawn_samplers(&phone);
    watch_controls(&phone, MacroPad::new(), Layouts::default());
    let web = WebControl::new(phone.clone());
    web.watch(true);
    thread::spawn(move || lamps::run(queue, phone));
    let deadline = Instant::now() + Duration::from_secs(4);
    let mut stats_seen = 0;
    while let Ok(message) = messages.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
        let is_stats = matches!(message, ToPhone::Stats(_));
        stats_seen += usize::from(is_stats);
        if let ToPhone::Artwork(artwork) = &message {
            println!("Artwork({:?})", artwork.as_ref().map(|artwork| artwork.side));
        } else if !is_stats || stats_seen % 10 == 1 {
            println!("{message:?}");
        }
    }
    println!("{stats_seen} stats samples");
    ExitCode::SUCCESS
}

fn main() -> ExitCode {
    let arguments: Vec<OsString> = std::env::args_os().skip(1).collect();
    let result = match arguments.first().and_then(|a| a.to_str()) {
        None | Some("run") => run_agent(),
        Some("dump") => Ok(dump()),
        Some("cargo") => build::run(&arguments[1..]),
        Some("shell") => {
            println!("{}", build::SHELL);
            Ok(ExitCode::SUCCESS)
        }
        Some(_) => {
            eprintln!("usage: cockpit [run | dump | shell | cargo <arguments>]");
            Ok(ExitCode::from(2))
        }
    };
    result.unwrap_or_else(|error| {
        eprintln!("cockpit: {error}");
        ExitCode::FAILURE
    })
}
