use std::ffi::OsString;
use std::io::{self, IsTerminal, Read, Write};
use std::os::unix::net::UnixStream;
use std::process::{Command, ExitCode, Stdio};
use std::time::{Duration, Instant};

use cockpit_proto::{Build, BuildState, write_frame};

use crate::socket_path;

const REPORT_INTERVAL: Duration = Duration::from_millis(50);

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

pub fn run(arguments: &[OsString]) -> io::Result<ExitCode> {
    let started = Instant::now();
    let joined: Vec<_> = arguments.iter().map(|a| a.to_string_lossy()).collect();
    let mut build = Build {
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
    };
    let mut reporter = Reporter {
        stream: UnixStream::connect(socket_path()).ok(),
        scratch: Vec::new(),
        sent_at: None,
    };
    reporter.send(&build);

    let mut command = Command::new("cargo");
    command
        .args(arguments)
        .env("CARGO_TERM_PROGRESS_WHEN", "always")
        .env("CARGO_TERM_PROGRESS_WIDTH", "100")
        .stderr(Stdio::piped());
    if io::stderr().is_terminal() && std::env::var_os("CARGO_TERM_COLOR").is_none() {
        command.env("CARGO_TERM_COLOR", "always");
    }
    let mut child = command.spawn()?;
    let mut output = child.stderr.take().ok_or_else(|| io::Error::other("missing stderr"))?;
    let mut terminal = io::stderr();
    let mut chunk = [0; 8192];
    let mut line = Vec::new();
    loop {
        let read = match output.read(&mut chunk) {
            Ok(0) => break,
            Ok(read) => read,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        };
        terminal.write_all(&chunk[..read])?;
        for &byte in &chunk[..read] {
            if matches!(byte, b'\r' | b'\n') {
                absorb(&mut build, &strip_ansi(&line));
                line.clear();
            } else {
                line.push(byte);
            }
        }
        if reporter.is_due() {
            build.elapsed_ms = started.elapsed().as_millis() as u64;
            reporter.send(&build);
        }
    }
    let status = child.wait()?;
    build.elapsed_ms = started.elapsed().as_millis() as u64;
    build.current.clear();
    build.state = if status.success() {
        build.done = build.total;
        BuildState::Succeeded
    } else {
        BuildState::Failed
    };
    reporter.send(&build);
    Ok(ExitCode::from(status.code().unwrap_or(1) as u8))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_line_is_parsed_through_colors() {
        let line = strip_ansi(b"\x1b[1m\x1b[36m    Building\x1b[0m [=====>    ] 12/45: serde, libc(build)");
        assert_eq!(parse_progress(&line), Some((12, 45, "serde, libc(build)")));
        assert_eq!(parse_progress("   Compiling serde v1.0.0"), None);
    }
}
