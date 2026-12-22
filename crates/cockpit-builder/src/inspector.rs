use std::mem::discriminant;
use std::path::Path;
use std::process::Command;
use std::sync::{Once, OnceLock};
use std::thread;

use cockpit_config::{ACTIONS, BUTTONS, Config, Profile, suggested_icon};
use cockpit_proto::{
    Action, Hold, Icon, Kind, LampAction, Layout, Look, MediaCommand, MetricStyle, Rgb, SCALES,
    SCREEN, SoundAction, SystemAction, TextSize, Theme, Widget,
};
use cockpit_ui::SCENES;
use cockpit_ui::icons::{self, Trace};
use eframe::egui::{
    Button, CollapsingHeader, Color32, ComboBox, DragValue, Event, Grid, Id, Key, Painter, Pos2,
    Rect, ScrollArea, Sense, Shape, Slider, Stroke, TextEdit, Ui, Vec2, vec2,
};

use crate::catalog::{READY, Ready, describe};

const STEPS: usize = 64;

pub enum Request {
    Test(String),
}

fn key_name(key: Key) -> Option<String> {
    let symbol = key.symbol_or_name();
    let name = match key {
        Key::ArrowDown | Key::ArrowLeft | Key::ArrowRight | Key::ArrowUp => key.name(),
        _ if symbol.chars().count() == 1 && symbol.is_ascii() => symbol,
        _ => key.name(),
    };
    (key != Key::Plus).then(|| name.to_lowercase())
}

fn record_shortcut(ui: &mut Ui, keys: &mut String) {
    let id = Id::unique("recording-shortcut");
    let own = ui.scope_id();
    let is_recording = ui.data(|data| data.get_temp::<Id>(id)) == Some(own);
    let label = if is_recording { "Press the keys..." } else { "Record" };
    if ui.selectable_label(is_recording, label).clicked() {
        ui.data_mut(|data| {
            if is_recording {
                data.remove::<Id>(id);
            } else {
                data.insert_temp(id, own);
            }
        });
        ui.memory_mut(|memory| memory.stop_text_input());
        return;
    }
    if !is_recording {
        return;
    }
    let pressed = ui.input_mut(|input| {
        let position = input.events.iter().position(|event| {
            matches!(event, Event::Key { pressed: true, .. } | Event::Copy | Event::Cut | Event::Paste(_))
        })?;
        Some(match input.events.remove(position) {
            Event::Key { key, modifiers, .. } => (key_name(key)?, modifiers),
            Event::Copy => ("c".into(), input.modifiers),
            Event::Cut => ("x".into(), input.modifiers),
            _ => ("v".into(), input.modifiers),
        })
    });
    if let Some((key, modifiers)) = pressed {
        let held = [
            (modifiers.mac_cmd || modifiers.command, "cmd+"),
            (modifiers.shift, "shift+"),
            (modifiers.ctrl, "ctrl+"),
            (modifiers.alt, "alt+"),
        ];
        let prefix: String = held.iter().filter(|(on, _)| *on).map(|(_, name)| *name).collect();
        *keys = prefix + &key;
        ui.data_mut(|data| data.remove::<Id>(id));
    }
}

fn choice<T: PartialEq + Clone>(ui: &mut Ui, id: &str, value: &mut T, options: &[(T, &str)]) {
    let current = options.iter().find(|(option, _)| option == value).map_or("...", |(_, name)| name);
    ComboBox::from_id_salt(id).selected_text(current).width(180.0).show_ui(ui, |ui| {
        for (option, name) in options {
            ui.selectable_value(value, option.clone(), *name);
        }
    });
}

pub fn paint_icon(painter: &Painter, area: Rect, icon: Icon, color: Color32) {
    let zoom = area.width() / icons::SIDE;
    let place = |points: &[[f32; 2]]| -> Vec<Pos2> {
        points.iter().map(|&[x, y]| area.min + vec2(x, y) * zoom).collect()
    };
    let stroke = Stroke::new(icons::STROKE * zoom, color);
    icons::trace(icon, |part| {
        painter.add(match part {
            Trace::Fill(points) => Shape::convex_polygon(place(points), color, Stroke::NONE),
            Trace::Stroke { points, closed: true } => Shape::closed_line(place(points), stroke),
            Trace::Stroke { points, .. } => Shape::line(place(points), stroke),
        });
    });
}

