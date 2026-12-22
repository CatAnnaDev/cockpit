use std::ffi::OsString;
use std::fs::File;
use std::io::{self, IsTerminal, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::process::{Command, ExitCode, ExitStatus, Stdio};
use std::ptr;
use std::time::{Duration, Instant};

use cockpit_proto::{Build, BuildState, write_frame};

use crate::socket_path;

const REPORT_INTERVAL: Duration = Duration::from_millis(50);
const POLL_INTERVAL: Duration = Duration::from_millis(100);
const QUIET_TIME: Duration = Duration::from_millis(800);
const CANCELLED: &str = "Cancelled";
const TRACKED: [&str; 15] = [
    "build", "b", "check", "c", "clippy", "test", "t", "run", "r", "bench", "doc", "d", "rustc",
    "install", "zigbuild",
];
pub const SHELL: &str = r#"cargo() {
  if [ -t 2 ]; then command cockpit cargo "$@"; else command cargo "$@"; fi
}"#;

struct Reporter {
    stream: Option<UnixStream>,
    scratch: Vec<u8>,
    sent_at: Option<Instant>,
}

impl Reporter {
    fn send(&mut self, build: &Build) {
        self.sent_at = Some(Instant::now());
        if let Some(stream) = &mut self.stream
            && write_frame(stream, build, &mut self.scratch).is_err()
        {
            self.stream = None;
        }
    }

    fn is_due(&self) -> bool {
        self.sent_at.is_none_or(|at| at.elapsed() >= REPORT_INTERVAL)
    }
}

fn strip_ansi(line: &[u8]) -> String {
    let mut plain = Vec::with_capacity(line.len());
    let mut bytes = line.iter().copied().peekable();
    while let Some(byte) = bytes.next() {
        if byte != 0x1b {
            plain.push(byte);
        } else if bytes.next_if_eq(&b'[').is_some() {
            bytes.by_ref().find(|b| (0x40..=0x7e).contains(b));
        }
    }
    String::from_utf8_lossy(&plain).into_owned()
}

fn parse_progress(line: &str) -> Option<(u32, u32, &str)> {
    let (_, after_bar) = line.trim_start().strip_prefix("Building [")?.split_once("] ")?;
    let (counts, current) = after_bar.split_once(':').unwrap_or((after_bar, ""));
    let (done, total) = counts.trim().split_once('/')?;
    Some((done.parse().ok()?, total.parse().ok()?, current.trim()))
}

fn absorb(build: &mut Build, line: &str) {
    if let Some((done, total, current)) = parse_progress(line) {
        build.done = done;
        build.total = total;
        current.clone_into(&mut build.current);
    } else if line.starts_with("error[") || line.starts_with("error: ") {
        let summary = ["could not compile", "aborting due to", "build failed"];
        if !summary.iter().any(|text| line.contains(text)) {
            build.errors += 1;
            build.first_error.get_or_insert_with(|| line.to_owned());
        }
    } else if line.starts_with("warning: ") && !line.contains(" generated ") {
        build.warnings += 1;
    }
}

fn subcommand(arguments: &[OsString]) -> Option<&str> {
    arguments
        .iter()
        .filter_map(|argument| argument.to_str())
        .find(|argument| !argument.starts_with(['+', '-']))
}

fn is_finished(line: &str) -> bool {
    line.trim_start().starts_with("Finished ")
}

fn window_size() -> Option<libc::winsize> {
    let mut size = unsafe { std::mem::zeroed() };
    (unsafe { libc::ioctl(libc::STDERR_FILENO, libc::TIOCGWINSZ, &mut size) } == 0).then_some(size)
}

struct Terminal {
    output: File,
    size: Option<libc::winsize>,
}

impl Terminal {
    fn open() -> io::Result<(Self, OwnedFd)> {
        let mut size = window_size();
        let (mut master, mut slave) = (-1, -1);
        unsafe {
            let mut modes: libc::termios = std::mem::zeroed();
            if libc::tcgetattr(libc::STDERR_FILENO, &mut modes) != 0 {
                return Err(io::Error::last_os_error());
            }
            libc::cfmakeraw(&mut modes);
            let window = size.as_mut().map_or(ptr::null_mut(), ptr::from_mut);
            if libc::openpty(&mut master, &mut slave, ptr::null_mut(), &mut modes, window) != 0 {
                return Err(io::Error::last_os_error());
            }
            libc::fcntl(master, libc::F_SETFD, libc::FD_CLOEXEC);
            libc::fcntl(slave, libc::F_SETFD, libc::FD_CLOEXEC);
            Ok((Self { output: File::from_raw_fd(master), size }, OwnedFd::from_raw_fd(slave)))
        }
    }

    fn follow_window(&mut self) {
        let Some(size) = window_size() else { return };
        let is_same = self.size.is_some_and(|known| {
            (known.ws_row, known.ws_col) == (size.ws_row, size.ws_col)
        });
        if !is_same {
            unsafe { libc::ioctl(self.output.as_raw_fd(), libc::TIOCSWINSZ, &size) };
            self.size = Some(size);
        }
    }
}

extern "C" fn keep_running(_signal: i32) {}

fn survive_interrupts() {
    let handler = keep_running as extern "C" fn(i32);
    for signal in [libc::SIGINT, libc::SIGQUIT] {
        unsafe { libc::signal(signal, handler as libc::sighandler_t) };
    }
}

fn has_output(file: &File, timeout: Duration) -> bool {
    let mut poll = libc::pollfd { fd: file.as_raw_fd(), events: libc::POLLIN, revents: 0 };
    unsafe { libc::poll(&mut poll, 1, timeout.as_millis() as i32) > 0 }
}

