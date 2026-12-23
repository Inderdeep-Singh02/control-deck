//! The window's Buttons pages: what the phone shows, what can be added, and ready-made layouts.

use std::collections::HashMap;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use eframe::egui::text::{LayoutJob, TextWrapping};
use eframe::egui::{
    self, Align, Align2, Color32, ColorImage, Context, FontId, Frame, Galley, Key, Layout as Flow, Margin, Pos2, Rect,
    Response, RichText, Role, ScrollArea, Sense, Stroke, StrokeKind, TextEdit, TextureHandle, TextureOptions, Ui, Vec2,
    WidgetInfo, pos2, vec2,
};
use serde_json::{Value, json};

use crate::controls::{self, App, CONTROLS, Layout};
use crate::link::{Snapshot, Wish};
use crate::window::{BLUE_HOVER, CARD, CONTROL, CONTROL_HOVER, EDGE, MUTED, TEXT, quiet, semibold, text_button, wish};
use crate::{pc, symbols};

const COLUMNS: usize = 4;
const GAP: f32 = 8.0;
/// Buttons get a little lower to avoid scrolling.
const TILE_HEIGHTS: std::ops::RangeInclusive<f32> = 56.0..=66.0;
/// Longer names don't fit on a phone's button.
const LONGEST_NAME: usize = 24;

// ------------------------------------------------------------ apps and pictures

enum Ask {
    Apps,
    /// An app's ID, and how many pixels wide its picture should be.
    Picture(String, u32),
}

enum Answer {
    Apps(Vec<App>),
    Picture(String, Option<ColorImage>),
}

/// The laptop's apps and their pictures. Both take a while to get, so a thread of their own does that.
struct Shelf {
    ask: Sender<Ask>,
    answers: Receiver<Answer>,
    /// None until they have been found.
    apps: Option<Vec<App>>,
    layouts: Vec<Layout>,
    /// By app ID. None for one that is on its way or doesn't exist.
    pictures: HashMap<String, Option<TextureHandle>>,
}

fn picture(app: &str, side: u32) -> Option<ColorImage> {
    let picture = image::load_from_memory(&pc::app_icon(app)?).ok()?;
    let small = picture.resize(side, side, image::imageops::FilterType::Triangle).into_rgba8();
    Some(ColorImage::from_rgba_unmultiplied([small.width() as usize, small.height() as usize], &small))
}

impl Shelf {
    fn new(context: &Context) -> Self {
        let ((ask, asked), (answer, answers), context) = (channel(), channel(), context.clone());
        std::thread::spawn(move || {
            pc::prepare_thread();
            for ask in asked {
                let found = pc::tidily(|| match ask {
                    Ask::Apps => Answer::Apps(pc::installed_apps()),
                    Ask::Picture(app, side) => {
                        let picture = picture(&app, side);
                        Answer::Picture(app, picture)
                    }
                });
                if answer.send(found).is_err() {
                    return;
                }
                context.request_repaint();
            }
        });
        let _ = ask.send(Ask::Apps);
        Self { ask, answers, apps: None, layouts: Vec::new(), pictures: HashMap::new() }
    }

    fn take_answers(&mut self, context: &Context) {
        while let Ok(answer) = self.answers.try_recv() {
            match answer {
                Answer::Apps(apps) => {
                    self.layouts = controls::layouts(&apps);
                    self.apps = Some(apps);
                }
                Answer::Picture(app, picture) => {
                    let texture = picture.map(|picture| context.load_texture(&app, picture, TextureOptions::LINEAR));
                    self.pictures.insert(app, texture);
                }
            }
        }
    }

    /// What the phone shows on this button.
    fn paint(&mut self, ui: &Ui, button: &Value, centre: Pos2, side: f32) {
        let named = button["icon"].as_str();
        let (None, Some(app)) = (named, button["app"].as_str()) else {
            return symbols::paint(ui, named.unwrap_or("key"), centre, side, TEXT);
        };
        match self.pictures.get(app) {
            Some(Some(texture)) => {
                let size = texture.resolution_vec2() * (side / texture.resolution_vec2().max_elem());
                let whole = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
                ui.painter().image(texture.id(), Rect::from_center_size(centre, size), whole, Color32::WHITE);
            }
            Some(None) => symbols::paint(ui, "app", centre, side, MUTED),
            None => {
                // Enough for the largest place it is shown in.
                let pixels = (28.0 * ui.pixels_per_point()).round() as u32;
                let _ = self.ask.send(Ask::Picture(app.into(), pixels));
                self.pictures.insert(app.into(), None);
            }
        }
    }
}

