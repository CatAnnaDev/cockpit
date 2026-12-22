use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::Sender;
use std::thread;
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use cockpit_proto::{Media, MediaCommand, ToPhone};
use serde::Deserialize;

use crate::image;

const WATCHER: &str = include_str!("media.js");
const RESTART_DELAY: Duration = Duration::from_secs(5);

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
enum Update {
    Idle,
    Playing {
        application: String,
        title: String,
        artist: String,
        playing: bool,
        elapsed: f64,
        duration: f64,
        rate: f32,
    },
    Artwork {
        data: Option<String>,
    },
}

struct Watcher(Child);

impl Drop for Watcher {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

pub fn osascript(script: &str) -> Command {
    let mut command = Command::new("/usr/bin/osascript");
    command.args(["-l", "JavaScript", "-e", script]).stdin(Stdio::null()).stderr(Stdio::null());
    command
}

fn message(update: Update) -> ToPhone {
    match update {
        Update::Idle => ToPhone::Media(None),
        Update::Playing { application, title, artist, playing, elapsed, duration, rate } => {
            ToPhone::Media(Some(Media {
                application,
                title,
                artist,
                playing,
                elapsed,
                duration,
                rate,
            }))
        }
        Update::Artwork { data } => ToPhone::Artwork(
            data.and_then(|data| STANDARD.decode(data).ok()).and_then(|bytes| image::square(&bytes)),
        ),
    }
}

pub fn run(phone: Sender<ToPhone>) {
    loop {
        if let Ok(child) = osascript(WATCHER).stdout(Stdio::piped()).spawn() {
            let mut watcher = Watcher(child);
            let Some(output) = watcher.0.stdout.take() else { return };
            for line in BufReader::new(output).lines().map_while(Result::ok) {
                let Ok(update) = serde_json::from_str(&line) else { continue };
                if phone.send(message(update)).is_err() {
                    return;
                }
            }
        }
        if phone.send(ToPhone::Media(None)).is_err() {
            return;
        }
        thread::sleep(RESTART_DELAY);
    }
}

pub fn control(command: MediaCommand) {
    let call = match command {
        MediaCommand::Toggle => "$.MRMediaRemoteSendCommand(2, $())".to_owned(),
        MediaCommand::Next => "$.MRMediaRemoteSendCommand(4, $())".to_owned(),
        MediaCommand::Previous => "$.MRMediaRemoteSendCommand(5, $())".to_owned(),
        MediaCommand::Shuffle => "$.MRMediaRemoteSendCommand(6, $())".to_owned(),
        MediaCommand::Repeat => "$.MRMediaRemoteSendCommand(7, $())".to_owned(),
        MediaCommand::Seek(seconds) if seconds.is_finite() => {
            format!("$.MRMediaRemoteSetElapsedTime({:.3})", seconds.max(0.0))
        }
        MediaCommand::Seek(_) => return,
    };
    let script = format!(
        "ObjC.import('Foundation');\
         $.NSBundle.bundleWithPath('/System/Library/PrivateFrameworks/MediaRemote.framework').load;\
         ObjC.bindFunction('MRMediaRemoteSendCommand', ['bool', ['int', 'id']]);\
         ObjC.bindFunction('MRMediaRemoteSetElapsedTime', ['void', ['double']]);\
         {call};\
         $.NSRunLoop.mainRunLoop.runUntilDate($.NSDate.dateWithTimeIntervalSinceNow(0.2));"
    );
    thread::spawn(move || {
        if let Err(error) = osascript(&script).stdout(Stdio::null()).status() {
            eprintln!("media: {error}");
        }
    });
}
