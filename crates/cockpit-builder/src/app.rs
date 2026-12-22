use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};

use cockpit_config::{
    Preset, built_in, config_path, delete_preset, layout_path, load_config, load_layout,
    load_preset, run_script, save_config, save_layout, save_preset, saved_presets,
};
use cockpit_proto::{
    Action, Area, Kind, Layout, MAX_PAGES, MAX_WIDGETS, Page, Rgb, SCREEN, Widget,
};
use cockpit_ui::TouchPhase;
use eframe::egui::{
    self, Align2, Button, CentralPanel, Color32, Context, CursorIcon, Event, FontId, Frame, Id,
    Key, KeyboardShortcut, Modal, Modifiers, Panel, Pos2, Rect, Response, ScrollArea, Sense,
    Stroke, StrokeKind, TextEdit, Ui, Vec2, ViewportCommand, Visuals, pos2, vec2,
};

use crate::catalog::{Entry, GROUPS, PAGES, describe};
use crate::document::{Arrange, Document, Edges, GRID, History, Snap, arrange, bounds, drag};
use crate::inspector::{Request, shortcuts_editor, theme_editor, widget_editor};
use crate::preview::Preview;

const ACCENT: Color32 = Color32::from_rgb(0xff, 0xb2, 0x24);
const HANDLE: f32 = 5.0;
const REACH: f32 = 9.0;
const SAVE_DELAY: f64 = 0.4;

const SAVE: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::S);
const UNDO: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::Z);
const REDO: KeyboardShortcut =
    KeyboardShortcut::new(Modifiers::COMMAND.plus(Modifiers::SHIFT), Key::Z);
const DUPLICATE: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::D);
const SELECT_ALL: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::A);

const ALIGNMENTS: [(Arrange, &str); 6] = [
    (Arrange::Left, "Left"),
    (Arrange::Center, "Center"),
    (Arrange::Right, "Right"),
    (Arrange::Top, "Top"),
    (Arrange::Middle, "Middle"),
    (Arrange::Bottom, "Bottom"),
];
const DISTRIBUTIONS: [(Arrange, &str); 4] = [
    (Arrange::SpreadAcross, "Spread across"),
    (Arrange::SpreadDown, "Spread down"),
    (Arrange::SameWidth, "Same width"),
    (Arrange::SameHeight, "Same height"),
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Widget,
    Theme,
    Shortcuts,
}

enum Drag {
    Widgets { origin: Pos2, areas: Vec<(usize, Area)>, edges: Edges },
    Marquee { origin: Pos2 },
}

#[derive(Clone)]
struct Style {
    accent: Option<Rgb>,
    fill: Option<Rgb>,
    ink: Option<Rgb>,
    border: Option<Rgb>,
    radius: Option<f32>,
    panel: bool,
    scale: f32,
}

impl Style {
    fn of(widget: &Widget) -> Self {
        let &Widget { accent, fill, ink, border, radius, panel, scale, .. } = widget;
        Self { accent, fill, ink, border, radius, panel, scale }
    }

    fn apply(&self, widget: &mut Widget) {
        let Self { accent, fill, ink, border, radius, panel, scale } = *self;
        *widget = Widget {
            accent,
            fill,
            ink,
            border,
            radius,
            panel,
            scale,
            ..widget.clone()
        };
    }
}

#[derive(Clone, Copy)]
enum Command {
    Duplicate,
    Copy,
    Paste,
    CopyStyle,
    PasteStyle,
    Front,
    Back,
    Hide,
    Lock,
    Delete,
}

const MENU: [(Command, &str); 10] = [
    (Command::Duplicate, "Duplicate"),
    (Command::Copy, "Copy"),
    (Command::Paste, "Paste"),
    (Command::CopyStyle, "Copy style"),
    (Command::PasteStyle, "Paste style"),
    (Command::Front, "Bring to front"),
    (Command::Back, "Send to back"),
    (Command::Hide, "Hide or show"),
    (Command::Lock, "Lock or unlock"),
    (Command::Delete, "Delete"),
];

enum Dialog {
    SavePreset(String),
    Import { layout: Layout, commands: Vec<String> },
    Close,
}

pub struct Builder {
    document: Document,
    saved: Document,
    history: History,
    preview: Preview,
    page: usize,
    selection: Vec<usize>,
    snap: Snap,
    tab: Tab,
    profile: usize,
    drag: Option<Drag>,
    clipboard: Vec<Widget>,
    style: Option<Style>,
    playing: bool,
    live: bool,
    changed_at: Option<f64>,
    presets: Vec<String>,
    dialog: Option<Dialog>,
    status: String,
    outputs: (Sender<(String, String)>, Receiver<(String, String)>),
    closing: bool,
    capture: Option<PathBuf>,
    frames: u32,
    #[cfg(test)]
    screen_area: Rect,
}

fn commands_in(layout: &Layout) -> Vec<String> {
    let mut commands = Vec::new();
    let mut layout = layout.clone();
    for widget in layout.pages.iter_mut().flat_map(|page| &mut page.widgets) {
        if let Kind::Command { script, .. } = &widget.kind {
            commands.push(script.clone());
        }
        widget.kind.visit_actions(&mut |action| match action {
            Action::Run(script) => commands.push(script.clone()),
            Action::Open(target) => commands.push(format!("open {target}")),
            Action::Shortcut(name) => commands.push(format!("shortcut {name}")),
            Action::Type(text) => commands.push(format!("type {text}")),
            _ => {}
        });
    }
    commands
}

fn backup(path: &Path) -> Result<(), String> {
    if !path.exists() {
        return Ok(());
    }
    let copy = path.with_added_extension("bak");
    std::fs::copy(path, copy).map(drop).map_err(|error| format!("backup: {error}"))
}

fn page_names(layout: &Layout) -> Vec<String> {
    layout.pages.iter().map(|page| page.name.clone()).collect()
}

fn retarget(layout: &mut Layout, target: impl Fn(u8) -> u8) {
    for widget in layout.pages.iter_mut().flat_map(|page| &mut page.widgets) {
        widget.kind.visit_actions(&mut |action| {
            if let Action::Page(page) = action {
                *page = target(*page);
            }
        });
    }
}

#[derive(Default)]
pub struct Launch {
    pub capture: Option<PathBuf>,
    pub page: usize,
    pub widget: Option<usize>,
    pub shows_shortcuts: bool,
}