fn icon_cell(ui: &mut Ui, icon: Icon, is_selected: bool) -> bool {
    let button = Button::selectable(is_selected, "").min_size(Vec2::splat(30.0));
    let response = ui.add(button).on_hover_text(icon.name());
    let color = ui.style().interact(&response).text_color();
    paint_icon(ui.painter(), response.rect.shrink(6.0), icon, color);
    response.clicked()
}

fn icon_picker(ui: &mut Ui, icon: &mut Option<Icon>) {
    ui.horizontal(|ui| {
        ui.label("Icon");
        ui.menu_button(icon.map_or("None", Icon::name), |ui| {
            if ui.selectable_label(icon.is_none(), "None").clicked() {
                *icon = None;
            }
            for row in Icon::ALL.chunks(9) {
                ui.horizontal(|ui| {
                    for &choice in row {
                        if icon_cell(ui, choice, *icon == Some(choice)) {
                            *icon = Some(choice);
                            ui.close();
                        }
                    }
                });
            }
        });
        if let Some(icon) = *icon {
            let (area, _) = ui.allocate_exact_size(Vec2::splat(18.0), Sense::hover());
            paint_icon(ui.painter(), area, icon, ui.visuals().text_color());
        }
    });
}

fn ready_menu(ui: &mut Ui, title: &str) -> Option<&'static Ready> {
    let mut chosen = None;
    ui.menu_button(title, |ui| {
        for (group, entries) in READY {
            ui.menu_button(group, |ui| {
                for entry in entries {
                    if ui.button(entry.label).clicked() {
                        chosen = Some(entry);
                        ui.close();
                    }
                }
            });
        }
    });
    chosen
}

fn shortcut_names() -> Option<&'static [String]> {
    static NAMES: OnceLock<Vec<String>> = OnceLock::new();
    static LOADING: Once = Once::new();
    LOADING.call_once(|| {
        thread::spawn(|| {
            let output = Command::new("/usr/bin/shortcuts").arg("list").output();
            let text = output.map(|output| output.stdout).unwrap_or_default();
            NAMES.set(String::from_utf8_lossy(&text).lines().map(str::to_owned).collect())
        });
    });
    NAMES.get().map(Vec::as_slice)
}

#[derive(Clone, Copy)]
enum Scope<'a> {
    Widget(&'a [String]),
    Macropad,
    Step,
}

fn templates(scope: Scope<'_>) -> Vec<(&'static str, Action)> {
    let mut templates = vec![
        ("Keyboard shortcut", Action::Keys("cmd+c".into())),
        ("Type text", Action::Type(String::new())),
        ("Open an app, file or link", Action::Open("Safari".into())),
        ("Run a command", Action::Run("open ~/Downloads".into())),
        ("Run an Apple shortcut", Action::Shortcut(String::new())),
        ("Music", Action::Media(MediaCommand::Toggle)),
        ("Sound", Action::Sound(SoundAction::Mute)),
        ("Lamps", Action::Lamps(LampAction::Toggle)),
        ("Mac", Action::System(SystemAction::Lock)),
    ];
    match scope {
        Scope::Step => templates.push(("Wait", Action::Wait(300))),
        Scope::Macropad | Scope::Widget(_) => {
            templates.push(("Several steps", Action::Steps(vec![Action::Keys("cmd+c".into())])));
        }
    }
    if let Scope::Widget(_) = scope {
        templates.push(("Go to a page", Action::Page(0)));
    }
    templates
}

