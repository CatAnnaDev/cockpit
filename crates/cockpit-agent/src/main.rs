mod audio;
mod build;
mod energy;
mod image;
mod iokit;
mod keyboard;
mod lamps;
mod macros;
mod media;
mod processes;
mod system;
mod usbmux;

use std::collections::HashSet;
use std::ffi::OsString;
use std::io::{self, BufReader, Read};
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

use crate::lamps::LampCommand;
use crate::macros::MacroPad;
use crate::processes::ProcessSampler;
use crate::system::{StatsSampler, ThermalSampler};

const STATS_INTERVAL: Duration = Duration::from_millis(100);
const CONTROL_INTERVAL: Duration = Duration::from_millis(300);
const SLOW_INTERVAL: Duration = Duration::from_secs(1);
const RETRY_INTERVAL: Duration = Duration::from_secs(1);
const HANDSHAKE_TIMEOUT: Duration = Duration::from_millis(1500);
const LAUNCH_TIMEOUT: Duration = Duration::from_secs(5);
const WRITE_TIMEOUT: Duration = Duration::from_secs(3);

#[derive(Default)]
struct Hub {
    phone: Option<Sender<ToPhone>>,
    lamps: Option<Sender<LampCommand>>,
    macros: Option<MacroPad>,
    last_build: Option<Build>,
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

fn watch_controls(phone: &Sender<ToPhone>, macros: MacroPad) {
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
    stream: UnixStream,
    lamps: Sender<LampCommand>,
    phone: Sender<ToPhone>,
    macros: MacroPad,
) -> io::Result<()> {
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
            ToMac::SetLevel { channel, level } => {
                audio::set_level(channel, level);
            }
            ToMac::SetMuted { channel, muted } => {
                audio::set_muted(channel, muted);
            }
            ToMac::Press { revision, key } => {
                if let Err(reason) = macros.press(revision, key) {
                    let _ = phone.send(ToPhone::Notice(reason));
                }
            }
        }
    }
}

fn transmit(mut stream: UnixStream, messages: Receiver<ToPhone>) -> io::Result<()> {
    let mut scratch = Vec::new();
    for message in messages {
        write_frame(&mut stream, &message, &mut scratch)?;
    }
    Ok(())
}

fn open_app(device: u64) -> io::Result<UnixStream> {
    let mut stream = usbmux::connect(device, PORT)?;
    stream.set_read_timeout(Some(HANDSHAKE_TIMEOUT))?;
    stream.set_write_timeout(Some(WRITE_TIMEOUT))?;
    match read_frame(&mut stream, &mut Vec::new())? {
        ToMac::Ready { version: VERSION } => {}
        _ => return Err(io::Error::other("the iPhone app and the agent have different versions")),
    }
    stream.set_read_timeout(None)?;
    Ok(stream)
}

fn launch_app(device: u64) -> io::Result<bool> {
    let mut stream = usbmux::connect(device, LAUNCHER_PORT)?;
    stream.set_read_timeout(Some(LAUNCH_TIMEOUT))?;
    let mut status = [0];
    stream.read_exact(&mut status)?;
    Ok(status[0] == LAUNCHED)
}

fn serve_phone(stream: UnixStream, hub: &SharedHub) -> io::Result<()> {
    let (phone, messages) = channel();
    let (lamp_commands, lamp_queue) = channel();
    let macros = MacroPad::new();
    let _ = phone.send(ToPhone::Hello(system::host()));
    {
        let mut hub = lock(hub);
        if let Some(build) = &hub.last_build {
            let _ = phone.send(ToPhone::Build(build.clone()));
        }
        hub.phone = Some(phone.clone());
        hub.lamps = Some(lamp_commands.clone());
        hub.macros = Some(macros.clone());
    }
    spawn_samplers(&phone);
    watch_controls(&phone, macros.clone());
    let notices = phone.clone();
    thread::spawn(move || lamps::run(lamp_queue, phone));
    let incoming = stream.try_clone()?;
    thread::spawn(move || {
        let shutdown = incoming.try_clone();
        let _ = receive(incoming, lamp_commands, notices, macros);
        if let Ok(stream) = shutdown {
            let _ = stream.shutdown(std::net::Shutdown::Both);
        }
    });
    let result = transmit(stream, messages);
    {
        let mut hub = lock(hub);
        hub.phone = None;
        hub.lamps = None;
        hub.macros = None;
    }
    result
}

fn relay_builds(listener: UnixListener, hub: SharedHub) {
    for stream in listener.incoming().flatten() {
        let hub = hub.clone();
        thread::spawn(move || {
            let mut reader = BufReader::new(stream);
            let mut scratch = Vec::new();
            while let Ok(build) = read_frame::<Build>(&mut reader, &mut scratch) {
                let mut hub = lock(&hub);
                if build.state == BuildState::Failed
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
    println!("waiting for the iPhone on USB");
    let mut opened = HashSet::new();
    loop {
        let devices = usbmux::devices().unwrap_or_default();
        opened.retain(|device| devices.contains(device));
        for device in devices {
            if let Ok(stream) = open_app(device) {
                opened.insert(device);
                println!("iPhone connected");
                let reason = serve_phone(stream, &hub);
                println!("iPhone disconnected: {reason:?}");
            } else if !opened.contains(&device) && launch_app(device).unwrap_or(false) {
                opened.insert(device);
                println!("opened Cockpit on the iPhone");
            }
        }
        thread::sleep(RETRY_INTERVAL);
    }
}

fn dump() -> ExitCode {
    let (phone, messages) = channel();
    let (_commands, queue) = channel();
    println!("{:?}", system::host());
    spawn_samplers(&phone);
    watch_controls(&phone, MacroPad::new());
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
        Some(_) => {
            eprintln!("usage: cockpit [run | dump | cargo <arguments>]");
            Ok(ExitCode::from(2))
        }
    };
    result.unwrap_or_else(|error| {
        eprintln!("cockpit: {error}");
        ExitCode::FAILURE
    })
}
