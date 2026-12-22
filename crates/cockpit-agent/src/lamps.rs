use std::collections::BTreeMap;
use std::net::{IpAddr, Ipv4Addr};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::thread;
use std::time::{Duration, Instant};

use cockpit_proto::{Lamp, LampAction, Look, ToPhone};
use wiz_net::{Device, discover};
use wiz_proto::PilotState;

const DISCOVERY_WINDOW: Duration = Duration::from_millis(900);
const DISCOVERY_INTERVAL: Duration = Duration::from_secs(60);
const REFRESH_INTERVAL: Duration = Duration::from_secs(5);

const ALERT_PULSES: usize = 2;
const ALERT_INTERVAL: Duration = Duration::from_millis(600);

pub enum LampCommand {
    Switch { ip: Ipv4Addr, on: bool, dimming: Option<u8> },
    Look { ip: Ipv4Addr, look: Look },
    All(LampAction),
    Alert,
}

const DIMMING_STEP: u8 = 20;

fn spread(lamps: &BTreeMap<Ipv4Addr, Lamp>, action: LampAction) -> Vec<LampCommand> {
    let is_lit = lamps.values().any(|lamp| lamp.on);
    let level = |lamp: &Lamp| {
        let level = lamp.dimming.unwrap_or(100);
        match action {
            LampAction::Brighter => level.saturating_add(DIMMING_STEP).min(100),
            _ => level.saturating_sub(DIMMING_STEP).max(10),
        }
    };
    let switch = |lamp: &Lamp, on, dimming| LampCommand::Switch { ip: lamp.ip, on, dimming };
    lamps
        .values()
        .filter_map(|lamp| match action {
            LampAction::Toggle => Some(switch(lamp, !is_lit, None)),
            LampAction::On => Some(switch(lamp, true, None)),
            LampAction::Off => Some(switch(lamp, false, None)),
            LampAction::Brighter | LampAction::Dimmer => {
                lamp.on.then(|| switch(lamp, true, Some(level(lamp))))
            }
            LampAction::Look(look) => Some(LampCommand::Look { ip: lamp.ip, look }),
        })
        .collect()
}

fn look(state: &PilotState) -> Option<Look> {
    match (state.scene_id, state.temp, (state.r, state.g, state.b)) {
        (Some(scene), _, _) if scene > 0 => Some(Look::Scene(scene)),
        (_, Some(kelvin), _) => Some(Look::White(kelvin)),
        (_, _, (Some(r), Some(g), Some(b))) => Some(Look::Color([r, g, b])),
        _ => None,
    }
}

fn restorable(state: &PilotState) -> PilotState {
    if let Some(scene) = state.scene_id.filter(|&scene| scene > 0) {
        return PilotState::scene(scene, state.dimming, state.speed);
    }
    PilotState {
        state: Some(true),
        r: state.r,
        g: state.g,
        b: state.b,
        c: state.c,
        w: state.w,
        temp: state.temp,
        dimming: state.dimming,
        ..PilotState::default()
    }
}

#[derive(Default)]
struct Lamps {
    known: BTreeMap<Ipv4Addr, Lamp>,
}

impl Lamps {
    fn record(&mut self, ip: Ipv4Addr, state: &PilotState) {
        self.known.insert(ip, Lamp {
            ip,
            on: state.is_on(),
            dimming: state.dimming,
            look: look(state),
        });
    }

    fn discover(&mut self) {
        for found in discover(DISCOVERY_WINDOW).unwrap_or_default() {
            if let IpAddr::V4(ip) = found.ip {
                self.known.entry(ip).or_insert(Lamp {
                    ip,
                    on: false,
                    dimming: None,
                    look: None,
                });
            }
        }
    }

    fn refresh(&mut self) {
        let addresses: Vec<_> = self.known.keys().copied().collect();
        for ip in addresses {
            if let Ok(state) = Device::connect(ip.into()).and_then(|device| device.get_pilot()) {
                self.record(ip, &state);
            }
        }
    }