fn action_editor(ui: &mut Ui, action: &mut Action, scope: Scope<'_>) {
    let mut templates = templates(scope);
    let current = discriminant(action);
    let position = templates.iter().position(|(_, template)| discriminant(template) == current);
    let name = position.map_or("Unavailable here", |index| templates[index].0);
    ComboBox::from_id_salt("action").selected_text(name).width(200.0).show_ui(ui, |ui| {
        for (index, (label, template)) in templates.iter_mut().enumerate() {
            if ui.selectable_label(position == Some(index), *label).clicked()
                && position != Some(index)
            {
                *action = std::mem::replace(template, Action::Wait(0));
            }
        }
    });
    match action {
        Action::Keys(keys) => {
            ui.horizontal(|ui| {
                ui.add(TextEdit::singleline(keys).hint_text("cmd+shift+a").desired_width(140.0));
                record_shortcut(ui, keys);
            });
        }
        Action::Type(text) => {
            ui.add(TextEdit::multiline(text).hint_text("Text to type").desired_rows(2));
        }
        Action::Run(script) => {
            ui.add(TextEdit::multiline(script).code_editor().desired_rows(2));
        }
        Action::Open(target) => {
            ui.horizontal(|ui| {
                let hint = "Safari, ~/Downloads, https://...";
                ui.add(TextEdit::singleline(target).hint_text(hint).desired_width(170.0));
                if ui.button("App...").clicked()
                    && let Some(path) = pick_application()
                {
                    *target = path.display().to_string();
                }
            });
        }
        Action::Shortcut(name) => {
            ui.horizontal(|ui| {
                ui.add(TextEdit::singleline(name).hint_text("Name").desired_width(150.0));
                ui.menu_button("Choose", |ui| match shortcut_names() {
                    None => {
                        ui.weak("Loading...");
                        ui.ctx().request_repaint_after_secs(0.2);
                    }
                    Some([]) => {
                        ui.weak("No shortcut found");
                    }
                    Some(names) => {
                        ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                            for known in names {
                                if ui.button(known).clicked() {
                                    name.clone_from(known);
                                    ui.close();
                                }
                            }
                        });
                    }
                });
            });
        }
        Action::Media(command) => choice(ui, "media", command, &[
            (MediaCommand::Toggle, "Play / pause"),
            (MediaCommand::Next, "Next"),
            (MediaCommand::Previous, "Previous"),
            (MediaCommand::Shuffle, "Shuffle"),
            (MediaCommand::Repeat, "Repeat"),
        ]),
        Action::Sound(sound) => choice(ui, "sound", sound, &[
            (SoundAction::Up, "Volume up"),
            (SoundAction::Down, "Volume down"),
            (SoundAction::Mute, "Mute"),
            (SoundAction::MicMute, "Mute mic"),
        ]),
        Action::Lamps(lamps) => lamp_editor(ui, lamps),
        Action::System(system) => choice(ui, "system", system, &[
            (SystemAction::Lock, "Lock"),
            (SystemAction::DisplayOff, "Display off"),
            (SystemAction::Sleep, "Sleep"),
            (SystemAction::ScreenSaver, "Screen saver"),
            (SystemAction::MissionControl, "Mission Control"),
            (SystemAction::DarkMode, "Dark mode on / off"),
        ]),
        Action::Page(target) => {
            let pages = if let Scope::Widget(pages) = scope { pages } else { &[] };
            let current = pages.get(usize::from(*target)).map_or("Missing page", String::as_str);
            ComboBox::from_id_salt("page").selected_text(current).show_ui(ui, |ui| {
                for (index, name) in (0..).zip(pages) {
                    ui.selectable_value(target, index, name);
                }
            });
        }
        Action::Wait(milliseconds) => {
            ui.add(DragValue::new(milliseconds).range(0..=10_000).speed(10).suffix(" ms"));
        }
        Action::Steps(steps) => steps_editor(ui, steps),
    }
}

fn lamp_editor(ui: &mut Ui, lamps: &mut LampAction) {
    let color = Look::Color([255, 90, 0]);
    let mut options = vec![
        (LampAction::Toggle, "On / off"),
        (LampAction::On, "On"),
        (LampAction::Off, "Off"),
        (LampAction::Brighter, "Brighter"),
        (LampAction::Dimmer, "Dimmer"),
    ];
    let looks = [(color, "Color"), (Look::White(2700), "White"), (Look::Scene(6), "Scene")];
    options.extend(looks.map(|(look, name)| {
        let is_current = matches!(lamps, LampAction::Look(current)
            if discriminant(current) == discriminant(&look));
        (if is_current { *lamps } else { LampAction::Look(look) }, name)
    }));
    choice(ui, "lamps", lamps, &options);
    match lamps {
        LampAction::Look(Look::Color(color)) => {
            ui.color_edit_button_srgb(color);
        }
        LampAction::Look(Look::White(kelvin)) => {
            ui.add(Slider::new(kelvin, 2200..=6500).step_by(100.0).suffix(" K"));
        }
        LampAction::Look(Look::Scene(scene)) => choice(ui, "scene", scene, &SCENES),
        _ => {}
    }
}