struct Tracker {
    build: Build,
    reporter: Reporter,
    started: Instant,
    line: Vec<u8>,
    stops_when_compiled: bool,
}

impl Tracker {
    fn send(&mut self) {
        self.build.elapsed_ms = self.started.elapsed().as_millis() as u64;
        self.reporter.send(&self.build);
    }

    fn is_running(&self) -> bool {
        self.build.state == BuildState::Running
    }

    fn read(&mut self, chunk: &[u8]) {
        if !self.is_running() {
            return;
        }
        for &byte in chunk {
            if !matches!(byte, b'\r' | b'\n') {
                self.line.push(byte);
                continue;
            }
            let line = strip_ansi(&self.line);
            self.line.clear();
            absorb(&mut self.build, &line);
            if self.stops_when_compiled && is_finished(&line) {
                self.end(BuildState::Succeeded);
                return;
            }
        }
    }

    fn report(&mut self) {
        let is_visible = self.build.total > 0 || self.started.elapsed() >= QUIET_TIME;
        if self.is_running() && is_visible && self.reporter.is_due() {
            self.send();
        }
    }

    fn is_reported(&self) -> bool {
        self.reporter.sent_at.is_some()
    }

    fn end(&mut self, state: BuildState) {
        self.build.state = state;
        self.build.current.clear();
        if state == BuildState::Succeeded {
            self.build.done = self.build.total;
            if !self.is_reported() {
                return;
            }
        }
        self.send();
    }

    fn finish(&mut self, status: ExitStatus) {
        if !self.is_running() {
            return;
        }
        if status.success() {
            self.end(BuildState::Succeeded);
        } else if status.signal().is_none() {
            self.end(BuildState::Failed);
        } else if self.is_reported() {
            self.build = cancelled(self.build.clone());
            self.send();
        }
    }
}

pub fn cancelled(build: Build) -> Build {
    let first_error = Some(CANCELLED.to_owned());
    Build { state: BuildState::Failed, current: String::new(), first_error, ..build }
}

pub fn is_cancelled(build: &Build) -> bool {
    build.first_error.as_deref() == Some(CANCELLED)
}

pub fn run(arguments: &[OsString]) -> io::Result<ExitCode> {
    let mut command = Command::new("cargo");
    command.args(arguments);
    let action = subcommand(arguments).filter(|name| TRACKED.contains(name));
    let (Some(action), Ok(stream)) = (action, UnixStream::connect(socket_path())) else {
        return Err(command.exec());
    };
    let joined: Vec<_> = arguments.iter().map(|a| a.to_string_lossy()).collect();
    let mut tracker = Tracker {
        build: Build {
            id: std::process::id(),
            project: std::env::current_dir()?
                .file_name()
                .map_or_else(String::new, |name| name.to_string_lossy().into_owned()),
            command: format!("cargo {}", joined.join(" ")),
            state: BuildState::Running,
            done: 0,
            total: 0,
            current: String::new(),
            errors: 0,
            warnings: 0,
            first_error: None,
            elapsed_ms: 0,
        },
        reporter: Reporter { stream: Some(stream), scratch: Vec::new(), sent_at: None },
        started: Instant::now(),
        line: Vec::new(),
        stops_when_compiled: matches!(action, "run" | "r"),
    };

    let mut terminal = if io::stderr().is_terminal() {
        let (terminal, slave) = Terminal::open()?;
        command.stderr(slave);
        Some(terminal)
    } else {
        command
            .env("CARGO_TERM_PROGRESS_WHEN", "always")
            .env("CARGO_TERM_PROGRESS_WIDTH", "100")
            .stderr(Stdio::piped());
        None
    };
    survive_interrupts();
    let mut child = command.spawn()?;
    drop(command);
    let piped = child.stderr.take().map(|output| File::from(OwnedFd::from(output)));

    let mut chunk = [0; 8192];
    let mut status = None;
    loop {
        if let Some(terminal) = &mut terminal {
            terminal.follow_window();
        }
        tracker.report();
        let output = terminal.as_ref().map(|terminal| &terminal.output).or(piped.as_ref());
        let mut output = output.ok_or_else(|| io::Error::other("missing stderr"))?;
        let timeout = if status.is_some() { Duration::ZERO } else { POLL_INTERVAL };
        if !has_output(output, timeout) {
            if status.is_some() {
                break;
            }
            status = child.try_wait()?;
            continue;
        }
        let read = match output.read(&mut chunk) {
            Ok(0) => break,
            Ok(read) => read,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) if error.raw_os_error() == Some(libc::EIO) => break,
            Err(error) => return Err(error),
        };
        io::stderr().write_all(&chunk[..read])?;
        tracker.read(&chunk[..read]);
    }
    let status = match status {
        Some(status) => status,
        None => child.wait()?,
    };
    tracker.finish(status);
    let code = status.code().or(status.signal().map(|signal| 128 + signal)).unwrap_or(1);
    Ok(ExitCode::from(code as u8))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_subcommand_is_found_after_toolchains_and_flags() {
        let find = |text: &str| {
            let arguments: Vec<_> = text.split(' ').map(OsString::from).collect();
            subcommand(&arguments).map(str::to_owned)
        };
        assert_eq!(find("+nightly -q build --release").as_deref(), Some("build"));
        assert_eq!(find("--version"), None);
        assert!(is_finished("    Finished `dev` profile [unoptimized] target(s) in 1s"));
    }

    #[test]
    fn progress_line_is_parsed_through_colors() {
        let line = strip_ansi(b"\x1b[1m\x1b[36m    Building\x1b[0m [=====>    ] 12/45: serde, libc(build)");
        assert_eq!(parse_progress(&line), Some((12, 45, "serde, libc(build)")));
        assert_eq!(parse_progress("   Compiling serde v1.0.0"), None);
    }
}