// ------------------------------------------------------------------ the pages

#[derive(Clone, Copy, PartialEq)]
enum Page {
    Buttons,
    Add,
    Layouts,
}

/// A button, with a number so it can be followed while it moves.
struct Tile {
    id: u64,
    button: Value,
}

struct Drag {
    id: u64,
    /// Where on the button it was grabbed.
    grip: Vec2,
    before: Vec<Value>,
}

pub struct Picker {
    page: Page,
    tiles: Vec<Tile>,
    last_id: u64,
    /// When our own change was sent, until it comes back from the deck.
    sent: Option<Instant>,
    chosen: Option<u64>,
    /// When its name last changed, until that is saved.
    renamed: Option<Instant>,
    drag: Option<Drag>,
    undo: Vec<Vec<Value>>,
    search: String,
    show_controls: bool,
    /// Put the cursor in the search field.
    begin_search: bool,
    shelf: Shelf,
    lively: bool,
}

/// One line of text, cut off with "…" where it no longer fits.
fn line(ui: &Ui, text: &str, font: FontId, colour: Color32, width: f32) -> std::sync::Arc<Galley> {
    let mut job = LayoutJob::simple_singleline(text.into(), font, colour);
    job.wrap = TextWrapping::truncate_at_width(width);
    ui.painter().layout_job(job)
}

fn icon_button(ui: &mut Ui, symbol: &str, label: &str) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(32.0, 32.0), Sense::click());
    response.widget_info(|| WidgetInfo::labeled(Role::Button, true, label));
    if response.hovered() || response.has_focus() {
        ui.painter().rect_filled(rect, 9, CONTROL);
    }
    symbols::paint(ui, symbol, rect.center(), 19.0, TEXT);
    response
}

/// Returns whether the person wants to go back.
fn header(ui: &mut Ui, title: &str, act: impl FnOnce(&mut Ui)) -> bool {
    let mut back = ui.input(|input| input.key_pressed(Key::Escape));
    ui.allocate_ui_with_layout(vec2(ui.available_width(), 32.0), Flow::left_to_right(Align::Center), |ui| {
        back |= icon_button(ui, "back", "Back").clicked();
        ui.label(RichText::new(title).size(17.0).family(semibold()));
        ui.with_layout(Flow::right_to_left(Align::Center), act);
    });
    ui.add_space(4.0);
    back
}

fn heading(ui: &mut Ui, text: &str) {
    ui.add_space(6.0);
    ui.label(RichText::new(text).size(12.5).color(MUTED));
}

impl Picker {
    pub fn new(context: &Context, lively: bool) -> Self {
        Self {
            page: Page::Buttons,
            tiles: Vec::new(),
            last_id: 0,
            sent: None,
            chosen: None,
            renamed: None,
            drag: None,
            undo: Vec::new(),
            search: String::new(),
            show_controls: false,
            begin_search: false,
            shelf: Shelf::new(context),
            lively,
        }
    }

    /// Tells the pages apart.
    pub fn page(&self) -> u8 {
        self.page as u8
    }

    fn buttons(&self) -> Vec<Value> {
        self.tiles.iter().map(|tile| tile.button.clone()).collect()
    }

    fn fill(&mut self, buttons: &[Value]) {
        self.tiles.clear();
        for button in buttons {
            self.add(button.clone());
        }
        (self.chosen, self.drag) = (None, None);
    }

    fn add(&mut self, button: Value) {
        self.last_id += 1;
        self.tiles.push(Tile { id: self.last_id, button });
    }

    /// Sends the buttons to the deck. `before` is what Undo brings back.
    fn save(&mut self, before: Vec<Value>, wish_for: fn(Vec<Value>) -> Wish) {
        let buttons = self.buttons();
        if buttons != before {
            self.undo.push(before);
            self.send(wish_for(buttons));
        }
    }

    fn send(&mut self, change: Wish) {
        wish(change);
        (self.sent, self.renamed) = (Some(Instant::now()), None);
    }