fn row_controls(ui: &mut Ui, index: usize, count: usize) -> Option<Edit> {
    let mut edit = None;
    if ui.add_enabled(index > 0, Button::new("Up").small()).clicked() {
        edit = Some(Edit::Swap(index - 1, index));
    }
    if ui.add_enabled(index + 1 < count, Button::new("Down").small()).clicked() {
        edit = Some(Edit::Swap(index, index + 1));
    }
    if ui.small_button("Duplicate").clicked() {
        edit = Some(Edit::Duplicate(index));
    }
    if ui.small_button("Delete").clicked() {
        edit = Some(Edit::Remove(index));
    }
    edit
}

enum Edit {
    Swap(usize, usize),
    Duplicate(usize),
    Remove(usize),
}

impl Edit {
    fn apply<T: Clone>(self, items: &mut Vec<T>, limit: usize) {
        match self {
            Self::Swap(a, b) => items.swap(a, b),
            Self::Duplicate(index) if items.len() < limit => {
                items.insert(index + 1, items[index].clone());
            }
            Self::Duplicate(_) => {}
            Self::Remove(index) => {
                items.remove(index);
            }
        }
    }
}

fn steps_editor(ui: &mut Ui, steps: &mut Vec<Action>) {
    let count = steps.len();
    let mut edit = None;
    for (index, step) in steps.iter_mut().enumerate() {
        ui.push_id(index, |ui| {
            ui.group(|ui| {
                ui.horizontal(|ui| {
                    ui.weak(format!("{}", index + 1));
                    edit = row_controls(ui, index, count).or(edit.take());
                });
                action_editor(ui, step, Scope::Step);
            });
        });
    }
    if let Some(edit) = edit {
        edit.apply(steps, STEPS);
    }
    if ui.add_enabled(count < STEPS, Button::new("Add a step")).clicked() {
        steps.push(Action::Wait(300));
    }
}

fn hold_editor(ui: &mut Ui, hold: &mut Option<Hold>, scope: Scope<'_>) {
    let name = match hold {
        None => "Nothing",
        Some(Hold::Repeat) => "Repeat",
        Some(Hold::Action(_)) => "Other action",
    };
    ui.horizontal(|ui| {
        ui.label("Long press");
        ComboBox::from_id_salt("hold").selected_text(name).show_ui(ui, |ui| {
            let options = [
                ("Nothing", None),
                ("Repeat", Some(Hold::Repeat)),
                ("Other action", Some(Hold::Action(Action::Keys("cmd+v".into())))),
            ];
            for (label, option) in options {
                if ui.selectable_label(label == name, label).clicked() && label != name {
                    *hold = option;
                }
            }
        });
    });
    if let Some(Hold::Action(action)) = hold {
        ui.push_id("held", |ui| action_editor(ui, action, scope));
    }
}

fn key_editor(
    ui: &mut Ui,
    (label, icon): (&mut String, &mut Option<Icon>),
    (action, hold): (&mut Action, &mut Option<Hold>),
    scope: Scope<'_>,
) {
    if let Some(ready) = ready_menu(ui, "Ready-made") {
        *label = ready.label.into();
        *icon = Some(ready.icon);
        *action = (ready.action)();
    }
    ui.horizontal(|ui| {
        ui.label("Label");
        ui.text_edit_singleline(label);
    });
    icon_picker(ui, icon);
    action_editor(ui, action, scope);
    hold_editor(ui, hold, scope);
}

fn pick_application() -> Option<std::path::PathBuf> {
    rfd::FileDialog::new().set_directory("/Applications").add_filter("Apps", &["app"]).pick_file()
}

fn bundle_identifier(application: &Path) -> Option<String> {
    let info = plist::Value::from_file(application.join("Contents/Info.plist")).ok()?;
    Some(info.as_dictionary()?.get("CFBundleIdentifier")?.as_string()?.to_owned())
}