impl Builder {
    pub fn new(context: &Context, launch: Launch) -> Result<Self, String> {
        context.set_theme(egui::Theme::Dark);
        let mut visuals = Visuals::dark();
        visuals.selection.bg_fill = ACCENT.gamma_multiply(0.35);
        visuals.selection.stroke = Stroke::new(1.0, Color32::WHITE);
        context.set_visuals(visuals);
        let mut status = String::new();
        let layout = load_layout(&layout_path()).unwrap_or_else(|error| {
            status = format!("{error}. The classic layout is shown.");
            Layout::classic()
        });
        let config = load_config(&config_path())?;
        let mut builder = Self::with_document(context, Document { layout, config })?;
        builder.status = status;
        builder.page = launch.page.min(builder.document.layout.pages.len() - 1);
        builder.selection.extend(launch.widget);
        builder.restore_bounds();
        if launch.shows_shortcuts {
            builder.tab = Tab::Shortcuts;
        }
        builder.capture = launch.capture;
        Ok(builder)
    }

    fn with_document(context: &Context, document: Document) -> Result<Self, String> {
        Ok(Self {
            history: History::new(document.clone()),
            saved: document.clone(),
            document,
            preview: Preview::new(context)?,
            page: 0,
            selection: Vec::new(),
            snap: Snap::Guides,
            tab: Tab::Widget,
            profile: 0,
            drag: None,
            clipboard: Vec::new(),
            style: None,
            playing: false,
            live: false,
            changed_at: None,
            presets: saved_presets(),
            dialog: None,
            status: String::new(),
            outputs: channel(),
            closing: false,
            capture: None,
            frames: 0,
            #[cfg(test)]
            screen_area: Rect::NOTHING,
        })
    }

    fn widgets(&self) -> &[Widget] {
        &self.document.layout.pages[self.page].widgets
    }

    fn widgets_mut(&mut self) -> &mut Vec<Widget> {
        &mut self.document.layout.pages[self.page].widgets
    }

    fn primary(&self) -> Option<usize> {
        self.selection.last().copied()
    }

    fn selected_widgets(&self) -> Vec<Widget> {
        let widgets = self.widgets();
        let mut order = self.selection.clone();
        order.sort_unstable();
        order.into_iter().filter_map(|index| widgets.get(index).cloned()).collect()
    }

    fn each_selected(&mut self, mut change: impl FnMut(&mut Widget)) {
        let selection = std::mem::take(&mut self.selection);
        let widgets = self.widgets_mut();
        for &index in &selection {
            if let Some(widget) = widgets.get_mut(index) {
                change(widget);
            }
        }
        self.selection = selection;
    }

    fn select_only(&mut self, index: Option<usize>) {
        self.selection.clear();
        self.selection.extend(index);
    }

    fn toggle(&mut self, index: usize) {
        match self.selection.iter().position(|&selected| selected == index) {
            Some(position) => {
                self.selection.remove(position);
            }
            None => self.selection.push(index),
        }
    }

    fn restore_bounds(&mut self) {
        self.page = self.page.min(self.document.layout.pages.len() - 1);
        let count = self.widgets().len();
        self.selection.retain(|&index| index < count);
        self.drag = None;
    }

    fn open_page(&mut self, page: usize) {
        if page != self.page {
            self.page = page;
            self.selection.clear();
            self.drag = None;
        }
    }

    fn replace_layout(&mut self, layout: Layout) {
        self.document.layout = layout.sanitized();
        self.page = 0;
        self.selection.clear();
        self.drag = None;
    }

    fn save(&mut self) {
        let result = (|| {
            if self.document.layout != self.saved.layout || !layout_path().exists() {
                backup(&layout_path())?;
                save_layout(&layout_path(), &self.document.layout)?;
            }
            if self.document.config != self.saved.config {
                backup(&config_path())?;
                save_config(&config_path(), &self.document.config)?;
            }
            Ok::<_, String>(())
        })();
        self.changed_at = None;
        match result {
            Ok(()) => {
                self.saved = self.document.clone();
                self.status = "Saved".into();
            }
            Err(error) => self.status = error,
        }
    }

    fn add(&mut self, entry: &Entry, center: Option<(f32, f32)>) {
        if self.widgets().len() >= MAX_WIDGETS {
            self.status = format!("A page holds {MAX_WIDGETS} widgets at most");
            return;
        }
        let (w, h) = entry.size;
        let (x, y) = center.unwrap_or((f32::from(SCREEN.0) / 2.0, f32::from(SCREEN.1) / 2.0));
        let place = |center: f32, size: u16| (center - f32::from(size) / 2.0).max(0.0) as u16;
        let area = Area::new(place(x, w), place(y, h), w, h).fitted();
        self.insert([Widget::new(area, (entry.kind)())]);
    }

    fn insert(&mut self, widgets: impl IntoIterator<Item = Widget>) {
        let first = self.widgets().len();
        self.widgets_mut().extend(widgets);
        self.widgets_mut().truncate(MAX_WIDGETS);
        self.selection = (first..self.widgets().len()).collect();
        self.tab = Tab::Widget;
    }

    fn insert_copies(&mut self, widgets: Vec<Widget>) {
        self.insert(widgets.into_iter().map(|mut widget| {
            let Area { x, y, .. } = widget.area;
            widget.area = Area { x: x + 12, y: y + 12, ..widget.area }.fitted();
            widget.locked = false;
            widget
        }));
    }

    fn delete_selected(&mut self) {
        let mut selection = std::mem::take(&mut self.selection);
        selection.sort_unstable();
        for index in selection.into_iter().rev() {
            if self.widgets().get(index).is_some_and(|widget| !widget.locked) {
                self.widgets_mut().remove(index);
            }
        }
    }

    fn restack(&mut self, to_front: bool) {
        let selection = std::mem::take(&mut self.selection);
        let widgets = std::mem::take(self.widgets_mut());
        let count = selection.len();
        let (mut chosen, mut rest) = (Vec::with_capacity(count), Vec::with_capacity(widgets.len()));
        for (index, widget) in widgets.into_iter().enumerate() {
            if selection.contains(&index) { chosen.push(widget) } else { rest.push(widget) }
        }
        let first = if to_front { rest.len() } else { 0 };
        rest.splice(first..first, chosen);
        *self.widgets_mut() = rest;
        self.selection = (first..first + count).collect();
    }

    fn arrange(&mut self, how: Arrange) {
        let widgets = self.widgets();
        let movable = |&index: &usize| widgets.get(index).is_some_and(|widget| !widget.locked);
        let selection: Vec<_> = self.selection.iter().copied().filter(movable).collect();
        let mut areas: Vec<_> = selection.iter().map(|&index| widgets[index].area).collect();
        arrange(&mut areas, how);
        for (index, area) in selection.into_iter().zip(areas) {
            self.widgets_mut()[index].area = area;
        }
    }