    /// Takes over changes made elsewhere, such as in deck.json, but never in the middle of our own.
    fn keep_up(&mut self, now: &Snapshot) {
        if self.drag.is_some() || self.renamed.is_some() {
            return;
        }
        if now.buttons == self.buttons() {
            self.sent = None;
        } else if self.sent.is_none_or(|sent| sent.elapsed() > Duration::from_secs(3)) {
            self.fill(&now.buttons);
            self.sent = None;
        }
    }

    fn finish_renaming(&mut self) {
        if self.renamed.is_some() {
            self.send(Wish::Buttons(self.buttons()));
        }
    }

    /// Returns false once the person goes back to the main page.
    pub fn show(&mut self, ui: &mut Ui, now: &Snapshot) -> bool {
        self.shelf.take_answers(ui.ctx());
        self.keep_up(now);
        let mut stay = true;
        match self.page {
            Page::Buttons => stay = self.buttons_page(ui, now),
            Page::Add => self.add_page(ui),
            Page::Layouts => self.layouts_page(ui, now),
        }
        if let Some(renamed) = self.renamed {
            if !stay || self.page != Page::Buttons || renamed.elapsed() > Duration::from_millis(900) {
                self.finish_renaming();
            } else {
                ui.ctx().request_repaint_after_secs(0.3);
            }
        }
        stay
    }

