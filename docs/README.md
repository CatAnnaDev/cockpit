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
| Builds | Add the line from [Builds](#builds) to `~/.zshrc` |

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

## Builder

Open `~/Applications/Cockpit Builder.app`.

| | |
|---|---|
| Add | Click a widget, or drag it onto the screen |
| Move, resize | Drag the widget or its handles, hold Alt to turn off snapping |
| Snap | Guides, 10 pt grid, or free |
| Several widgets | Shift-click, or drag around them |
| Right-click | Duplicate, copy style, order, hide, lock, align, move to page |
| Overlapping widgets | Click again, or use Layers |
| Pages | Add, rename, reorder, delete |
| Try it | Use the preview like the phone |
| Live on iPhone | Save every change right away |
| Presets | Built-in, your own, import, export |
| Custom | Button, text, output of a command |
| Gauges | Graph, bar, ring, number |
| Widget style | Title, colors, border, corners, zoom |
| Theme | Colors, rounded corners, header |
| Shortcuts | Buttons for each app, Mac actions |

### Buttons

Same options on the macropad and on any page.

| | |
|---|---|
| Ready-made | 45 common buttons |
| Look | Icon, color, label |
| Action | Shortcut, text, app, file, link, command, Apple shortcut, music, sound, lamps, Mac, page |
| Several steps | Actions in a row, with waits |
| Long press | Repeat, or another action |

`Cmd+S` save, `Cmd+Z` undo, `Cmd+A` select all, `Cmd+C` `Cmd+V` copy, `Cmd+D` duplicate, arrows to nudge.

Files: `~/.config/cockpit/layout.json`, `~/.config/cockpit/presets`

## Pages

Swipe left or right. These are the default pages.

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

Add to `~/.zshrc`, then open a new terminal:

```sh
command -v cockpit >/dev/null && eval "$(cockpit shell)"
```

Every `cargo build`, `run`, `test`, `check` and `clippy` shows on the phone, with a vibration at the end. Lamps pulse red on failure.

Without it: `cockpit cargo build`.

## Config

`~/.config/cockpit/config.toml`, reloaded on save. The builder edits it too.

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
    { label = "Downloads", icon = "folder", run = "open ~/Downloads" },
    { label = "Volume", icon = "volume", sound = "up", hold = "repeat" },
]
```

| Key | Value |
|---|---|
| `keys` | `cmd` `shift` `ctrl` `alt` + a key |
| `run` | Shell command |
| `open` | App, file or link |
| `system` | `lock` `display-off` `sleep` |

A profile without `apps` is the default. 24 buttons per profile, 12 actions.

## Commands

| | |
|---|---|
| `cockpit` | Run the agent |
| `cockpit dump` | Print live data |
| `cockpit cargo ...` | Build with progress |