    fn run(&mut self, command: Command) {
        match command {
            Command::Duplicate => self.insert_copies(self.selected_widgets()),
            Command::Copy => self.clipboard = self.selected_widgets(),
            Command::Paste => self.insert_copies(self.clipboard.clone()),
            Command::CopyStyle => {
                self.style = self.primary().and_then(|index| self.widgets().get(index)).map(Style::of);
            }
            Command::PasteStyle => {
                if let Some(style) = self.style.clone() {
                    self.each_selected(|widget| style.apply(widget));
                }
            }
            Command::Front => self.restack(true),
            Command::Back => self.restack(false),
            Command::Hide => self.each_selected(|widget| widget.hidden = !widget.hidden),
            Command::Lock => self.each_selected(|widget| widget.locked = !widget.locked),
            Command::Delete => self.delete_selected(),
        }
    }

    fn move_to_page(&mut self, page: usize) {
        let mut widgets = self.selected_widgets();
        widgets.retain(|widget| !widget.locked);
        let target = &mut self.document.layout.pages[page].widgets;
        if target.len() + widgets.len() > MAX_WIDGETS {
            self.status = format!("A page holds {MAX_WIDGETS} widgets at most");
            return;
        }
        target.append(&mut widgets);
        self.delete_selected();
    }

    fn undo(&mut self) {
        if let Some(document) = self.history.undo() {
            self.document = document;
            self.restore_bounds();
        }
    }

    fn redo(&mut self) {
        if let Some(document) = self.history.redo() {
            self.document = document;
            self.restore_bounds();
        }
    }

    fn keyboard(&mut self, context: &Context) {
        if self.dialog.is_some() {
            return;
        }
        if context.input_mut(|input| input.consume_shortcut(&SAVE)) {
            self.save();
        }
        if context.egui_wants_keyboard_input() || self.playing {
            return;
        }
        if context.input_mut(|input| input.consume_shortcut(&REDO)) {
            self.redo();
        }
        if context.input_mut(|input| input.consume_shortcut(&UNDO)) {
            self.undo();
        }
        let is_duplicating = context.input_mut(|input| input.consume_shortcut(&DUPLICATE));
        let (is_copying, is_cutting, is_pasting) = context.input(|input| {
            let has = |test: fn(&Event) -> bool| input.events.iter().any(test);
            (
                has(|event| matches!(event, Event::Copy)),
                has(|event| matches!(event, Event::Cut)),
                has(|event| matches!(event, Event::Paste(_))),
            )
        });
        if context.input_mut(|input| input.consume_shortcut(&SELECT_ALL)) {
            self.selection = (0..self.widgets().len()).collect();
        }
        if context.input(|input| input.key_pressed(Key::Escape)) {
            self.selection.clear();
        }
        if !self.selection.is_empty() {
            if is_duplicating {
                self.run(Command::Duplicate);
            }
            if is_copying || is_cutting {
                let names: Vec<_> =
                    self.selected_widgets().iter().map(|widget| describe(&widget.kind)).collect();
                context.copy_text(names.join("\n"));
                self.run(Command::Copy);
            }
        }
        if is_pasting {
            self.run(Command::Paste);
        }
        let is_deleting = context
            .input(|input| input.key_pressed(Key::Delete) || input.key_pressed(Key::Backspace));
        if is_deleting || is_cutting {
            self.delete_selected();
        }
        let (x, y) = context.input(|input| {
            let step = if input.modifiers.shift { 8 } else { 1 };
            let axis = |less, more| {
                (i32::from(input.key_pressed(more)) - i32::from(input.key_pressed(less))) * step
            };
            (axis(Key::ArrowLeft, Key::ArrowRight), axis(Key::ArrowUp, Key::ArrowDown))
        });
        if (x, y) != (0, 0) {
            let areas = self.movable_areas();
            self.shift(&areas, Edges::NONE, (x, y), Snap::Off);
        }
    }

    fn movable_areas(&self) -> Vec<(usize, Area)> {
        let area = |&index: &usize| {
            let widget = self.widgets().get(index).filter(|widget| !widget.locked)?;
            Some((index, widget.area))
        };
        self.selection.iter().filter_map(area).collect()
    }

    fn shift(&mut self, from: &[(usize, Area)], edges: Edges, by: (i32, i32), snap: Snap) {
        let areas: Vec<_> = from.iter().map(|&(_, area)| area).collect();
        let Some(whole) = bounds(&areas) else { return };
        let others: Vec<_> = self
            .widgets()
            .iter()
            .enumerate()
            .filter(|(index, widget)| {
                !widget.hidden && from.iter().all(|(moving, _)| moving != index)
            })
            .map(|(_, widget)| widget.area)
            .collect();
        let target = drag(whole, edges, by, &others, snap);
        if let [(index, _)] = *from {
            self.widgets_mut()[index].area = target;
            return;
        }
        for &(index, area) in from {
            let place = |start: u16, from: u16, to: u16| start - from + to;
            self.widgets_mut()[index].area = Area {
                x: place(area.x, whole.x, target.x),
                y: place(area.y, whole.y, target.y),
                ..area
            };
        }
    }