    fn buttons_page(&mut self, ui: &mut Ui, now: &Snapshot) -> bool {
        let mut undo = false;
        let back = header(ui, "Buttons", |ui| {
            if text_button(ui, "Layouts", BLUE_HOVER, "Layouts".into()).clicked() {
                (self.page, self.chosen) = (Page::Layouts, None);
            }
            undo = !self.undo.is_empty() && text_button(ui, "Undo", MUTED, "Undo".into()).clicked();
        });
        if undo && let Some(before) = self.undo.pop() {
            self.fill(&before);
            self.send(Wish::Buttons(before));
        }
        let height = ui.available_height() - 66.0;
        ui.allocate_ui(vec2(ui.available_width(), height), |ui| {
            ui.set_min_height(height);
            ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| self.grid(ui));
        });
        let frame = Frame::new().fill(CARD).stroke(Stroke::new(1.0, EDGE)).corner_radius(14);
        frame.inner_margin(Margin::symmetric(14, 6)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.allocate_ui_with_layout(vec2(ui.available_width(), 38.0), Flow::right_to_left(Align::Center), |ui| {
                if self.chosen.is_some() {
                    self.chosen_button(ui);
                } else {
                    ui.with_layout(Flow::left_to_right(Align::Center), |ui| match &now.deck_problem {
                        Some(problem) => quiet(ui, problem, crate::window::AMBER),
                        None if self.tiles.is_empty() => quiet(ui, "Add a button, or start with a layout.", MUTED),
                        None => quiet(ui, "Drag to move. Click to rename or remove.", MUTED),
                    });
                }
            });
        });
        !back
    }

    /// The name of the button that was clicked, and Remove.
    fn chosen_button(&mut self, ui: &mut Ui) {
        let Some(place) = self.tiles.iter().position(|tile| Some(tile.id) == self.chosen) else {
            self.chosen = None;
            return;
        };
        let mut name = self.tiles[place].button["label"].as_str().unwrap_or_default().to_string();
        let mut removed = text_button(ui, "Remove", MUTED, format!("Remove {name}")).clicked();
        let field = TextEdit::singleline(&mut name).char_limit(LONGEST_NAME).desired_width(f32::INFINITY);
        let field = ui.add(field.background_color(CONTROL).margin(Margin::symmetric(10, 6)));
        field.widget_info(|| WidgetInfo::labeled(Role::TextInput, true, "Name of the button"));
        if field.changed() {
            if self.renamed.is_none() {
                self.undo.push(self.buttons());
            }
            self.tiles[place].button["label"] = json!(name);
            self.renamed = Some(Instant::now());
        }
        if field.lost_focus() {
            self.finish_renaming();
        }
        removed |= !field.has_focus() && ui.input(|input| input.key_pressed(Key::Delete));
        if removed {
            let before = self.buttons();
            self.tiles.remove(place);
            self.chosen = None;
            self.save(before, Wish::Buttons);
        }
    }

    /// The buttons as the phone shows them. They make room for the one being dragged.
    fn grid(&mut self, ui: &mut Ui) {
        let rows = (self.tiles.len() + 1).div_ceil(COLUMNS);
        let fitting = (ui.available_height() + GAP) / rows as f32 - GAP;
        let high = fitting.floor().clamp(*TILE_HEIGHTS.start(), *TILE_HEIGHTS.end());
        let bar = if fitting < high { 10.0 } else { 0.0 }; // room for the scroll bar
        let wide = ((ui.available_width() - bar - GAP * (COLUMNS - 1) as f32) / COLUMNS as f32).floor();
        let height = rows as f32 * (high + GAP) - GAP;
        let (space, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
        let place = |slot: usize| {
            vec2((slot % COLUMNS) as f32 * (wide + GAP), (slot / COLUMNS) as f32 * (high + GAP))
        };
        let size = vec2(wide, high);
        let (id, pointer) = (ui.scope_id(), ui.input(|input| input.pointer.interact_pos()));

        let (mut started, mut stopped, mut clicked) = (None, false, None);
        let mut held = None;
        for slot in 0..self.tiles.len() {
            let tile = &self.tiles[slot];
            let (id, goal) = (id.with(tile.id), place(slot));
            let seconds = if self.lively { 0.16 } else { 0.0 };
            let x = ui.ctx().animate_value_with_time(id.with("x"), goal.x, seconds);
            let y = ui.ctx().animate_value_with_time(id.with("y"), goal.y, seconds);
            let mut rect = Rect::from_min_size(space.min + vec2(x, y), size);
            let response = ui.interact(Rect::from_min_size(space.min + goal, size), id, Sense::click_and_drag());
            let name = tile.button["label"].as_str().unwrap_or_default();
            response.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("{name} button")));
            if response.drag_started()
                && let Some(from) = ui.input(|input| input.pointer.press_origin())
            {
                started = Some(Drag { id: tile.id, grip: from - rect.min, before: self.buttons() });
            }
            stopped |= response.drag_stopped();
            if response.clicked() {
                clicked = Some(tile.id);
            }
            if let (Some(drag), Some(pointer)) = (&self.drag, pointer)
                && drag.id == tile.id
            {
                rect = Rect::from_min_size(pointer - drag.grip, size);
                held = Some((slot, rect));
                continue; // painted last, above the others
            }
            let lit = response.hovered() && self.drag.is_none();
            self.tile(ui, slot, rect, if lit { CONTROL_HOVER } else { CONTROL }, response.has_focus());
        }

        let last = Rect::from_min_size(space.min + place(self.tiles.len()), size);
        let add = ui.interact(last, id.with("add"), Sense::click());
        add.widget_info(|| WidgetInfo::labeled(Role::Button, true, "Add a button"));
        let lit = add.hovered() || add.has_focus();
        ui.painter().rect_stroke(last, 14, Stroke::new(1.5, if lit { MUTED } else { EDGE }), StrokeKind::Inside);
        symbols::paint(ui, "plus", last.center(), 22.0, if lit { TEXT } else { MUTED });
        if add.clicked() {
            (self.page, self.begin_search, self.chosen) = (Page::Add, true, None);
            self.search.clear();
        }

        if let Some((slot, rect)) = held {
            self.tile(ui, slot, rect, CONTROL_HOVER, false);
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
            ui.scroll_to_rect(rect, None);
            let distance = |slot: &usize| (space.min + place(*slot) + size / 2.0).distance(rect.center());
            let nearest = (0..self.tiles.len()).min_by(|a, b| distance(a).total_cmp(&distance(b))).unwrap_or(slot);
            let tile = self.tiles.remove(slot);
            self.tiles.insert(nearest, tile);
            ui.ctx().request_repaint();
        }
        if let Some(clicked) = clicked {
            self.finish_renaming();
            self.chosen = (self.chosen != Some(clicked)).then_some(clicked);
        }
        if let Some(drag) = started {
            self.finish_renaming();
            (self.chosen, self.drag) = (None, Some(drag));
        }
        if stopped && let Some(drag) = self.drag.take() {
            self.save(drag.before, Wish::Buttons);
        }
    }

    fn tile(&mut self, ui: &Ui, slot: usize, rect: Rect, colour: Color32, focused: bool) {
        let tile = &self.tiles[slot];
        ui.painter().rect_filled(rect, 14, colour);
        if self.chosen == Some(tile.id) || focused {
            ui.painter().rect_stroke(rect, 14, Stroke::new(2.0, BLUE_HOVER), StrokeKind::Inside);
        }
        let name = tile.button["label"].as_str().unwrap_or_default();
        let text = line(ui, name, FontId::proportional(11.5), TEXT, rect.width() - 10.0);
        let at = pos2(rect.center().x - text.size().x / 2.0, rect.bottom() - 7.0 - text.size().y);
        ui.painter().galley(at, text, TEXT);
        self.shelf.paint(ui, &self.tiles[slot].button, pos2(rect.center().x, rect.top() + (rect.height() - 16.0) / 2.0), 25.0);
    }

    // --------------------------------------------------------------------- adding

    fn add_page(&mut self, ui: &mut Ui) {
        if header(ui, "Add a button", |_| {}) {
            self.page = Page::Buttons;
            return;
        }
        let field = TextEdit::singleline(&mut self.search).hint_text("Search, or type a website or shortcut");
        let field = field.desired_width(f32::INFINITY).background_color(CONTROL).margin(Margin::symmetric(12, 9));
        let field = ui.add(field);
        field.widget_info(|| WidgetInfo::labeled(Role::TextInput, true, "Search"));
        if std::mem::take(&mut self.begin_search) {
            field.request_focus();
        }
        let search = self.search.trim().to_lowercase();
        if search.is_empty() {
            ui.horizontal(|ui| {
                for (name, controls) in [("Apps", false), ("Controls", true)] {
                    let here = self.show_controls == controls;
                    let text = RichText::new(name).family(semibold()).color(if here { TEXT } else { MUTED });
                    let tab = ui.add(egui::Button::new(text).frame(here));
                    tab.widget_info(|| WidgetInfo::selected(Role::Tab, true, here, name));
                    if tab.clicked() {
                        self.show_controls = controls;
                    }
                }
            });
        }
        // Which list it is, so each keeps its own scroll position.
        let list = (search.is_empty(), self.show_controls);
        ScrollArea::vertical().id_salt(list).auto_shrink([false, false]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            for (heading_text, choices) in self.choices(&search) {
                if let Some(text) = heading_text {
                    heading(ui, text);
                }
                for (name, button) in choices {
                    self.choice(ui, &name, button);
                }
            }
        });
    }

    /// (a heading, [(its full name, the button)])
    fn choices(&self, search: &str) -> Vec<(Option<&'static str>, Vec<(String, Value)>)> {
        let app = |app: &App| (app.name.clone(), controls::app_button(app));
        let control = |control: &controls::Control| (control.label.to_string(), control.button());
        let apps = self.shelf.apps.as_deref();
        if search.is_empty() && self.show_controls {
            let mut groups: Vec<(Option<&'static str>, Vec<_>)> = Vec::new();
            for each in CONTROLS {
                match groups.last_mut() {
                    Some((group, choices)) if *group == Some(each.group) => choices.push(control(each)),
                    _ => groups.push((Some(each.group), vec![control(each)])),
                }
            }
            return groups;
        }
        let Some(apps) = apps else { return vec![(Some("Looking for your apps"), vec![])] };
        if search.is_empty() {
            let used: Vec<_> = controls::most_used(apps).into_iter().take(6).map(app).collect();
            let mut lists = vec![(Some("All apps"), apps.iter().map(app).collect())];
            if !used.is_empty() {
                lists.insert(0, (Some("Most used"), used));
            }
            return lists;
        }
        let mut found: Vec<_> = Vec::new();
        if let Some(button) = controls::typed(&self.search, |combo| pc::parse_keys(combo).is_ok()) {
            let verb = if button["open"].is_string() { "Open" } else { "Press" };
            found.push((format!("{verb} {}", button["label"].as_str().unwrap_or_default()), button));
        }
        // Names that start with it first, then the ones that only contain it.
        let rank = |name: &str| {
            let name = name.to_lowercase();
            let at_word = name.split([' ', '-', '.']).any(|word| word.starts_with(search));
            if name.starts_with(search) { Some(0) } else if at_word { Some(1) } else { name.contains(search).then_some(2) }
        };
        let every = CONTROLS.iter().map(|each| (each.label, control(each))).chain(apps.iter().map(|each| (&*each.name, app(each))));
        let mut matches: Vec<_> = every.filter_map(|(name, choice)| Some((rank(name)?, choice))).collect();
        matches.sort_by_key(|(rank, _)| *rank);
        found.extend(matches.into_iter().map(|(_, choice)| choice));
        let nothing = found.is_empty().then_some("Nothing found");
        vec![(nothing, found)]
    }

    /// One thing to add, or to take off again if it is already there.
    fn choice(&mut self, ui: &mut Ui, name: &str, button: Value) {
        let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width() - 10.0, 42.0), Sense::click());
        let same = |tile: &Tile| controls::action(&tile.button) == controls::action(&button);
        let there = self.tiles.iter().any(same);
        response.widget_info(|| WidgetInfo::selected(Role::CheckBox, true, there, name));
        if ui.is_rect_visible(rect) {
            let lit = response.hovered() || response.has_focus();
            if lit {
                ui.painter().rect_filled(rect, 10, CARD);
            }
            let middle = rect.center().y;
            self.shelf.paint(ui, &button, pos2(rect.left() + 22.0, middle), 24.0);
            let text = line(ui, name, FontId::proportional(14.0), TEXT, rect.width() - 92.0);
            ui.painter().galley(pos2(rect.left() + 46.0, middle - text.size().y / 2.0), text, TEXT);
            let (mark, colour) = if there { ("check", BLUE_HOVER) } else { ("plus", if lit { TEXT } else { MUTED }) };
            symbols::paint(ui, mark, pos2(rect.right() - 20.0, middle), 18.0, colour);
        }
        if response.clicked() {
            let before = self.buttons();
            if there {
                self.tiles.retain(|tile| controls::action(&tile.button) != controls::action(&button));
            } else {
                self.add(button);
            }
            self.save(before, Wish::Buttons);
        }
    }

    // -------------------------------------------------------------------- layouts

    fn layouts_page(&mut self, ui: &mut Ui, now: &Snapshot) {
        if header(ui, "Layouts", |_| {}) {
            self.page = Page::Buttons;
            return;
        }
        if self.shelf.apps.is_none() {
            return quiet(ui, "Looking for your apps", MUTED);
        }
        let present = self.buttons();
        // Once a layout was picked, only buttons the person arranged themselves are worth keeping.
        let ready_made = self.shelf.layouts.iter().any(|layout| layout.buttons == present);
        let mut choices: Vec<(&str, Vec<Value>)> = Vec::new();
        if !now.earlier_buttons.is_empty() && now.earlier_buttons != present {
            choices.push(("Your earlier buttons", now.earlier_buttons.clone()));
        }
        choices.extend(self.shelf.layouts.iter().map(|layout| (layout.name, layout.buttons.clone())));
        ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            for (name, buttons) in choices {
                if self.layout(ui, name, &buttons, buttons == present) {
                    self.fill(&buttons);
                    self.save(present.clone(), if ready_made { Wish::Buttons } else { Wish::Layout });
                    self.page = Page::Buttons;
                }
            }
        });
    }

    /// A card with a layout's name and its first few buttons. Returns whether it was picked.
    fn layout(&mut self, ui: &mut Ui, name: &str, buttons: &[Value], present: bool) -> bool {
        const SMALL: f32 = 19.0;
        const STEP: f32 = 31.0;
        let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width() - 10.0, 74.0), Sense::click());
        response.widget_info(|| WidgetInfo::selected(Role::Button, true, present, format!("{name} layout")));
        let lit = response.hovered() || response.has_focus();
        ui.painter().rect_filled(rect, 14, if lit { CONTROL } else { CARD });
        let edge = if present { Stroke::new(1.5, BLUE_HOVER) } else { Stroke::new(1.0, EDGE) };
        ui.painter().rect_stroke(rect, 14, edge, StrokeKind::Inside);
        let font = FontId::new(14.5, semibold());
        ui.painter().text(rect.left_top() + vec2(14.0, 11.0), Align2::LEFT_TOP, name, font, TEXT);
        let room = ((rect.width() - 28.0) / STEP).floor() as usize;
        let shown = if buttons.len() > room { room - 1 } else { buttons.len() };
        let middle = rect.bottom() - 23.0;
        for (index, button) in buttons.iter().take(shown).enumerate() {
            let centre = pos2(rect.left() + 14.0 + SMALL / 2.0 + index as f32 * STEP, middle);
            self.shelf.paint(ui, button, centre, SMALL);
        }
        if buttons.len() > shown {
            let at = pos2(rect.left() + 14.0 + SMALL / 2.0 + shown as f32 * STEP, middle);
            let more = format!("+{}", buttons.len() - shown);
            ui.painter().text(at, Align2::CENTER_CENTER, more, FontId::proportional(12.5), MUTED);
        }
        response.clicked()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{Event, Modifiers, PointerButton, RawInput};

    /// The page without a window, and a pointer to use it with.
    struct Hand {
        context: Context,
        picker: Picker,
        deck: Snapshot,
        time: f64,
        /// Where each named thing is.
        places: HashMap<String, Pos2>,
    }

    impl Hand {
        fn new(names: &[&str]) -> Self {
            let context = Context::default();
            crate::window::set_up(&context);
            context.enable_accesskit();
            let buttons = names.iter().map(|name| json!({"label": name, "icon": "star", "do": "play"})).collect();
            let deck = Snapshot { buttons, ..Default::default() };
            let mut hand = Self { picker: Picker::new(&context, true), context, deck, time: 0.0, places: HashMap::new() };
            hand.frame(&[]);
            hand.rest();
            hand
        }

        fn frame(&mut self, events: &[Event]) {
            self.time += 0.02;
            let screen = Rect::from_min_size(Pos2::ZERO, vec2(380.0, 580.0));
            let input =
                RawInput { screen_rect: Some(screen), time: Some(self.time), events: events.to_vec(), ..Default::default() };
            let output = self.context.run_ui(input, |ui| _ = self.picker.show(ui, &self.deck));
            for (_, node) in output.platform_output.accesskit_update.iter().flat_map(|update| &update.nodes) {
                if let (Some(name), Some(at)) = (node.label(), node.bounds()) {
                    self.places.insert(name.into(), pos2((at.x0 + at.x1) as f32 / 2.0, (at.y0 + at.y1) as f32 / 2.0));
                }
            }
            output.drop_without_applying_deltas();
        }

        /// Long enough for anything that moves to arrive.
        fn rest(&mut self) {
            (0..20).for_each(|_| self.frame(&[]));
        }

        fn button(&mut self, at: Pos2, pressed: bool) {
            let (button, modifiers) = (PointerButton::Primary, Modifiers::NONE);
            self.frame(&[Event::PointerMoved(at), Event::PointerButton { pos: at, button, pressed, modifiers }]);
        }

        fn click(&mut self, name: &str) {
            let at = self.places[name];
            self.button(at, true);
            self.button(at, false);
            self.rest();
        }

        fn drag(&mut self, name: &str, onto: &str) {
            let (from, to) = (self.places[name], self.places[onto]);
            self.button(from, true);
            for step in 1..=10 {
                self.frame(&[Event::PointerMoved(from.lerp(to, step as f32 / 10.0))]);
            }
            self.button(to, false);
            self.rest();
        }

        fn names(&self) -> String {
            let names: Vec<_> = self.picker.tiles.iter().map(|tile| tile.button["label"].as_str().unwrap()).collect();
            names.join(" ")
        }
    }

    #[test]
    fn buttons_can_be_dragged_and_put_back() {
        let mut hand = Hand::new(&["A", "B", "C", "D", "E", "F"]);
        assert_eq!(hand.names(), "A B C D E F");
        hand.drag("A button", "C button");
        assert_eq!(hand.names(), "B C A D E F");
        hand.drag("F button", "B button"); // from the second row to the first
        assert_eq!(hand.names(), "F B C A D E");
        assert_eq!(hand.picker.undo.len(), 2, "each drag is saved once");
        hand.drag("A button", "A button");
        assert_eq!(hand.picker.undo.len(), 2, "nothing moved, nothing saved");
        hand.click("Undo");
        hand.click("Undo");
        assert_eq!(hand.names(), "A B C D E F");
    }

    #[test]
    fn a_click_chooses_a_button_to_remove() {
        let mut hand = Hand::new(&["A", "B", "C"]);
        hand.click("B button");
        assert_eq!(hand.picker.chosen, Some(hand.picker.tiles[1].id));
        hand.click("Remove B");
        assert_eq!(hand.names(), "A C");
        hand.click("Undo");
        assert_eq!(hand.names(), "A B C");
        // A change made in deck.json shows up, but not while a button is being dragged.
        let at = hand.places["A button"];
        hand.button(at, true);
        hand.frame(&[Event::PointerMoved(at + vec2(30.0, 0.0))]);
        hand.picker.sent = None;
        hand.deck.buttons.truncate(1);
        hand.rest();
        assert_eq!(hand.names(), "A B C");
        hand.button(at, false);
        hand.rest();
        assert_eq!(hand.names(), "A");
    }
}