    fn apply(&mut self, command: &LampCommand) {
        match *command {
            LampCommand::Switch { ip, on: false, .. } => self.set(ip, &PilotState::off()),
            LampCommand::Switch { ip, dimming: Some(level), .. } => {
                self.set(ip, &PilotState::brightness(level));
            }
            LampCommand::Switch { ip, .. } => self.set(ip, &PilotState::on()),
            LampCommand::Look { ip, look } => {
                let dimming = self.known.get(&ip).and_then(|lamp| lamp.dimming);
                let pilot = match look {
                    Look::Color([r, g, b]) => {
                        PilotState { dimming, ..PilotState::rgb(r, g, b) }
                    }
                    Look::White(kelvin) => PilotState::white(kelvin, dimming.unwrap_or(100)),
                    Look::Scene(scene) => PilotState::scene(scene, dimming, None),
                };
                self.set(ip, &pilot);
            }
            LampCommand::All(action) => {
                for command in spread(&self.known, action) {
                    self.apply(&command);
                }
            }
            LampCommand::Alert => self.alert(),
        }
    }

    fn set(&mut self, ip: Ipv4Addr, pilot: &PilotState) {
        if !self.known.contains_key(&ip) {
            return;
        }
        let updated = Device::connect(ip.into()).and_then(|device| {
            device.set_pilot(pilot)?;
            device.get_pilot()
        });
        match updated {
            Ok(state) => self.record(ip, &state),
            Err(error) => eprintln!("lamp: {error}"),
        }
    }

    fn alert(&mut self) {
        let lit: Vec<_> = self
            .known
            .values()
            .filter(|lamp| lamp.on)
            .filter_map(|lamp| {
                let device = Device::connect(lamp.ip.into()).ok()?;
                let state = device.get_pilot().ok().filter(PilotState::is_on)?;
                Some((device, restorable(&state)))
            })
            .collect();
        if lit.is_empty() {
            return;
        }
        for _ in 0..ALERT_PULSES {
            for level in [100, 15] {
                let red = PilotState::rgb(255, 0, 0).with_dimming(level);
                for (device, _) in &lit {
                    let _ = device.set_pilot(&red);
                }
                thread::sleep(ALERT_INTERVAL);
            }
        }
        for (device, before) in &lit {
            if device.set_pilot(before).is_err()
                && let Err(error) = device.set_pilot(before)
            {
                eprintln!("lamp restore: {error}");
            }
        }
    }

    fn message(&self) -> ToPhone {
        ToPhone::Lamps(self.known.values().cloned().collect())
    }
}

pub fn run(commands: Receiver<LampCommand>, phone: Sender<ToPhone>) {
    let mut lamps = Lamps::default();
    let mut discovered_at: Option<Instant> = None;
    loop {
        if discovered_at.is_none_or(|at| at.elapsed() >= DISCOVERY_INTERVAL) {
            lamps.discover();
            discovered_at = Some(Instant::now());
        }
        lamps.refresh();
        if phone.send(lamps.message()).is_err() {
            return;
        }
        let deadline = Instant::now() + REFRESH_INTERVAL;
        loop {
            match commands.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                Ok(command) => {
                    lamps.apply(&command);
                    if phone.send(lamps.message()).is_err() {
                        return;
                    }
                }
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toggling_turns_everything_off_first_and_dimming_skips_dark_lamps() {
        let lamp = |last, on| {
            let ip = Ipv4Addr::new(10, 0, 0, last);
            (ip, Lamp { ip, on, dimming: Some(90), look: None })
        };
        let lamps = BTreeMap::from([lamp(1, true), lamp(2, false)]);
        let switches = |action| -> Vec<_> {
            spread(&lamps, action)
                .into_iter()
                .map(|command| match command {
                    LampCommand::Switch { ip, on, dimming } => (ip.octets()[3], on, dimming),
                    _ => unreachable!(),
                })
                .collect()
        };
        assert_eq!(switches(LampAction::Toggle), [(1, false, None), (2, false, None)]);
        assert_eq!(switches(LampAction::Brighter), [(1, true, Some(100))]);
        assert_eq!(switches(LampAction::Dimmer), [(1, true, Some(70))]);
    }
}