fn size_picker(ui: &mut Ui, size: &mut TextSize) {
    ui.horizontal(|ui| {
        ui.label("Text size");
        let choices =
            [(TextSize::Small, "Small"), (TextSize::Body, "Medium"), (TextSize::Title, "Large")];
        for (choice, label) in choices {
            ui.selectable_value(size, choice, label);
        }
    });
}

fn columns_picker(ui: &mut Ui, columns: &mut u8) {
    ui.add(Slider::new(columns, 0..=8).text("Columns").custom_formatter(|value, _| {
        if value == 0.0 { "Auto".into() } else { format!("{value:.0}") }
    }));
}

pub fn widget_editor(ui: &mut Ui, widget: &mut Widget, pages: &[String]) -> Option<Request> {
    let mut request = None;
    ui.heading(describe(&widget.kind));
    ui.add_space(4.0);
    match &mut widget.kind {
        Kind::Processor { graph, cores } => {
            ui.checkbox(graph, "Graph");
            ui.checkbox(cores, "Cores");
        }
        Kind::Metric { style, .. } => {
            ui.horizontal(|ui| {
                let styles = [
                    (MetricStyle::Graph, "Graph"),
                    (MetricStyle::Bar, "Bar"),
                    (MetricStyle::Ring, "Ring"),
                    (MetricStyle::Number, "Number"),
                ];
                for (choice, name) in styles {
                    ui.selectable_value(style, choice, name);
                }
            });
        }
        Kind::Build { always } => {
            ui.checkbox(always, "Always visible");
            if !*always {
                ui.weak("Appears over the other widgets during a build.");
            }
        }
        Kind::Looks { targets, colors, whites, scenes } => {
            ui.checkbox(targets, "Lamp picker");
            ui.checkbox(colors, "Colors");
            ui.checkbox(whites, "Whites");
            ui.checkbox(scenes, "Scenes");
        }
        Kind::Player { artwork, buttons } => {
            ui.checkbox(artwork, "Artwork");
            ui.checkbox(buttons, "Buttons");
        }
        Kind::Video { speeds, windows } => {
            ui.checkbox(speeds, "Speeds");
            ui.checkbox(windows, "Picture in picture and fullscreen");
        }
        Kind::Profile { title, columns } => {
            ui.checkbox(title, "Name of the active app");
            columns_picker(ui, columns);
            ui.weak("Edit the buttons in the Shortcuts tab.");
        }
        Kind::Actions { columns } => {
            columns_picker(ui, columns);
            ui.weak("Edit the buttons in the Shortcuts tab.");
        }
        Kind::Button { label, action, icon, hold } => {
            key_editor(ui, (label, icon), (action, hold), Scope::Widget(pages));
        }
        Kind::Text { text, size, centered } => {
            ui.add(TextEdit::multiline(text).desired_rows(2));
            size_picker(ui, size);
            ui.checkbox(centered, "Centered");
        }
        Kind::Command { label, script, seconds, size } => {
            ui.horizontal(|ui| {
                ui.label("Label");
                ui.text_edit_singleline(label);
            });
            ui.label("Command");
            ui.add(TextEdit::multiline(script).code_editor().desired_rows(3));
            ui.horizontal(|ui| {
                ui.label("Every");
                ui.add(DragValue::new(seconds).range(1..=3600).suffix(" s"));
                if ui.button("Test").clicked() {
                    request = Some(Request::Test(script.clone()));
                }
            });
            size_picker(ui, size);
        }
        Kind::Host | Kind::Power | Kind::Processes | Kind::Lamps | Kind::Volume { .. } | Kind::Tabs => {}
    }
    ui.separator();
    Grid::new("area").num_columns(4).show(ui, |ui| {
        let area = &mut widget.area;
        ui.label("X");
        ui.add(DragValue::new(&mut area.x).range(0..=SCREEN.0 - area.w));
        ui.label("Y");
        ui.add(DragValue::new(&mut area.y).range(0..=SCREEN.1 - area.h));
        ui.end_row();
        ui.label("Width");
        ui.add(DragValue::new(&mut area.w).range(20..=SCREEN.0 - area.x));
        ui.label("Height");
        ui.add(DragValue::new(&mut area.h).range(20..=SCREEN.1 - area.y));
        ui.end_row();
    });
    ui.add(Slider::new(&mut widget.scale, SCALES.0..=SCALES.1).step_by(0.05).text("Zoom"));
    let has_choice = !matches!(
        widget.kind,
        Kind::Build { .. } | Kind::Lamps | Kind::Profile { .. } | Kind::Actions { .. } | Kind::Button { .. }
    );
    if has_choice {
        ui.checkbox(&mut widget.panel, "Background");
    }
    ui.separator();
    style_editor(ui, widget);
    request
}

