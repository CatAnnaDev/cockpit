use std::io::Read;
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::sync::mpsc::channel;
use std::thread;
use std::time::Duration;

const OUTPUT_LIMIT: u64 = 4096;
const SCRIPT_TIMEOUT: Duration = Duration::from_secs(10);

pub fn run_script(script: &str) -> String {
    let child = Command::new("/bin/zsh")
        .args(["-lc", script])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn();
    let mut child = match child {
        Ok(child) => child,
        Err(error) => return error.to_string(),
    };
    let (sender, receiver) = channel();
    let output = child.stdout.take();
    thread::spawn(move || {
        let mut bytes = Vec::new();
        if let Some(output) = output {
            let _ = output.take(OUTPUT_LIMIT).read_to_end(&mut bytes);
        }
        let _ = sender.send(bytes);
    });
    let bytes = receiver.recv_timeout(SCRIPT_TIMEOUT);
    unsafe { libc::killpg(child.id() as i32, libc::SIGKILL) };
    let _ = child.wait();
    match bytes {
        Ok(bytes) => String::from_utf8_lossy(&bytes).trim_end().replace('\t', "  "),
        Err(_) => "Timed out".into(),
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::*;

    #[test]
    fn scripts_return_their_output_even_when_they_leave_children_behind() {
        assert_eq!(run_script("echo one; echo two"), "one\ntwo");
        let started = Instant::now();
        assert_eq!(run_script("yes | head -c 100000").len(), OUTPUT_LIMIT as usize - 1);
        assert!(started.elapsed() < SCRIPT_TIMEOUT);
    }
}