    fn toolbar(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.menu_button("Presets", |ui| self.preset_menu(ui));
            ui.separator();
            if ui.add_enabled(self.history.can_undo(), Button::new("Undo")).clicked() {
                self.undo();
            }
            if ui.add_enabled(self.history.can_redo(), Button::new("Redo")).clicked() {
                self.redo();
            }
            ui.separator();
            if ui.selectable_label(self.playing, "Try it").clicked() {
                self.playing = !self.playing;
            }
            ui.separator();
            egui::ComboBox::from_id_salt("snap")
                .selected_text(match self.snap {
                    Snap::Off => "Free",
                    Snap::Guides => "Guides",
                    Snap::Grid => "Grid",
                })
                .width(70.0)
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.snap, Snap::Guides, "Guides");
                    ui.selectable_value(&mut self.snap, Snap::Grid, "Grid");
                    ui.selectable_value(&mut self.snap, Snap::Off, "Free");
                });
            if !self.selection.is_empty() {
                ui.menu_button("Align", |ui| self.arrange_menu(ui));
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let is_changed = self.document != self.saved;
                if ui.add_enabled(is_changed, Button::new("Save")).clicked() {
                    self.save();
                }
                ui.checkbox(&mut self.live, "Live on iPhone")
                    .on_hover_text("Save every change right away");
                let status = if is_changed && !self.live { "Not saved" } else { &self.status };
                ui.weak(status);
            });
        });
    }

    fn arrange_menu(&mut self, ui: &mut Ui) {
        for (how, name) in ALIGNMENTS {
            if ui.button(name).clicked() {
                self.arrange(how);
            }
        }
        if self.selection.len() > 1 {
            ui.separator();
            for (how, name) in DISTRIBUTIONS {
                if ui.button(name).clicked() {
                    self.arrange(how);
                }
            }
        }
    }

    fn selection_menu(&mut self, ui: &mut Ui) {
        for (command, name) in MENU {
            let is_enabled = match command {
                Command::Paste => !self.clipboard.is_empty(),
                Command::PasteStyle => self.style.is_some() && !self.selection.is_empty(),
                _ => !self.selection.is_empty(),
            };
            if ui.add_enabled(is_enabled, Button::new(name)).clicked() {
                self.run(command);
                ui.close();
            }
        }
        ui.add_enabled_ui(!self.selection.is_empty(), |ui| {
            ui.menu_button("Align", |ui| self.arrange_menu(ui));
            ui.menu_button("Move to page", |ui| {
                for (page, name) in page_names(&self.document.layout).into_iter().enumerate() {
                    if page != self.page && ui.button(name).clicked() {
                        self.move_to_page(page);
                        ui.close();
                    }
                }
            });
        });
    }

    fn preset_menu(&mut self, ui: &mut Ui) {
        for Preset { name, layout } in built_in() {
            if ui.button(name).clicked() {
                self.replace_layout(layout);
            }
        }
        if !self.presets.is_empty() {
            ui.separator();
        }
        for name in self.presets.clone() {
            ui.horizontal(|ui| {
                if ui.button(&name).clicked() {
                    match load_preset(&name) {
                        Ok(layout) => self.replace_layout(layout),
                        Err(error) => self.status = error,
                    }
                    ui.close();
                }
                if ui.small_button("Delete").clicked() {
                    self.status = delete_preset(&name).err().unwrap_or_default();
                    self.presets = saved_presets();
                }
            });
        }
        ui.separator();
        if ui.button("Save as preset...").clicked() {
            self.dialog = Some(Dialog::SavePreset(String::new()));
        }
        if ui.button("Import...").clicked() {
            ui.close();
            self.import();
        }
        if ui.button("Export...").clicked() {
            ui.close();
            let dialog = rfd::FileDialog::new().set_file_name("cockpit-layout.json");
            if let Some(path) = dialog.save_file() {
                let result = save_layout(&path, &self.document.layout);
                self.status = result.err().unwrap_or_else(|| "Exported".into());
            }
        }
    }

    fn import(&mut self) {
        let dialog = rfd::FileDialog::new().add_filter("Cockpit layout", &["json"]);
        let Some(path) = dialog.pick_file() else { return };
        match load_layout(&path) {
            Ok(layout) => {
                let commands = commands_in(&layout);
                if commands.is_empty() {
                    self.replace_layout(layout);
                } else {
                    self.dialog = Some(Dialog::Import { layout, commands });
                }
            }
            Err(error) => self.status = error,
        }
    }

    fn sidebar(&mut self, ui: &mut Ui) {
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            ui.strong("Pages");
            for index in 0..self.document.layout.pages.len() {
                let name = &self.document.layout.pages[index].name;
                let name = if name.is_empty() { "Untitled" } else { name };
                if ui.selectable_label(index == self.page, name).clicked() {
                    self.open_page(index);
                }
            }
            self.page_controls(ui);
            ui.separator();
            ui.strong("Add a widget");
            ui.weak("Click, or drag onto the screen");
            for (group, entries) in GROUPS {
                egui::CollapsingHeader::new(group).default_open(true).show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        for entry in entries {
                            let button = Button::new(entry.name).sense(Sense::click_and_drag());
                            let response = ui.add(button);
                            response.dnd_set_drag_payload::<&'static Entry>(entry);
                            if response.clicked() {
                                self.add(entry, None);
                            }
                        }
                    });
                });
            }
            ui.separator();
            ui.strong("Layers");
            for index in (0..self.widgets().len()).rev() {
                let widget = &self.widgets()[index];
                let mut label = describe(&widget.kind);
                if widget.hidden {
                    label.push_str(" (hidden)");
                }
                if widget.locked {
                    label.push_str(" (locked)");
                }
                let is_selected = self.selection.contains(&index);
                let response = ui.selectable_label(is_selected, label);
                if response.clicked() {
                    if ui.input(|input| input.modifiers.command || input.modifiers.shift) {
                        self.toggle(index);
                    } else {
                        self.select_only(Some(index));
                    }
                    self.tab = Tab::Widget;
                }
                if response.secondary_clicked() && !is_selected {
                    self.select_only(Some(index));
                }
                response.context_menu(|ui| self.selection_menu(ui));
            }
        });
    }

    fn page_controls(&mut self, ui: &mut Ui) {
        let page = self.page;
        let count = self.document.layout.pages.len();
        ui.add(
            TextEdit::singleline(&mut self.document.layout.pages[page].name).hint_text("Page name"),
        );
        ui.horizontal(|ui| {
            ui.add_enabled_ui(count < MAX_PAGES, |ui| {
                ui.menu_button("Add", |ui| {
                    let mut added = None;
                    if ui.button("Blank").clicked() {
                        added = Some(Page { name: format!("Page {}", count + 1), widgets: Vec::new() });
                    }
                    for (name, template) in PAGES {
                        if ui.button(name).clicked() {
                            added = Some(template());
                        }
                    }
                    if ui.button("Copy of this page").clicked() {
                        added = Some(self.document.layout.pages[page].clone());
                    }
                    if let Some(added) = added {
                        self.document.layout.pages.push(added);
                        self.open_page(count);
                    }
                });
            });
            if ui.add_enabled(page > 0, Button::new("Up")).clicked() {
                self.swap_pages(page - 1, page);
            }
            if ui.add_enabled(page + 1 < count, Button::new("Down")).clicked() {
                self.swap_pages(page, page + 1);
            }
            if ui.add_enabled(count > 1, Button::new("Delete")).clicked() {
                self.document.layout.pages.remove(page);
                let removed = page as u8;
                retarget(&mut self.document.layout, |target| target - u8::from(target > removed));
                self.selection.clear();
                self.restore_bounds();
            }
        });
    }

    fn swap_pages(&mut self, a: usize, b: usize) {
        self.document.layout.pages.swap(a, b);
        let (low, high) = (a as u8, b as u8);
        retarget(&mut self.document.layout, |target| match target {
            _ if target == low => high,
            _ if target == high => low,
            _ => target,
        });
        self.page = if self.page == a { b } else { a };
    }

    fn inspector(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.tab, Tab::Widget, "Widget");
            ui.selectable_value(&mut self.tab, Tab::Theme, "Theme");
            ui.selectable_value(&mut self.tab, Tab::Shortcuts, "Shortcuts");
        });
        ui.separator();
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| match self.tab {
            Tab::Widget => self.widget_tab(ui),
            Tab::Theme => theme_editor(ui, &mut self.document.layout),
            Tab::Shortcuts => shortcuts_editor(ui, &mut self.document.config, &mut self.profile),
        });
    }

    fn widget_tab(&mut self, ui: &mut Ui) {
        let names = page_names(&self.document.layout);
        let Some(index) = self.primary() else {
            ui.weak("Select a widget on the screen.");
            ui.weak("Shift-click or drag around several to edit them together.");
            return;
        };
        if self.selection.len() > 1 {
            ui.heading(format!("{} widgets", self.selection.len()));
            ui.label("Align");
            ui.horizontal_wrapped(|ui| {
                for (how, name) in ALIGNMENTS.into_iter().chain(DISTRIBUTIONS) {
                    if ui.button(name).clicked() {
                        self.arrange(how);
                    }
                }
            });
            ui.separator();
            ui.horizontal_wrapped(|ui| {
                for (command, name) in MENU {
                    if ui.button(name).clicked() {
                        self.run(command);
                    }
                }
            });
            return;
        }
        let count = self.widgets().len();
        let Some(widget) = self.widgets_mut().get_mut(index) else { return };
        let request = ui.push_id(index, |ui| widget_editor(ui, widget, &names)).inner;
        if let Some(Request::Test(script)) = request {
            let (sender, context) = (self.outputs.0.clone(), ui.ctx().clone());
            self.status = "Running...".into();
            std::thread::spawn(move || {
                let text = run_script(&script);
                let _ = sender.send((script, text));
                context.request_repaint();
            });
        }
        ui.separator();
        ui.horizontal(|ui| {
            if ui.button("Duplicate").clicked() {
                self.run(Command::Duplicate);
            }
            if ui.add_enabled(index + 1 < count, Button::new("Forward")).clicked() {
                self.widgets_mut().swap(index, index + 1);
                self.select_only(Some(index + 1));
            }
            if ui.add_enabled(index > 0, Button::new("Backward")).clicked() {
                self.widgets_mut().swap(index, index - 1);
                self.select_only(Some(index - 1));
            }
            if ui.button("Delete").clicked() {
                self.delete_selected();
            }
        });
    }

    fn screen(&mut self, ui: &mut Ui) {
        let (width, height) = (f32::from(SCREEN.0), f32::from(SCREEN.1));
        let available = ui.available_rect_before_wrap().shrink(28.0);
        let zoom = (available.width() / width).min(available.height() / height).max(0.2);
        let screen = Rect::from_center_size(available.center(), vec2(width, height) * zoom);
        #[cfg(test)]
        {
            self.screen_area = screen;
        }
        let bezel = screen.expand(12.0);
        ui.painter().rect_filled(bezel, 22.0, Color32::from_gray(8));
        ui.painter().rect_stroke(
            bezel,
            22.0,
            Stroke::new(1.5, Color32::from_gray(70)),
            StrokeKind::Outside,
        );
        let now = ui.input(|input| input.time);
        if self.playing {
            let page = self.preview.play(&self.document, self.page, self.profile, now);
            self.open_page(page);
            ui.ctx().request_repaint();
        } else {
            let is_building = self
                .primary()
                .and_then(|index| self.widgets().get(index))
                .is_some_and(|widget| matches!(widget.kind, Kind::Build { .. }));
            self.preview.show(&self.document, self.page, self.profile, is_building);
        }
        let whole = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        ui.painter().image(self.preview.texture.id(), screen, whole, Color32::WHITE);

        let response = ui.interact(available.expand(28.0), Id::unique("screen"), Sense::click_and_drag());
        if self.snap == Snap::Grid && !self.playing {
            let stroke = Stroke::new(0.5, Color32::from_white_alpha(14));
            for x in (GRID..width as i32).step_by(GRID as usize) {
                let x = screen.left() + x as f32 * zoom;
                ui.painter().vline(x, screen.y_range(), stroke);
            }
            for y in (GRID..height as i32).step_by(GRID as usize) {
                let y = screen.top() + y as f32 * zoom;
                ui.painter().hline(screen.x_range(), y, stroke);
            }
        }
        if self.playing {
            self.forward_touch(&response, screen, zoom, now);
        } else {
            self.edit(ui, &response, screen, zoom);
        }
    }

    fn forward_touch(&mut self, response: &Response, screen: Rect, zoom: f32, now: f64) {
        let Some(position) = response.interact_pointer_pos() else { return };
        let point = (position - screen.min) / zoom;
        let phase = if response.is_pointer_button_down_on() {
            let is_new = response.ctx.input(|input| input.pointer.any_pressed());
            if is_new { TouchPhase::Began } else { TouchPhase::Moved }
        } else {
            TouchPhase::Ended
        };
        self.preview.touch(phase, point.x, point.y, now);
    }

    fn hit(&self, point: Vec2, is_repeated: bool) -> Option<usize> {
        let contains = |widget: &Widget| {
            let area = widget.area;
            let inside = |value: f32, start: u16, length: u16| {
                value >= f32::from(start) && value < f32::from(start) + f32::from(length)
            };
            inside(point.x, area.x, area.w) && inside(point.y, area.y, area.h)
        };
        let is_overlay = |widget: &Widget| widget.kind == Kind::Build { always: false };
        let widgets = self.widgets();
        let stack = |overlays: bool| {
            let matching = move |&index: &usize| {
                contains(&widgets[index])
                    && (!widgets[index].hidden || self.selection.contains(&index))
                    && is_overlay(&widgets[index]) == overlays
            };
            (0..widgets.len()).rev().filter(matching)
        };
        let candidates: Vec<_> = stack(false).chain(stack(true)).collect();
        let current =
            self.primary().and_then(|s| candidates.iter().position(|&index| index == s));
        match current {
            Some(position) if is_repeated => {
                candidates.get((position + 1) % candidates.len()).copied()
            }
            Some(position) => candidates.get(position).copied(),
            None => candidates.first().copied(),
        }
    }

    fn edit(&mut self, ui: &Ui, response: &Response, screen: Rect, zoom: f32) {
        let on_screen = |area: Area| {
            let corner = screen.min + vec2(f32::from(area.x), f32::from(area.y)) * zoom;
            Rect::from_min_size(corner, vec2(f32::from(area.w), f32::from(area.h)) * zoom)
        };
        let handle = |position: Pos2| {
            let [index] = self.selection[..] else { return None };
            let widget = self.widgets().get(index).filter(|widget| !widget.locked)?;
            let rect = on_screen(widget.area);
            if !rect.expand(REACH).contains(position) {
                return None;
            }
            let near = |a: f32, b: f32| (a - b).abs() <= REACH.min(rect.size().min_elem() / 3.0);
            let edges = Edges {
                left: near(position.x, rect.left()),
                right: near(position.x, rect.right()),
                top: near(position.y, rect.top()),
                bottom: near(position.y, rect.bottom()),
            };
            (edges != Edges::NONE).then_some(edges)
        };
        let hovered = response.hover_pos().filter(|_| self.drag.is_none());
        let edges = hovered.and_then(handle);
        let cursor = edges.map(cursor);
        let point = |position: Pos2| (position - screen.min) / zoom;

        if response.drag_started()
            && let Some(origin) = ui.input(|input| input.pointer.press_origin())
        {
            let edges = handle(origin);
            if edges.is_none() {
                let hit = self.hit(point(origin), false);
                if hit.is_none_or(|index| !self.selection.contains(&index)) {
                    self.select_only(hit);
                }
            }
            self.tab = Tab::Widget;
            self.drag = Some(if self.selection.is_empty() {
                Drag::Marquee { origin }
            } else {
                let areas = self.movable_areas();
                Drag::Widgets { origin, areas, edges: edges.unwrap_or(Edges::NONE) }
            });
        }
        let is_adding = ui.input(|input| input.modifiers.command || input.modifiers.shift);
        if (response.clicked() || response.secondary_clicked())
            && let Some(position) = response.interact_pointer_pos()
        {
            if response.secondary_clicked() {
                let hit = self.hit(point(position), false);
                if hit.is_none_or(|index| !self.selection.contains(&index)) {
                    self.select_only(hit);
                }
            } else if is_adding {
                if let Some(index) = self.hit(point(position), false) {
                    self.toggle(index);
                }
            } else {
                let is_repeated = self.selection.len() == 1;
                self.select_only(self.hit(point(position), is_repeated));
            }
            self.tab = Tab::Widget;
        }
        response.context_menu(|ui| self.selection_menu(ui));
        let mut marquee = None;
        if let Some(state) = self.drag.take()
            && let Some(position) = response.interact_pointer_pos()
        {
            match &state {
                Drag::Widgets { origin, areas, edges } => {
                    let delta = (position - *origin) / zoom;
                    let by = (delta.x.round() as i32, delta.y.round() as i32);
                    let is_free = ui.input(|input| input.modifiers.alt);
                    self.shift(areas, *edges, by, if is_free { Snap::Off } else { self.snap });
                }
                Drag::Marquee { origin } => {
                    let area = Rect::from_two_pos(*origin, position);
                    let widgets = self.widgets().iter().enumerate();
                    self.selection = widgets
                        .filter(|(_, widget)| {
                            !widget.hidden && on_screen(widget.area).intersects(area)
                        })
                        .map(|(index, _)| index)
                        .collect();
                    marquee = Some(area);
                }
            }
            if !response.drag_stopped() {
                self.drag = Some(state);
            }
        }
        if let Some(entry) = response.dnd_release_payload::<&'static Entry>()
            && let Some(position) = ui.input(|input| input.pointer.latest_pos())
        {
            let center = point(position);
            self.add(&entry, Some((center.x, center.y)));
        }

        let painter = ui.painter();
        if let Some(area) = marquee {
            painter.rect_filled(area, 2.0, ACCENT.gamma_multiply(0.12));
            painter.rect_stroke(area, 2.0, Stroke::new(1.0, ACCENT), StrokeKind::Middle);
        }
        let hovered = hovered.and_then(|position| self.hit(point(position), false));
        if let Some(widget) = hovered.and_then(|index| self.widgets().get(index)) {
            let stroke = Stroke::new(1.0, Color32::from_white_alpha(110));
            painter.rect_stroke(on_screen(widget.area), 4.0, stroke, StrokeKind::Middle);
        }
        if self.selection.len() > 1 {
            for widget in self.selection.iter().filter_map(|&index| self.widgets().get(index)) {
                let stroke = Stroke::new(1.5, ACCENT);
                painter.rect_stroke(on_screen(widget.area), 2.0, stroke, StrokeKind::Middle);
            }
        } else if let Some(widget) = self.primary().and_then(|index| self.widgets().get(index)) {
            let rect = on_screen(widget.area);
            painter.rect_stroke(rect, 2.0, Stroke::new(1.5, ACCENT), StrokeKind::Middle);
            let handles = [rect.left(), rect.center().x, rect.right()];
            for x in handles.into_iter().filter(|_| !widget.locked) {
                for y in [rect.top(), rect.center().y, rect.bottom()] {
                    let corner = pos2(x, y);
                    if corner != rect.center() {
                        let dot = Rect::from_center_size(corner, Vec2::splat(HANDLE * 2.0));
                        painter.rect_filled(dot, 2.0, ACCENT);
                    }
                }
            }
            if self.drag.is_some() {
                let Area { x, y, w, h } = widget.area;
                let text = format!("{x}, {y}   {w} x {h}");
                let below = pos2(screen.center().x, screen.bottom() + 20.0);
                painter.text(below, Align2::CENTER_CENTER, text, FontId::proportional(13.0), ACCENT);
            }
        }
        if self.widgets().is_empty() {
            let hint = "Drag a widget here";
            let font = FontId::proportional(18.0);
            painter.text(screen.center(), Align2::CENTER_CENTER, hint, font, Color32::GRAY);
        }
        if let Some(cursor) = cursor {
            ui.ctx().set_cursor_icon(cursor);
        }
    }

    fn dialogs(&mut self, context: &Context) {
        let Some(mut dialog) = self.dialog.take() else { return };
        let mut is_open = true;
        let modal = Modal::new(Id::unique("dialog")).show(context, |ui| {
            ui.set_width(360.0);
            match &mut dialog {
                Dialog::SavePreset(name) => {
                    ui.heading("Save as preset");
                    let field = ui.add(TextEdit::singleline(name).hint_text("Name"));
                    field.request_focus();
                    if self.presets.contains(name) {
                        ui.weak("This replaces the preset with the same name.");
                    }
                    let is_confirmed = ui.input(|input| input.key_pressed(Key::Enter));
                    ui.horizontal(|ui| {
                        if ui.button("Save").clicked() || is_confirmed {
                            match save_preset(name, &self.document.layout) {
                                Ok(()) => {
                                    self.presets = saved_presets();
                                    self.status = format!("Preset {name} saved");
                                    is_open = false;
                                }
                                Err(error) => self.status = error,
                            }
                        }
                        is_open &= !ui.button("Cancel").clicked();
                    });
                    ui.weak(&self.status);
                }
                Dialog::Import { layout, commands } => {
                    ui.heading("This layout runs commands on your Mac");
                    ui.label("Only continue if you trust where it comes from.");
                    ScrollArea::vertical().max_height(220.0).show(ui, |ui| {
                        for command in commands.iter() {
                            ui.code(command);
                        }
                    });
                    ui.horizontal(|ui| {
                        if ui.button("Import").clicked() {
                            self.replace_layout(layout.clone());
                            is_open = false;
                        }
                        is_open &= !ui.button("Cancel").clicked();
                    });
                }
                Dialog::Close => {
                    ui.heading("Save your changes?");
                    ui.horizontal(|ui| {
                        if ui.button("Save").clicked() {
                            self.save();
                            self.closing = self.saved == self.document;
                            is_open = false;
                        }
                        if ui.button("Discard").clicked() {
                            self.closing = true;
                            is_open = false;
                        }
                        is_open &= !ui.button("Cancel").clicked();
                    });
                }
            }
        });
        if is_open && !modal.should_close() {
            self.dialog = Some(dialog);
        }
        if self.closing {
            context.send_viewport_cmd(ViewportCommand::Close);
        }
    }

    fn finish_frame(&mut self, context: &Context) {
        while let Ok((script, text)) = self.outputs.1.try_recv() {
            self.preview.set_output(script, text);
            self.status = "Command finished".into();
            context.request_repaint();
        }
        let (now, is_dragging) = context.input(|input| (input.time, input.pointer.any_down()));
        if !is_dragging {
            self.history.settle(&self.document, now);
        }
        if self.live && self.document != self.saved && !is_dragging {
            let since = *self.changed_at.get_or_insert(now);
            if now - since >= SAVE_DELAY {
                self.save();
            } else {
                context.request_repaint_after_secs((SAVE_DELAY - (now - since)) as f32);
            }
        }
        let is_closing = context.input(|input| input.viewport().close_requested());
        if is_closing && !self.closing && self.capture.is_none() && self.document != self.saved {
            context.send_viewport_cmd(ViewportCommand::CancelClose);
            self.dialog = Some(Dialog::Close);
        }
    }

    fn take_capture(&mut self, context: &Context) {
        let Some(path) = self.capture.clone() else { return };
        self.frames += 1;
        context.request_repaint();
        if self.frames == 10 {
            let closing = context.clone();
            context.request_screenshot(move |image| {
                let bytes: Vec<u8> = image.pixels().iter().flat_map(|pixel| pixel.to_array()).collect();
                let header = format!(
                    "P7\nWIDTH {}\nHEIGHT {}\nDEPTH 4\nMAXVAL 255\nTUPLTYPE RGB_ALPHA\nENDHDR\n",
                    image.resolution()[0],
                    image.resolution()[1]
                );
                if let Err(error) = std::fs::write(&path, [header.as_bytes(), &bytes].concat()) {
                    eprintln!("capture: {error}");
                }
                closing.send_viewport_cmd(ViewportCommand::Close);
            });
        }
    }
}