fn optional_color(ui: &mut Ui, label: &str, color: &mut Option<Rgb>, default: Rgb) {
    let mut is_on = color.is_some();
    if ui.checkbox(&mut is_on, label).changed() {
        *color = is_on.then_some(default);
    }
    if let Some(color) = color {
        ui.color_edit_button_srgb(color);
    }
    ui.end_row();
}

fn style_editor(ui: &mut Ui, widget: &mut Widget) {
    let has_title = matches!(
        widget.kind,
        Kind::Processor { .. }
            | Kind::Metric { .. }
            | Kind::Processes
            | Kind::Volume { .. }
            | Kind::Profile { title: true, .. }
    );
    if has_title {
        ui.horizontal(|ui| {
            ui.label("Title");
            let mut title = widget.title.clone().unwrap_or_default();
            if ui.add(TextEdit::singleline(&mut title).hint_text("Default")).changed() {
                widget.title = (!title.is_empty()).then_some(title);
            }
        });
    }
    Grid::new("style").num_columns(2).show(ui, |ui| {
        optional_color(ui, "Own color", &mut widget.accent, [0xff, 0xb2, 0x24]);
        optional_color(ui, "Fill", &mut widget.fill, [0x1c, 0x26, 0x33]);
        optional_color(ui, "Text", &mut widget.ink, [0xff, 0xff, 0xff]);
        optional_color(ui, "Border", &mut widget.border, [0x3a, 0x46, 0x55]);
    });
    ui.horizontal(|ui| {
        let mut is_on = widget.radius.is_some();
        if ui.checkbox(&mut is_on, "Corners").changed() {
            widget.radius = is_on.then_some(Theme::default().radius);
        }
        if let Some(radius) = &mut widget.radius {
            ui.add(Slider::new(radius, 0.0..=100.0).step_by(1.0));
        }
    });
    ui.horizontal(|ui| {
        ui.checkbox(&mut widget.hidden, "Hidden");
        ui.checkbox(&mut widget.locked, "Locked");
    });
}

pub fn theme_editor(ui: &mut Ui, layout: &mut Layout) {
    ui.checkbox(&mut layout.header, "Mac name and power at the top of every page");
    ui.separator();
    let theme = &mut layout.theme;
    Grid::new("theme").num_columns(2).show(ui, |ui| {
        let colors = [
            ("Background", &mut theme.background),
            ("Panels", &mut theme.panel),
            ("Buttons", &mut theme.raised),
            ("Text", &mut theme.text),
            ("Secondary text", &mut theme.muted),
            ("Main color", &mut theme.accent),
            ("Second color", &mut theme.secondary),
        ];
        for (label, color) in colors {
            ui.label(label);
            ui.color_edit_button_srgb(color);
            ui.end_row();
        }
    });
    ui.add(Slider::new(&mut theme.radius, 0.0..=40.0).step_by(1.0).text("Rounded corners"));
    if ui.button("Reset theme").clicked() {
        *theme = Theme::default();
    }
}

type MacroButton = cockpit_config::Button;

