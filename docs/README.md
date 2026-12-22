# Cockpit

Mac control panel on a jailbroken iPhone. USB or Wi-Fi.

## Setup

### 1. iPhone

1. Jailbreak with a rootless jailbreak such as `palera1n` (iOS 15+).
2. Install OpenSSH from Sileo.
3. Plug it into the Mac, unlock it, tap Trust.

### 2. Mac

1. Install Xcode and [Rust](https://rustup.rs).
2. Install the tools:

```sh
brew install ldid libusbmuxd
rustup target add aarch64-apple-ios
```

3. Install the agent, then the app:

```sh
./mac/install.sh
./ios/deploy.sh
```

`deploy.sh` asks for the iPhone `mobile` password twice: SSH, then `sudo`.

### 3. Unlock everything

| Feature | Steps |
|---|---|
| Stats, processes, media | Nothing to do |
| Wi-Fi | Connect once by USB, unplug, keep the app open, same network |
| Lamps | Allow `cockpit` in Privacy & Security > Local Network |
| Macropad | Add `~/.cargo/bin/cockpit` in Privacy & Security > Accessibility, turn it on |
| Safari tabs | Open the Safari page on the phone, accept the prompt on the Mac |
| Safari videos | Safari > Settings > Advanced > Show features for web developers, then Developer > Allow JavaScript from Apple Events |
| Builds | Use `cockpit cargo build` instead of `cargo build` |

### Problems

| | |
|---|---|
| Shortcuts still refused | `launchctl kickstart -k gui/$(id -u)/dev.catanna.cockpit` |
| App gone or not opening after an iPhone reboot | Run the jailbreak again |
| Safari access refused | Privacy & Security > Automation > `cockpit` |
| Anything else | `~/Library/Logs/cockpit.log` |

Uninstall the Mac side: `./mac/uninstall.sh`

## Connection

| | |
|---|---|
| USB | App opens when plugged in |
| Wi-Fi | Pairs on first USB connection, encrypted, open the app yourself |

USB wins when both are available.

## Pages

Swipe left or right.

### System

CPU, GPU, memory, network, disk, temperatures, power, fan.

| Gesture | Action |
|---|---|
| Tap a process, then Quit | Quit |
| Press a process hard | Force quit, no confirmation |
| Tap a lamp | On / off |
| Drag a lamp | Brightness |
| Tap a finished build | Dismiss |

### Media

Play, previous, next, seek, ±10 s, shuffle, repeat, sound and mic volume, mute.

Shuffle and repeat depend on the player.

### Safari

| | |
|---|---|
| Video | Play, seek, ±10 s, volume, mute, speed, picture in picture, fullscreen |
| Tabs | Tap to open, drag to scroll |

Works with Safari and Safari Technology Preview.

### Macropad

Buttons follow the active app. The bottom row never changes.

### Home

WiZ lamps: colors, whites, scenes. All lamps or one.

## Builds

```sh
cockpit cargo build
```

Live progress on the phone, vibration at the end. Lamps pulse red on failure.

## Config

`~/.config/cockpit/config.toml`, reloaded on save.

```toml
lamp_alert_on_failed_build = true

actions = [
    { label = "Lock", system = "lock" },
]

[[profiles]]
name = "Notes"
apps = ["com.apple.Notes"]
buttons = [
    { label = "New note", keys = "cmd+n" },
    { label = "Downloads", run = "open ~/Downloads" },
]
```

| Key | Value |
|---|---|
| `keys` | `cmd` `shift` `ctrl` `alt` + a key |
| `run` | Shell command |
| `system` | `lock` `display-off` `sleep` |

A profile without `apps` is the default. 8 buttons per profile, 5 actions.

## Commands

| | |
|---|---|
| `cockpit` | Run the agent |
| `cockpit dump` | Print live data |
| `cockpit cargo ...` | Build with progress |