fn cursor(edges: Edges) -> CursorIcon {
    match edges {
        Edges { left: true, top: true, .. } | Edges { right: true, bottom: true, .. } => {
            CursorIcon::ResizeNwSe
        }
        Edges { right: true, top: true, .. } | Edges { left: true, bottom: true, .. } => {
            CursorIcon::ResizeNeSw
        }
        Edges { left: true, .. } | Edges { right: true, .. } => CursorIcon::ResizeHorizontal,
        _ => CursorIcon::ResizeVertical,
    }
}

impl Builder {
    fn frame(&mut self, ui: &mut Ui) {
        let context = ui.ctx().clone();
        self.keyboard(&context);
        Panel::top("toolbar").show(ui, |ui| self.toolbar(ui));
        Panel::left("sidebar").default_size(230.0).show(ui, |ui| self.sidebar(ui));
        Panel::right("inspector").default_size(300.0).show(ui, |ui| self.inspector(ui));
        let frame = Frame::NONE.fill(Color32::from_gray(20));
        CentralPanel::default().frame(frame).show(ui, |ui| self.screen(ui));
        self.dialogs(&context);
        self.finish_frame(&context);
        self.take_capture(&context);
    }
}

impl eframe::App for Builder {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        self.frame(ui);
    }
}

#[cfg(test)]
mod tests {
    use cockpit_config::Config;
    use cockpit_proto::Hold;
    use eframe::egui::{PointerButton, RawInput};