fn buttons_editor(ui: &mut Ui, id: &str, buttons: &mut Vec<MacroButton>, limit: usize) {
    let count = buttons.len();
    let mut edit = None;
    for (index, button) in buttons.iter_mut().enumerate() {
        let title = match (button.label.as_str(), button.icon) {
            ("", Some(icon)) => icon.name(),
            ("", None) => "Untitled",
            (label, _) => label,
        };
        CollapsingHeader::new(title).id_salt((id, index)).show(ui, |ui| {
            let MacroButton { label, icon, action, hold, color } = button;
            key_editor(ui, (label, icon), (action, hold), Scope::Macropad);
            ui.horizontal(|ui| optional_color(ui, "Color", color, [0xff, 0xb2, 0x24]));
            ui.horizontal(|ui| edit = row_controls(ui, index, count).or(edit.take()));
        });
    }
    if let Some(edit) = edit {
        edit.apply(buttons, limit);
    }
    ui.horizontal(|ui| {
        ui.add_enabled_ui(count < limit, |ui| {
            if ui.button("Add a button").clicked() {
                buttons.push(MacroButton::new("New", None, Action::Keys("cmd+c".into())));
            }
            if let Some(ready) = ready_menu(ui, "Add ready-made") {
                buttons.push(MacroButton::new(ready.label, Some(ready.icon), (ready.action)()));
            }
        });
        let is_missing = |button: &MacroButton| {
            button.icon.is_none() && suggested_icon(&button.label).is_some()
        };
        if buttons.iter().any(is_missing) && ui.button("Add icons").clicked() {
            for button in buttons.iter_mut().filter(|button| button.icon.is_none()) {
                button.icon = suggested_icon(&button.label);
            }
        }
    });
    ui.weak(format!("{count} of {limit}"));
}

pub fn shortcuts_editor(ui: &mut Ui, config: &mut Config, selected: &mut usize) {
    ui.strong("App shortcuts");
    let profiles = &mut config.profiles;
    ui.horizontal(|ui| {
        let current = profiles.get(*selected).map_or("None", |profile| profile.name.as_str());
        ComboBox::from_id_salt("profile").selected_text(current).show_ui(ui, |ui| {
            for (index, profile) in profiles.iter().enumerate() {
                ui.selectable_value(selected, index, &profile.name);
            }
        });
        if ui.button("Add").clicked() {
            profiles.push(Profile { name: "New".into(), ..Profile::default() });
            *selected = profiles.len() - 1;
        }
        let exists = *selected < profiles.len();
        if ui.add_enabled(exists, Button::new("Duplicate")).clicked() {
            let copy = Profile {
                name: format!("{} copy", profiles[*selected].name),
                apps: Vec::new(),
                ..profiles[*selected].clone()
            };
            profiles.push(copy);
            *selected = profiles.len() - 1;
        }
        if ui.add_enabled(exists, Button::new("Delete")).clicked() {
            profiles.remove(*selected);
            *selected = selected.saturating_sub(1);
        }
    });
    if let Some(profile) = profiles.get_mut(*selected) {
        ui.horizontal(|ui| {
            ui.label("Name");
            ui.text_edit_singleline(&mut profile.name);
        });
        let mut removed = None;
        for (index, app) in profile.apps.iter_mut().enumerate() {
            ui.horizontal(|ui| {
                ui.add(TextEdit::singleline(app).desired_width(200.0));
                if ui.button("Remove").clicked() {
                    removed = Some(index);
                }
            });
        }
        if let Some(index) = removed {
            profile.apps.remove(index);
        }
        if profile.apps.is_empty() {
            ui.weak("No app: used everywhere else.");
        }
        if ui.button("Add an app...").clicked()
            && let Some(identifier) = pick_application().and_then(|path| bundle_identifier(&path))
            && !profile.apps.contains(&identifier)
        {
            profile.apps.push(identifier);
        }
        ui.add_space(6.0);
        buttons_editor(ui, &format!("profile-{selected}"), &mut profile.buttons, BUTTONS);
    }
    ui.separator();
    ui.strong("Mac actions");
    buttons_editor(ui, "actions", &mut config.actions, ACTIONS);
    ui.separator();
    ui.checkbox(&mut config.lamp_alert_on_failed_build, "Lamps pulse red when a build fails");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recorded_keys_use_the_names_of_the_config() {
        let names = [Key::A, Key::Num4, Key::ArrowUp, Key::F5, Key::Period, Key::Enter, Key::PageUp];
        let expected = ["a", "4", "up", "f5", ".", "enter", "pageup"];
        assert_eq!(names.map(|key| key_name(key).unwrap()), expected);
    }
}