    use super::*;

    struct Session {
        context: Context,
        builder: Builder,
        time: f64,
    }

    impl Session {
        fn new() -> Self {
            let context = Context::default();
            let document = Document { layout: Layout::classic(), config: Config::default() };
            let builder = Builder::with_document(&context, document).unwrap();
            let mut session = Self { context, builder, time: 0.0 };
            for _ in 0..3 {
                session.step(Vec::new(), Modifiers::NONE);
            }
            session
        }

        fn step(&mut self, mut events: Vec<Event>, modifiers: Modifiers) {
            events.insert(0, Event::ModifiersChanged(modifiers));
            self.time += 0.05;
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1320.0, 780.0))),
                time: Some(self.time),
                events,
                ..RawInput::default()
            };
            let builder = &mut self.builder;
            let mut output = self.context.run_ui(input, |ui| builder.frame(ui));
            output.textures_delta.clear();
        }

        fn at(&self, x: f32, y: f32) -> Pos2 {
            let screen = self.builder.screen_area;
            screen.min + vec2(x, y) * (screen.width() / f32::from(SCREEN.0))
        }

        fn button(&mut self, pos: Pos2, pressed: bool) {
            let button = PointerButton::Primary;
            let modifiers = Modifiers::NONE;
            self.step(vec![Event::PointerButton { pos, button, pressed, modifiers }], modifiers);
        }

        fn drag(&mut self, from: (f32, f32), to: (f32, f32)) {
            let (from, to) = (self.at(from.0, from.1), self.at(to.0, to.1));
            self.step(vec![Event::PointerMoved(from)], Modifiers::NONE);
            self.button(from, true);
            for part in 1..=4 {
                let position = from.lerp(to, part as f32 / 4.0);
                self.step(vec![Event::PointerMoved(position)], Modifiers::NONE);
            }
            self.button(to, false);
            self.time += 2.0;
            self.step(Vec::new(), Modifiers::NONE);
        }

        fn click(&mut self, x: f32, y: f32) {
            let position = self.at(x, y);
            self.step(vec![Event::PointerMoved(position)], Modifiers::NONE);
            self.button(position, true);
            self.button(position, false);
            self.time += 2.0;
        }

        fn key(&mut self, key: Key, modifiers: Modifiers) {
            let event = |pressed| Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers,
            };
            self.step(vec![event(true)], modifiers);
            self.step(vec![event(false)], modifiers);
            self.time += 2.0;
        }

        fn area(&self, index: usize) -> Area {
            self.builder.widgets()[index].area
        }
    }

    #[test]
    fn widgets_can_be_moved_resized_and_restored_with_the_mouse_and_keyboard() {
        let mut session = Session::new();
        let original = session.builder.document.clone();
        session.drag((600.0, 350.0), (300.0, 200.0));
        let lamps = 7;
        assert_eq!(session.builder.selection, [lamps]);
        let moved = session.area(lamps);
        assert!(moved.x.abs_diff(174) <= 5 && moved.y.abs_diff(150) <= 5, "{moved:?}");
        assert_eq!((moved.w, moved.h), (248, 100));

        let corner = (f32::from(moved.x + moved.w), f32::from(moved.y + moved.h));
        session.drag(corner, (corner.0 + 60.0, corner.1 + 40.0));
        let resized = session.area(lamps);
        assert_eq!((resized.x, resized.y), (moved.x, moved.y));
        assert!(resized.w.abs_diff(308) <= 6 && resized.h.abs_diff(140) <= 6, "{resized:?}");

        session.key(Key::ArrowRight, Modifiers::NONE);
        assert_eq!(session.area(lamps).x, resized.x + 1);
        session.key(Key::Delete, Modifiers::NONE);
        assert_eq!(session.builder.widgets().len(), 7);
        for _ in 0..4 {
            session.key(Key::Z, Modifiers::COMMAND);
        }
        assert_eq!(session.builder.document, original);
        session.key(Key::Z, Modifiers::COMMAND | Modifiers::SHIFT);
        assert_eq!(session.area(lamps), moved);
    }

    #[test]
    fn clicking_again_reaches_the_hidden_build_card() {
        let mut session = Session::new();
        session.click(100.0, 260.0);
        assert_eq!(session.builder.selection, [1]);
        session.click(100.0, 260.0);
        assert_eq!(session.builder.selection, [5]);
    }

    #[test]
    fn trying_the_layout_changes_page_without_editing_it() {
        let mut session = Session::new();
        let original = session.builder.document.clone();
        session.builder.playing = true;
        session.step(Vec::new(), Modifiers::NONE);
        session.drag((600.0, 200.0), (200.0, 200.0));
        assert_eq!(session.builder.page, 1);
        assert_eq!(session.builder.document, original);
    }

    #[test]
    fn several_widgets_move_together_and_locked_ones_stay() {
        let mut session = Session::new();
        session.key(Key::A, Modifiers::COMMAND);
        assert_eq!(session.builder.selection.len(), 8);
        session.click(100.0, 100.0);
        session.builder.selection = vec![1, 2];
        let before = [session.area(1), session.area(2)];
        session.drag((60.0, 260.0), (60.0, 200.0));
        let after = [session.area(1), session.area(2)];
        assert!(after[0].y < before[0].y);
        assert_eq!(before[1].x - before[0].x, after[1].x - after[0].x);
        assert_eq!(before[0].y - after[0].y, before[1].y - after[1].y);

        session.builder.selection = vec![1];
        session.builder.run(Command::Lock);
        session.key(Key::ArrowRight, Modifiers::NONE);
        session.key(Key::Delete, Modifiers::NONE);
        assert_eq!(session.area(1), after[0]);
    }

    #[test]
    fn layers_styles_and_pages_keep_the_selected_widgets() {
        let mut session = Session::new();
        let builder = &mut session.builder;
        let first = builder.widgets()[0].kind.clone();
        builder.selection = vec![0];
        builder.run(Command::Front);
        assert_eq!(builder.widgets()[builder.primary().unwrap()].kind, first);
        assert_eq!(builder.primary(), Some(7));
        builder.each_selected(|widget| widget.fill = Some([1, 2, 3]));
        builder.run(Command::CopyStyle);
        builder.selection = vec![2, 3];
        builder.run(Command::PasteStyle);
        assert!([2, 3].iter().all(|&index| builder.widgets()[index].fill == Some([1, 2, 3])));
        let target = builder.document.layout.pages[1].widgets.len();
        builder.move_to_page(1);
        assert_eq!(builder.widgets().len(), 6);
        assert_eq!(builder.document.layout.pages[1].widgets.len(), target + 2);
    }

    #[test]
    fn every_inspector_opens_without_changing_the_document() {
        let mut session = Session::new();
        let original = session.builder.document.clone();
        for page in 0..original.layout.pages.len() {
            session.builder.open_page(page);
            for index in 0..session.builder.widgets().len() {
                session.builder.select_only(Some(index));
                session.step(Vec::new(), Modifiers::NONE);
            }
        }
        for tab in [Tab::Theme, Tab::Shortcuts] {
            session.builder.tab = tab;
            session.step(Vec::new(), Modifiers::NONE);
        }
        assert_eq!(session.builder.document, original);
    }

    #[test]
    fn page_buttons_follow_their_page() {
        let mut session = Session::new();
        let builder = &mut session.builder;
        let kind = Kind::Button {
            label: "go".into(),
            action: Action::Steps(vec![Action::Run("true".into())]),
            icon: None,
            hold: Some(Hold::Action(Action::Page(3))),
        };
        builder.insert([Widget::new(Area::new(0, 0, 50, 50), kind)]);
        let target = |builder: &Builder| match builder.document.layout.pages[0].widgets.last() {
            Some(Widget { kind: Kind::Button { hold: Some(Hold::Action(Action::Page(page))), .. }, .. }) => *page,
            _ => unreachable!(),
        };
        builder.swap_pages(3, 4);
        assert_eq!(target(builder), 4);
        assert_eq!(commands_in(&builder.document.layout), ["true"]);
    }
}
