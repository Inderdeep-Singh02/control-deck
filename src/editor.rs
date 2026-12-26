//! The window's layout editor: the Deck's pages as the phone shows them, and what can be put on them.
//! Next to it there are layouts and themes to choose from, see gallery.rs.

mod drawing;
mod gallery;

use std::collections::HashMap;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use eframe::egui::text::{LayoutJob, TextWrapping};
use eframe::egui::{
    self, Align, Align2, Color32, ColorImage, Context, CursorIcon, FontId, Frame, Galley, Key, LayerId, Layout as Flow,
    Margin, Order, Pos2, Rect, Response, RichText, Role, ScrollArea, Sense, Stroke, StrokeKind, TextEdit, TextureHandle,
    TextureOptions, Ui, UiBuilder, Vec2, WidgetInfo, pos2, vec2,
};
use serde_json::{Value, json};

use crate::controls::{self, App, CARDS, CONTROLS, Layout};
use crate::grid::{self, Size};
use crate::link::{Room, Snapshot, Wish};
use crate::window::{AMBER, BLUE_HOVER, CARD, CONTROL, EDGE, MUTED, TEXT, semibold, text_button, wish};
use crate::themes::{self, Theme};
use crate::{buttons, pc, symbols};

/// What the window grows to, so the phone and the list fit next to each other.
pub const WINDOW: Vec2 = vec2(860.0, 740.0);
/// With less than this there is only room for one of the two.
const SIDE_BY_SIDE: f32 = 660.0;
const LIST: f32 = 330.0;
/// Around the buttons on the phone's screen, in its own pixels.
const EDGES: f32 = 14.0;
const MOST_PAGES: usize = 8;
const LONGEST_PAGE_NAME: usize = 16;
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

    fn name_of(&self, app: &str) -> String {
        let known = self.apps.iter().flatten().find(|known| known.id == app);
        let last = || app.rsplit(['\\', '/', '.']).find(|part| !part.eq_ignore_ascii_case("exe")).unwrap_or(app).to_string();
        known.map_or_else(last, |known| controls::short_name(&known.name))
    }

    /// What the phone shows on this button.
    fn paint(&mut self, ui: &Ui, button: &Value, centre: Pos2, side: f32, ink: Color32) {
        let named = button["icon"].as_str();
        let (None, Some(app)) = (named, button["app"].as_str()) else {
            return symbols::paint(ui, named.unwrap_or("key"), centre, side, ink);
        };
        match self.pictures.get(app) {
            Some(Some(texture)) => {
                let size = texture.resolution_vec2() * (side / texture.resolution_vec2().max_elem());
                let whole = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
                ui.painter().image(texture.id(), Rect::from_center_size(centre, size), whole, Color32::WHITE);
            }
            Some(None) => symbols::paint(ui, "app", centre, side, drawing::quieter(ink)),
            None => {
                // Enough for the largest place it is shown in.
                let pixels = (44.0 * ui.pixels_per_point()).round() as u32;
                let _ = self.ask.send(Ask::Picture(app.into(), pixels));
                self.pictures.insert(app.into(), None);
            }
        }
    }
}

// ------------------------------------------------------------------ the pages

/// A button or card, with a number so it can be followed while it moves.
struct Tile {
    id: u64,
    button: Value,
}

struct Page {
    id: u64,
    name: String,
    sliders: bool,
    /// It comes up by itself while one of these is in front.
    apps: Vec<String>,
    tiles: Vec<Tile>,
}

impl Page {
    fn sizes(&self) -> Vec<Size> {
        self.tiles.iter().map(|tile| buttons::size(&tile.button)).collect()
    }

    fn buttons(&self) -> Vec<Value> {
        self.tiles.iter().map(|tile| tile.button.clone()).collect()
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Chosen {
    Tile(u64),
    /// Volume and brightness across the top.
    Sliders,
}

/// Something on its way to another place, or being made larger or smaller.
struct Move {
    id: u64,
    resizing: bool,
    /// Where on the tile it was grabbed, as a part of its size.
    grip: Vec2,
    before: Vec<Value>,
    /// From the list, so it goes away again if it isn't dropped on the phone.
    new: bool,
    /// How things were laid out when it began. They hold still until it is over.
    measure: Option<Measure>,
}

/// How a page is laid out, in the window's own pixels.
#[derive(Clone, Copy)]
struct Measure {
    columns: usize,
    cell: Vec2,
    gap: f32,
    scale: f32,
}

impl Measure {
    fn new(room: &Room, sliders: bool, sizes: &[Size], scale: f32) -> Self {
        let high = room.high - if sliders { room.sliders } else { 0.0 };
        let (columns, row) = grid::arrange(room.wide, high, room.gap, sizes);
        let wide = (room.wide - room.gap * (columns - 1) as f32) / columns as f32;
        Self { columns, cell: vec2(wide, row) * scale, gap: room.gap * scale, scale }
    }

    fn place(&self, (column, row): Size, (wide, high): Size) -> Rect {
        let step = self.cell + Vec2::splat(self.gap);
        let size = vec2(wide.min(self.columns) as f32, high as f32) * step - Vec2::splat(self.gap);
        Rect::from_min_size((vec2(column as f32, row as f32) * step).to_pos2(), size)
    }

    fn places(&self, sizes: &[Size]) -> (Vec<Rect>, f32) {
        let (places, rows) = grid::pack(self.columns, sizes);
        let rects = places.iter().zip(sizes).map(|(&place, &size)| self.place(place, size)).collect();
        (rects, rows as f32 * (self.cell.y + self.gap) - self.gap)
    }

    /// Where in the row of things to put this one, so that it lands nearest to `centre`.
    fn nearest(&self, sizes: &[Size], from: usize, centre: Pos2) -> usize {
        let mut others = sizes.to_vec();
        let moved = others.remove(from);
        let distance = |index: usize| {
            let mut sizes = others.clone();
            sizes.insert(index, moved);
            // Whole pixels, because several places can turn out the same.
            self.places(&sizes).0[index].center().distance(centre).round() as i64
        };
        (0..=others.len()).min_by_key(|&index| (distance(index), index.abs_diff(from))).unwrap_or(from)
    }

    /// The size that ends nearest to `corner`.
    fn size_to(&self, tile: Rect, corner: Pos2) -> Size {
        let step = self.cell + Vec2::splat(self.gap);
        let cells = |length: f32, step: f32| ((length + self.gap) / step).round().max(1.0) as usize;
        (cells(corner.x - tile.min.x, step.x).min(self.columns), cells(corner.y - tile.min.y, step.y))
    }
}

#[derive(Clone, Copy, PartialEq)]
enum List {
    Apps,
    Controls,
    Cards,
}

/// A heading, and what is under it: its full name and the button.
type Group = (Option<&'static str>, Vec<(String, Value)>);

const LISTS: [(&str, List); 3] = [("Apps", List::Apps), ("Controls", List::Controls), ("Cards", List::Cards)];

/// What the window shows of all this.
#[derive(Clone, Copy, PartialEq)]
pub enum View {
    /// The ready-made layouts.
    Gallery,
    /// One of them.
    Layout(usize),
    Edit,
    Themes,
}

pub struct Editor {
    /// How the person got where they are, which is last. Back goes the same way.
    trail: Vec<View>,
    theme: &'static Theme,
    pages: Vec<Page>,
    /// The page on the phone's screen.
    open: usize,
    last_id: u64,
    /// When our own change was sent, until it comes back from the deck.
    sent: Option<Instant>,
    chosen: Option<Chosen>,
    /// When a name last changed, until that is saved.
    renamed: Option<Instant>,
    moving: Option<Move>,
    undo: Vec<Vec<Value>>,
    search: String,
    list: List,
    /// The list, in a window with room for only one of the two.
    adding: bool,
    /// The list is there to choose the apps this page comes up with.
    picking: bool,
    /// Put the cursor in the search field.
    begin_search: bool,
    sideways: bool,
    shelf: Shelf,
    lively: bool,
    /// Where the phone's screen and the pages' names were drawn.
    screen: Rect,
    names: Vec<Rect>,
}

/// One line of text, cut off with "…" where it no longer fits.
fn line(ui: &Ui, text: &str, font: FontId, colour: Color32, width: f32) -> std::sync::Arc<Galley> {
    let mut job = LayoutJob::simple_singleline(text.into(), font, colour);
    job.wrap = TextWrapping::truncate_at_width(width);
    ui.painter().layout_job(job)
}

pub fn icon_button(ui: &mut Ui, symbol: &str, label: &str, on: bool) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(32.0, 32.0), Sense::click());
    response.widget_info(|| WidgetInfo::selected(Role::Button, true, on, label));
    if on || response.hovered() || response.has_focus() {
        ui.painter().rect_filled(rect, 9, CONTROL);
    }
    symbols::paint(ui, symbol, rect.center(), 19.0, if on || response.hovered() { TEXT } else { MUTED });
    response.on_hover_text(label)
}

fn heading(ui: &mut Ui, text: &str) {
    ui.add_space(6.0);
    ui.label(RichText::new(text).size(12.5).color(MUTED));
}

/// A name to change. Returns whether it did, and whether the person is done with it.
fn name_field(ui: &mut Ui, name: &mut String, longest: usize, label: &str) -> (bool, bool, bool) {
    let field = TextEdit::singleline(name).char_limit(longest).desired_width(ui.available_width());
    let field = ui.add(field.background_color(CONTROL).margin(Margin::symmetric(10, 6)));
    field.widget_info(|| WidgetInfo::labeled(Role::TextInput, true, label));
    (field.changed(), field.lost_focus(), field.has_focus())
}

/// One of several to choose from.
fn pill(ui: &mut Ui, name: &str, label: &str, here: bool) -> Response {
    let text = line(ui, name, FontId::new(13.5, semibold()), if here { TEXT } else { MUTED }, 130.0);
    let (rect, response) = ui.allocate_exact_size(vec2(text.size().x + 24.0, 30.0), Sense::click());
    response.widget_info(|| WidgetInfo::selected(Role::Tab, true, here, label));
    if here || response.hovered() || response.has_focus() {
        ui.painter().rect_filled(rect, 15, CONTROL);
    }
    ui.painter().galley(rect.center() - text.size() / 2.0, text, TEXT);
    response
}

/// "Width  -  2  +"
fn stepper(ui: &mut Ui, name: &str, value: usize, smallest: usize) -> usize {
    let mut wanted = value;
    ui.label(RichText::new(name).size(13.5).color(MUTED));
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        ui.spacing_mut().button_padding.x = 9.0;
        for (sign, to, able) in [("−", value.wrapping_sub(1), value > smallest), ("+", value + 1, value < buttons::LARGEST)] {
            let button = ui.add_enabled(able, egui::Button::new(sign).min_size(vec2(28.0, 28.0)));
            let word = if sign == "+" { "More" } else { "Less" };
            button.widget_info(|| WidgetInfo::labeled(Role::Button, able, format!("{word} {}", name.to_lowercase())));
            if button.clicked() {
                wanted = to;
            }
            if sign != "+" {
                let (space, _) = ui.allocate_exact_size(vec2(24.0, 28.0), Sense::hover());
                ui.painter().text(space.center(), Align2::CENTER_CENTER, value, FontId::proportional(14.0), TEXT);
            }
        }
    });
    wanted
}

impl Editor {
    pub fn new(context: &Context, lively: bool, view: View) -> Self {
        Self {
            trail: vec![view],
            theme: themes::named(""),
            pages: Vec::new(),
            open: 0,
            last_id: 0,
            sent: None,
            chosen: None,
            renamed: None,
            moving: None,
            undo: Vec::new(),
            search: String::new(),
            list: List::Apps,
            adding: false,
            picking: false,
            begin_search: false,
            sideways: false,
            shelf: Shelf::new(context),
            lively,
            screen: Rect::NOTHING,
            names: Vec::new(),
        }
    }

    fn new_id(&mut self) -> u64 {
        self.last_id += 1;
        self.last_id
    }

    fn page(&mut self) -> &mut Page {
        &mut self.pages[self.open]
    }

    /// As they go in deck.json.
    fn written(&self) -> Vec<Value> {
        let write = |page: &Page| buttons::page_with(buttons::page(&page.name, page.sliders, page.buttons()), &page.apps);
        self.pages.iter().map(write).collect()
    }

    fn tiles(&mut self, buttons: &[Value]) -> Vec<Tile> {
        buttons.iter().map(|button| Tile { id: self.new_id(), button: button.clone() }).collect()
    }

    fn fill(&mut self, pages: &[Value]) {
        self.pages = pages
            .iter()
            .map(|page| Page {
                id: self.new_id(),
                name: page["name"].as_str().unwrap_or_default().into(),
                sliders: page["sliders"].as_bool().unwrap_or(true),
                apps: serde_json::from_value(page["apps"].clone()).unwrap_or_default(),
                tiles: self.tiles(page["buttons"].as_array().map_or(&[], Vec::as_slice)),
            })
            .collect();
        self.open = self.open.min(self.pages.len().saturating_sub(1));
        (self.chosen, self.moving) = (None, None);
    }

    /// Sends the pages to the deck. `before` is what Undo brings back.
    fn save(&mut self, before: Vec<Value>, earlier: Option<Vec<Value>>) {
        let pages = self.written();
        if pages != before {
            self.undo.push(before);
            self.send(Wish::Pages(pages, earlier));
        }
    }

    /// Does something to the pages and saves them.
    fn change(&mut self, act: impl FnOnce(&mut Self)) {
        self.finish_renaming();
        let before = self.written();
        act(self);
        self.save(before, None);
    }

    fn send(&mut self, change: Wish) {
        wish(change);
        (self.sent, self.renamed) = (Some(Instant::now()), None);
    }

    /// Takes over changes made elsewhere, such as in deck.json, but never in the middle of our own.
    fn keep_up(&mut self, now: &Snapshot) {
        if self.moving.is_some() || self.renamed.is_some() {
            return;
        }
        if now.pages == self.written() {
            self.sent = None;
        } else if self.sent.is_none_or(|sent| sent.elapsed() > Duration::from_secs(3)) {
            self.fill(&now.pages);
            self.sent = None;
        }
    }

    fn renaming(&mut self, before: Vec<Value>) {
        if self.renamed.is_none() {
            self.undo.push(before);
        }
        self.renamed = Some(Instant::now());
    }

    fn finish_renaming(&mut self) {
        if self.renamed.is_some() {
            self.send(Wish::Pages(self.written(), None));
        }
    }

    /// Returns false once the person goes back to the main page.
    pub fn show(&mut self, ui: &mut Ui, now: &Snapshot) -> bool {
        self.shelf.take_answers(ui.ctx());
        self.keep_up(now);
        self.theme = themes::named(&now.theme);
        if self.pages.is_empty() {
            return true; // the deck is still making its first buttons
        }
        let wide = ui.available_width() >= SIDE_BY_SIDE;
        self.adding &= !wide;
        let view = *self.trail.last().unwrap_or(&View::Edit);
        let mut stay = !self.header(ui, view);
        if view != View::Edit {
            ui.add_space(4.0);
            match view {
                View::Gallery => self.gallery(ui, now),
                View::Layout(at) => self.layout_page(ui, now, at),
                View::Themes | View::Edit => self.themes(ui, now),
            }
            return stay || self.leave();
        }
        ui.add_space(4.0);
        self.picking &= self.pages.len() > 1 && self.chosen.is_none();
        if !stay && (self.adding || self.picking) {
            (self.adding, self.picking, stay) = (false, false, true);
        }
        let all = ui.available_rect_before_wrap();
        if wide {
            let line = all.right() - LIST;
            let phone = Rect::from_min_max(all.min, pos2(line - 18.0, all.bottom()));
            ui.scope_builder(UiBuilder::new().max_rect(phone), |ui| self.phone(ui, now));
            let side = Rect::from_min_max(pos2(line, all.top()), all.max);
            ui.scope_builder(UiBuilder::new().max_rect(side), |ui| {
                self.details(ui);
                self.lists(ui);
            });
        } else if self.adding {
            self.lists(ui);
        } else {
            let two_rows = matches!(self.chosen, Some(Chosen::Tile(_))) || (self.chosen.is_none() && self.pages.len() > 1);
            let foot = if two_rows { 112.0 } else { 66.0 };
            let phone = Rect::from_min_max(all.min, pos2(all.right(), all.bottom() - foot));
            ui.scope_builder(UiBuilder::new().max_rect(phone), |ui| self.phone(ui, now));
            let below = Rect::from_min_max(pos2(all.left(), phone.bottom() + 10.0), all.max);
            ui.scope_builder(UiBuilder::new().max_rect(below), |ui| self.details(ui));
        }
        self.carry(ui);
        if let Some(renamed) = self.renamed {
            if !stay || renamed.elapsed() > Duration::from_millis(900) {
                self.finish_renaming();
            } else {
                ui.ctx().request_repaint_after_secs(0.3);
            }
        }
        stay || self.leave()
    }

    /// Goes one step back. Returns false if that was the first.
    fn leave(&mut self) -> bool {
        self.trail.pop();
        self.chosen = None;
        !self.trail.is_empty()
    }

    fn go_back(&mut self) {
        if let Some(before) = self.undo.pop() {
            self.fill(&before);
            self.send(Wish::Pages(before, None));
        }
    }

    /// Returns whether the person wants to go back.
    fn header(&mut self, ui: &mut Ui, view: View) -> bool {
        let mut back = ui.input(|input| input.key_pressed(Key::Escape));
        let title = match view {
            View::Gallery => "Choose a layout",
            View::Layout(at) => self.shelf.layouts.get(at).map_or("Layout", |layout| layout.name),
            View::Themes => "Theme",
            View::Edit if self.adding && self.picking => "Apps for this page",
            View::Edit if self.adding => "Add to this page",
            View::Edit if ui.available_width() < 440.0 => "Edit", // next to four buttons
            View::Edit => "Edit layout",
        };
        let (mut undo, mut gallery) = (false, false);
        ui.allocate_ui_with_layout(vec2(ui.available_width(), 32.0), Flow::left_to_right(Align::Center), |ui| {
            back |= icon_button(ui, "back", "Back", false).clicked();
            ui.label(RichText::new(title).size(17.0).family(semibold()));
            ui.with_layout(Flow::right_to_left(Align::Center), |ui| {
                if self.adding || view != View::Edit {
                    return;
                }
                ui.spacing_mut().item_spacing.x = 4.0;
                for (symbol, label, sideways) in [("phone-side", "Sideways", true), ("phone", "Upright", false)] {
                    if icon_button(ui, symbol, label, self.sideways == sideways).clicked() {
                        self.sideways = sideways;
                    }
                }
                ui.add_space(6.0);
                if self.trail.len() == 1 {
                    gallery = text_button(ui, "Ready-made", MUTED, "Ready-made layouts".into()).clicked();
                    ui.add_space(8.0);
                }
                undo = !self.undo.is_empty() && text_button(ui, "Undo", MUTED, "Undo".into()).clicked();
            });
        });
        if undo {
            self.go_back();
        }
        if gallery {
            self.finish_renaming();
            self.trail.insert(0, View::Gallery);
            self.trail.pop();
        }
        back
    }

    // ------------------------------------------------------------------- the phone

    fn phone(&mut self, ui: &mut Ui, now: &Snapshot) {
        self.page_names(ui);
        let hint = 24.0;
        let space = ui.available_rect_before_wrap();
        let space = Rect::from_min_max(space.min, pos2(space.right(), space.bottom() - hint));
        let room = now.rooms[self.sideways as usize];
        let whole = vec2(room.wide, room.high) + Vec2::splat(EDGES * 2.0);
        let scale = (space.width() / whole.x).min(space.height() / whole.y).min(1.4);
        let screen = Rect::from_center_size(space.center(), whole * scale);
        self.screen = screen;
        drawing::screen(ui, self.theme, screen, 24.0 * scale);
        ui.painter().rect_stroke(screen, 24.0 * scale, Stroke::new(1.0, EDGE), StrokeKind::Outside);
        let inside = screen.shrink(EDGES * scale);
        let sliders = if self.page().sliders { room.sliders * scale } else { 0.0 };
        if sliders > 0.0 {
            self.sliders(ui, Rect::from_min_size(inside.min, vec2(inside.width(), sliders - room.gap * scale)), scale);
        }
        let keys = Rect::from_min_max(inside.min + vec2(0.0, sliders), inside.max);
        let id = self.page().id;
        ui.scope_builder(UiBuilder::new().max_rect(keys).id_salt(id), |ui| {
            ui.spacing_mut().scroll.floating = true;
            ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| self.grid(ui, &room, scale));
        });
        let hint = Rect::from_min_max(pos2(space.left(), space.bottom()), pos2(space.right(), space.bottom() + hint));
        let text = match &now.deck_problem {
            Some(problem) => line(ui, problem, FontId::proportional(12.5), AMBER, hint.width()),
            None => line(ui, "Drag to move. Drag a corner to resize.", FontId::proportional(12.5), MUTED, hint.width()),
        };
        let at = pos2(hint.center().x - text.size().x / 2.0, hint.bottom() - text.size().y);
        ui.painter().galley(at, text, MUTED);
    }

    fn page_names(&mut self, ui: &mut Ui) {
        self.names.clear();
        let (mut wanted, mut add) = (None, false);
        let held = self.moving.as_ref().is_some_and(|moving| !moving.resizing);
        let pointer = ui.input(|input| input.pointer.interact_pos());
        ScrollArea::horizontal().id_salt("pages").auto_shrink([false, true]).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                for (index, page) in self.pages.iter().enumerate() {
                    let here = index == self.open;
                    let response = pill(ui, &page.name, &format!("{} page", page.name), here);
                    if held && !here && pointer.is_some_and(|pointer| response.rect.contains(pointer)) {
                        ui.painter().rect_stroke(response.rect, 15, Stroke::new(2.0, BLUE_HOVER), StrokeKind::Inside);
                    }
                    self.names.push(response.rect);
                    if response.clicked() {
                        wanted = Some(index);
                    }
                }
                add = self.pages.len() < MOST_PAGES && icon_button(ui, "plus", "Add a page", false).clicked();
            });
        });
        if let Some(index) = wanted {
            self.finish_renaming();
            (self.open, self.chosen, self.picking) = (index, None, false);
        }
        if add {
            self.change(|editor| {
                let page = Page { id: editor.new_id(), name: format!("Page {}", editor.pages.len() + 1), sliders: false, apps: vec![], tiles: vec![] };
                editor.pages.push(page);
                (editor.open, editor.chosen, editor.picking) = (editor.pages.len() - 1, None, false);
            });
        }
        ui.add_space(2.0);
    }

    fn sliders(&mut self, ui: &mut Ui, rect: Rect, scale: f32) {
        let response = ui.interact(rect, ui.scope_id().with("sliders"), Sense::click());
        response.widget_info(|| WidgetInfo::labeled(Role::Button, true, "Volume and brightness"));
        let chosen = self.chosen == Some(Chosen::Sliders);
        drawing::sliders(ui, self.theme, rect, scale, response.hovered());
        if chosen || response.has_focus() {
            drawing::outline(ui, self.theme, rect, scale);
        }
        if response.clicked() {
            self.finish_renaming();
            self.chosen = (!chosen).then_some(Chosen::Sliders);
        }
    }

    /// The page as the phone shows it. Things make room for the one being dragged.
    fn grid(&mut self, ui: &mut Ui, room: &Room, scale: f32) {
        let open = self.open;
        let sizes = self.pages[open].sizes();
        let measure = Measure::new(room, self.pages[open].sliders, &sizes, scale);
        let measure = match &mut self.moving {
            Some(moving) => *moving.measure.get_or_insert(measure),
            None => measure,
        };
        let (places, height) = measure.places(&sizes);
        let (space, _) = ui.allocate_exact_size(vec2(ui.available_width(), height.max(1.0)), Sense::hover());
        if places.is_empty() {
            let (middle, font) = (self.screen.center(), FontId::proportional(14.0));
            ui.painter().text(middle, Align2::CENTER_CENTER, "Nothing here yet", font, drawing::quieter(self.theme.ink));
        }
        let (scope, pointer) = (ui.scope_id(), ui.input(|input| input.pointer.interact_pos()));
        let seconds = if self.lively { 0.16 } else { 0.0 };
        let (mut started, mut clicked) = (None, None);
        for (index, place) in places.iter().enumerate() {
            let id = scope.with(self.pages[open].tiles[index].id);
            let goal = place.translate(space.min.to_vec2());
            let eased = |name: &str, value: f32| ui.ctx().animate_value_with_time(id.with(name), value, seconds);
            let corner = pos2(eased("x", place.min.x), eased("y", place.min.y)) + space.min.to_vec2();
            let rect = Rect::from_min_size(corner, vec2(eased("w", place.width()), eased("h", place.height())));
            let tile = &self.pages[open].tiles[index];
            let response = ui.interact(goal, id, Sense::click_and_drag());
            let name = tile.button["label"].as_str().unwrap_or_default();
            let kind = if tile.button["card"].is_string() { "card" } else { "button" };
            response.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("{name} {kind}")));
            let tile_id = tile.id;
            // Whether it is being changed, and if so, whether it is its size.
            let changing = self.moving.as_ref().filter(|moving| moving.id == tile_id).map(|moving| moving.resizing);
            if response.clicked() {
                clicked = Some(tile.id);
            }
            if changing == Some(false) {
                // Painted later, above everything. This is where it will land.
                let edge = Stroke::new(1.5, self.theme.ink.gamma_multiply(0.3));
                ui.painter().rect_stroke(rect, 12, edge, StrokeKind::Inside);
                continue;
            }
            let chosen = self.chosen == Some(Chosen::Tile(tile.id));
            let lit = self.moving.is_none() && response.contains_pointer();
            // The corner to resize it by.
            let corner = Rect::from_min_max(goal.max - Vec2::splat(20.0), goal.max);
            let handle = ui.interact(corner, id.with("corner"), Sense::drag());
            handle.widget_info(|| WidgetInfo::labeled(Role::Splitter, true, format!("Size of {name}")));
            if handle.hovered() || handle.dragged() {
                ui.ctx().set_cursor_icon(CursorIcon::ResizeNwSe);
            }
            let origin = ui.input(|input| input.pointer.press_origin());
            if let Some(from) = origin.filter(|_| response.drag_started() || handle.drag_started()) {
                let grip = (from - goal.min) / goal.size();
                started = Some(Move { id: tile.id, resizing: handle.drag_started(), grip, before: self.written(), new: false, measure: Some(measure) });
            }
            let button = &self.pages[open].tiles[index].button;
            drawing::tile(ui, &mut self.shelf, self.theme, button, rect, scale, lit || changing.is_some());
            if chosen || response.has_focus() {
                drawing::outline(ui, self.theme, rect, scale);
            }
            if lit || chosen || changing.is_some() {
                let end = rect.max - Vec2::splat(6.0);
                let ink = if button["card"].is_string() { self.theme.card_ink } else { self.theme.ink };
                for reach in [4.0, 9.0] {
                    let stroke = Stroke::new(1.5, if handle.hovered() || handle.dragged() { ink } else { drawing::quieter(ink) });
                    ui.painter().line_segment([end - vec2(reach, 0.0), end - vec2(0.0, reach)], stroke);
                }
            }
            if let (Some(true), Some(pointer)) = (changing, pointer) {
                let size = measure.size_to(goal, pointer);
                buttons::set_size(&mut self.pages[open].tiles[index].button, size);
            }
        }
        if let Some(clicked) = clicked {
            self.finish_renaming();
            let clicked = Some(Chosen::Tile(clicked));
            self.chosen = if self.chosen == clicked { None } else { clicked };
        }
        if let Some(moving) = started {
            self.finish_renaming();
            self.chosen = moving.resizing.then_some(Chosen::Tile(moving.id));
            self.moving = Some(moving);
        }
        // Which place the held one would take.
        if let (Some(moving), Some(pointer)) = (&self.moving, pointer)
            && !moving.resizing
            && self.screen.contains(pointer)
            && let Some(from) = self.pages[open].tiles.iter().position(|tile| tile.id == moving.id)
        {
            let size = measure.place((0, 0), sizes[from]).size();
            let centre = pointer - moving.grip * size + size / 2.0 - space.min.to_vec2();
            let to = measure.nearest(&sizes, from, centre);
            if to != from {
                let tile = self.pages[open].tiles.remove(from);
                self.pages[open].tiles.insert(to, tile);
                ui.ctx().request_repaint();
            }
            ui.scroll_to_rect(Rect::from_center_size(centre + space.min.to_vec2(), size), None);
        }
    }

    /// The thing in the person's hand, and what happens once they let go.
    fn carry(&mut self, ui: &mut Ui) {
        let Some(moving) = &self.moving else { return };
        let (pointer, down) = ui.input(|input| (input.pointer.interact_pos(), input.pointer.any_down()));
        let (id, grip, resizing) = (moving.id, moving.grip, moving.resizing);
        let from = self.pages[self.open].tiles.iter().position(|tile| tile.id == id);
        if down {
            if let (false, Some(index), Some(pointer), Some(measure)) = (resizing, from, pointer, moving.measure) {
                let size = measure.place((0, 0), buttons::size(&self.pages[self.open].tiles[index].button)).size();
                let rect = Rect::from_min_size(pointer - grip * size, size);
                let layer = LayerId::new(Order::Tooltip, ui.scope_id().with("held"));
                ui.scope_builder(UiBuilder::new().layer_id(layer).max_rect(ui.ctx().content_rect()), |ui| {
                    ui.set_clip_rect(ui.ctx().content_rect());
                    let button = &self.pages[self.open].tiles[index].button;
                    drawing::tile(ui, &mut self.shelf, self.theme, button, rect, measure.scale, true);
                });
                ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
            }
            ui.ctx().request_repaint();
            return;
        }
        let Some(moving) = self.moving.take() else { return };
        if let (false, Some(index), Some(pointer)) = (resizing, from, pointer) {
            let onto = self.names.iter().position(|name| name.contains(pointer)).filter(|page| *page != self.open);
            if let Some(page) = onto {
                let tile = self.page().tiles.remove(index);
                self.pages[page].tiles.push(tile);
                self.open = page;
            } else if moving.new && !self.screen.contains(pointer) {
                self.page().tiles.remove(index);
            }
        }
        self.save(moving.before, None);
        ui.ctx().request_repaint();
    }

    // ----------------------------------------------------------- what was clicked

    /// About the thing that was clicked, or else about the page.
    fn details(&mut self, ui: &mut Ui) {
        let place = match self.chosen {
            Some(Chosen::Tile(id)) => self.page().tiles.iter().position(|tile| tile.id == id),
            _ => None,
        };
        if place.is_none() && self.chosen != Some(Chosen::Sliders) {
            self.chosen = None;
        }
        let wide = ui.max_rect().width() < SIDE_BY_SIDE && ui.max_rect().left() > SIDE_BY_SIDE / 2.0;
        if wide && self.chosen.is_none() && self.pages.len() < 2 {
            return;
        }
        let frame = Frame::new().fill(CARD).stroke(Stroke::new(1.0, EDGE)).corner_radius(14);
        frame.inner_margin(Margin::symmetric(12, 7)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            match (self.chosen, place) {
                (Some(Chosen::Tile(_)), Some(place)) => self.chosen_tile(ui, place),
                (Some(Chosen::Sliders), _) => {
                    ui.allocate_ui_with_layout(vec2(ui.available_width(), 34.0), Flow::right_to_left(Align::Center), |ui| {
                        if text_button(ui, "Remove", MUTED, "Remove the sliders".into()).clicked() || deleted(ui) {
                            self.change(|editor| editor.page().sliders = false);
                            self.chosen = None;
                        }
                        ui.with_layout(Flow::left_to_right(Align::Center), |ui| ui.label("Volume and brightness"));
                    });
                }
                _ => self.about_page(ui, !wide),
            }
        });
        ui.add_space(6.0);
    }

    fn about_page(&mut self, ui: &mut Ui, with_add: bool) {
        ui.allocate_ui_with_layout(vec2(ui.available_width(), 34.0), Flow::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            if with_add && ui.button("Add").clicked() {
                (self.adding, self.begin_search, self.picking) = (true, true, false);
                self.search.clear();
            }
            if self.pages.len() < 2 {
                return;
            }
            if text_button(ui, "Delete", MUTED, "Delete this page".into()).clicked() {
                return self.change(|editor| {
                    editor.pages.remove(editor.open);
                    editor.open = editor.open.saturating_sub(1);
                });
            }
            let last = self.pages.len() - 1;
            for (symbol, label, to) in [
                ("forward", "Move this page right", (self.open < last).then(|| self.open + 1)),
                ("back", "Move this page left", self.open.checked_sub(1)),
            ] {
                let able = to.is_some();
                let clicked = ui.add_enabled_ui(able, |ui| icon_button(ui, symbol, label, false).clicked()).inner;
                if let (true, Some(to)) = (clicked, to) {
                    self.change(|editor| {
                        editor.pages.swap(editor.open, to);
                        editor.open = to;
                    });
                }
            }
            let (before, open) = (self.written(), self.open);
            let (changed, left, _) = name_field(ui, &mut self.pages[open].name, LONGEST_PAGE_NAME, "Name of the page");
            if changed {
                self.renaming(before);
            }
            if left {
                self.finish_renaming();
            }
        });
        if self.pages.len() > 1 {
            self.apps_of_page(ui, with_add);
        }
    }

    /// "Opens with Chrome"
    fn apps_of_page(&mut self, ui: &mut Ui, narrow: bool) {
        ui.allocate_ui_with_layout(vec2(ui.available_width(), 34.0), Flow::right_to_left(Align::Center), |ui| {
            let (word, label) = if self.picking { ("Done", "Done with apps") } else { ("Choose app", "Choose an app for this page") };
            if text_button(ui, word, BLUE_HOVER, label.into()).clicked() {
                (self.picking, self.begin_search) = (!self.picking, !self.picking);
                self.adding = narrow && self.picking;
                self.search.clear();
            }
            ui.with_layout(Flow::left_to_right(Align::Center), |ui| {
                let names: Vec<_> = self.pages[self.open].apps.iter().map(|id| self.shelf.name_of(id)).collect();
                let text = if names.is_empty() { "Open this page with an app".into() } else { format!("Opens with {}", names.join(", ")) };
                let colour = if names.is_empty() { MUTED } else { TEXT };
                let text = line(ui, &text, FontId::proportional(13.5), colour, ui.available_width() - 8.0);
                let (rect, _) = ui.allocate_exact_size(text.size(), Sense::hover());
                ui.painter().galley(rect.min, text, colour);
            });
        });
    }

    fn chosen_tile(&mut self, ui: &mut Ui, place: usize) {
        let open = self.open;
        let before = self.written();
        let button = self.pages[open].tiles[place].button.clone();
        let mut name = button["label"].as_str().unwrap_or_default().to_string();
        let (mut removed, mut typing) = (false, false);
        ui.allocate_ui_with_layout(vec2(ui.available_width(), 34.0), Flow::right_to_left(Align::Center), |ui| {
            removed = text_button(ui, "Remove", MUTED, format!("Remove {name}")).clicked();
            if button["card"].is_string() {
                ui.with_layout(Flow::left_to_right(Align::Center), |ui| ui.label(&name));
                return;
            }
            let (changed, left, focus) = name_field(ui, &mut name, LONGEST_NAME, "Name of the button");
            typing = focus;
            if changed {
                self.pages[open].tiles[place].button["label"] = json!(name);
                self.renaming(before);
            }
            if left {
                self.finish_renaming();
            }
        });
        let (wide, high) = buttons::size(&button);
        let mut smallest = button;
        buttons::set_size(&mut smallest, (1, 1));
        let smallest = buttons::size(&smallest);
        let size = ui.allocate_ui_with_layout(vec2(ui.available_width(), 34.0), Flow::left_to_right(Align::Center), |ui| {
            let wide = stepper(ui, "Width", wide, smallest.0);
            ui.add_space(10.0);
            (wide, stepper(ui, "Height", high, smallest.1))
        });
        if size.inner != (wide, high) {
            self.change(|editor| buttons::set_size(&mut editor.pages[open].tiles[place].button, size.inner));
        }
        if removed || (!typing && deleted(ui)) {
            self.change(|editor| drop(editor.pages[open].tiles.remove(place)));
            self.chosen = None;
        }
    }

    // --------------------------------------------------------------------- the lists

    fn lists(&mut self, ui: &mut Ui) {
        let hint = if self.picking { "Search apps" } else { "Search, or type a website or shortcut" };
        let field = TextEdit::singleline(&mut self.search).hint_text(hint);
        let field = field.desired_width(f32::INFINITY).background_color(CONTROL).margin(Margin::symmetric(12, 9));
        let field = ui.add(field);
        field.widget_info(|| WidgetInfo::labeled(Role::TextInput, true, "Search"));
        if std::mem::take(&mut self.begin_search) {
            field.request_focus();
        }
        let search = self.search.trim().to_lowercase();
        if search.is_empty() && !self.picking {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                for (name, list) in LISTS {
                    if pill(ui, name, name, self.list == list).clicked() {
                        self.list = list;
                    }
                }
            });
        }
        // Which list it is, so each keeps its own scroll position.
        let list = (search.is_empty(), self.list as u8, self.picking);
        ScrollArea::vertical().id_salt(list).auto_shrink([false, false]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            for (heading_text, choices) in self.choices(&search) {
                if let Some(text) = heading_text {
                    heading(ui, text);
                }
                for (name, button) in choices {
                    if self.picking {
                        self.pick(ui, &name, &button);
                    } else {
                        self.choice(ui, &name, button);
                    }
                }
            }
        });
    }

    fn choices(&self, search: &str) -> Vec<Group> {
        let app = |app: &App| (app.name.clone(), controls::app_button(app));
        let control = |control: &controls::Control| (control.label.to_string(), control.button());
        let card = |card: &controls::Card| (card.label.to_string(), card.button());
        let sliders = || ("Volume and brightness".to_string(), json!({"icon": "sun", "sliders": true}));
        let apps = self.shelf.apps.as_deref();
        if search.is_empty() && self.list == List::Controls && !self.picking {
            let mut groups: Vec<Group> = Vec::new();
            for each in CONTROLS {
                match groups.last_mut() {
                    Some((group, choices)) if *group == Some(each.group) => choices.push(control(each)),
                    _ => groups.push((Some(each.group), vec![control(each)])),
                }
            }
            return groups;
        }
        if search.is_empty() && self.list == List::Cards && !self.picking {
            return vec![(Some("Across the top"), vec![sliders()]), (Some("Anywhere"), CARDS.iter().map(card).collect())];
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
        if !self.picking
            && let Some(button) = controls::typed(&self.search, |combo| pc::parse_keys(combo).is_ok())
        {
            let verb = if button["open"].is_string() { "Open" } else { "Press" };
            found.push((format!("{verb} {}", button["label"].as_str().unwrap_or_default()), button));
        }
        // Names that start with it first, then the ones that only contain it.
        let rank = |name: &str| {
            let name = name.to_lowercase();
            let at_word = name.split([' ', '-', '.']).any(|word| word.starts_with(search));
            if name.starts_with(search) { Some(0) } else if at_word { Some(1) } else { name.contains(search).then_some(2) }
        };
        let more = if self.picking { 0 } else { usize::MAX };
        let every = CONTROLS.iter().take(more).map(|each| (each.label, control(each)));
        let every = every.chain(CARDS.iter().take(more).map(|each| (each.label, card(each))));
        let every = every.chain(apps.iter().map(|each| (&*each.name, app(each))));
        let mut matches: Vec<_> = every.filter_map(|(name, choice)| Some((rank(name)?, choice))).collect();
        matches.sort_by_key(|(rank, _)| *rank);
        found.extend(matches.into_iter().map(|(_, choice)| choice));
        let nothing = found.is_empty().then_some("Nothing found");
        vec![(nothing, found)]
    }

    /// A row of the list, with a mark if it is already on the page.
    fn row(&mut self, ui: &mut Ui, name: &str, button: &Value, there: bool, sense: Sense) -> Response {
        let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width() - 10.0, 42.0), sense);
        response.widget_info(|| WidgetInfo::selected(Role::CheckBox, true, there, name));
        if ui.is_rect_visible(rect) {
            let lit = response.hovered() || response.has_focus();
            if lit {
                ui.painter().rect_filled(rect, 10, CARD);
            }
            let middle = rect.center().y;
            self.shelf.paint(ui, button, pos2(rect.left() + 22.0, middle), 24.0, TEXT);
            let text = line(ui, name, FontId::proportional(14.0), TEXT, rect.width() - 92.0);
            ui.painter().galley(pos2(rect.left() + 46.0, middle - text.size().y / 2.0), text, TEXT);
            let (mark, colour) = if there { ("check", BLUE_HOVER) } else { ("plus", if lit { TEXT } else { MUTED }) };
            symbols::paint(ui, mark, pos2(rect.right() - 20.0, middle), 18.0, colour);
        }
        response
    }

    /// An app that brings this page up, or no longer. An empty page gets what goes well with it.
    fn pick(&mut self, ui: &mut Ui, name: &str, button: &Value) {
        let id = button["app"].as_str().unwrap_or_default().to_string();
        let there = self.page().apps.contains(&id);
        if !self.row(ui, name, button, there, Sense::click()).clicked() {
            return;
        }
        let app = App { id: id.clone(), name: name.into(), used: 0 };
        let number = format!("Page {}", self.open + 1);
        self.change(|editor| {
            if there {
                return editor.page().apps.retain(|app| *app != id);
            }
            // One app brings up one page.
            editor.pages.iter_mut().for_each(|page| page.apps.retain(|app| *app != id));
            editor.page().apps.push(id);
            if editor.page().tiles.is_empty() {
                let tiles = editor.tiles(&controls::buttons_for(&app));
                let page = editor.page();
                page.tiles = tiles;
                if page.name == number {
                    page.name = controls::short_name(&app.name).chars().take(LONGEST_PAGE_NAME).collect();
                }
            }
        });
    }

    /// One thing to add, or to take off again if it is already on the page. It can also be dragged there.
    fn choice(&mut self, ui: &mut Ui, name: &str, button: Value) {
        let sliders = button["sliders"] == true;
        // There can be more than one empty space.
        let single = button["card"] != "space";
        let same = |tile: &Tile| controls::action(&tile.button) == controls::action(&button);
        let there = if sliders { self.page().sliders } else { single && self.page().tiles.iter().any(same) };
        let response = self.row(ui, name, &button, there, Sense::click_and_drag());
        if response.clicked() {
            self.change(|editor| {
                let id = editor.new_id();
                let page = editor.page();
                if sliders {
                    page.sliders = !there;
                } else if there {
                    page.tiles.retain(|tile| controls::action(&tile.button) != controls::action(&button));
                } else {
                    page.tiles.push(Tile { id, button });
                }
            });
        } else if response.drag_started() && !there && !sliders && !self.adding {
            self.finish_renaming();
            let (before, id) = (self.written(), self.new_id());
            self.page().tiles.push(Tile { id, button });
            self.chosen = None;
            self.moving = Some(Move { id, resizing: false, grip: Vec2::splat(0.5), before, new: true, measure: None });
        }
    }

}

fn deleted(ui: &Ui) -> bool {
    ui.input(|input| input.key_pressed(Key::Delete))
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{Event, Modifiers, PointerButton, RawInput};

    /// The editor without a window, and a pointer to use it with.
    struct Hand {
        context: Context,
        editor: Editor,
        deck: Snapshot,
        time: f64,
        window: Vec2,
        /// Where each named thing is.
        places: HashMap<String, Rect>,
    }

    impl Hand {
        fn new(names: &[&str]) -> Self {
            Self::sized(names, WINDOW)
        }

        fn sized(names: &[&str], window: Vec2) -> Self {
            let context = Context::default();
            crate::window::set_up(&context);
            context.enable_accesskit();
            let buttons = names.iter().map(|name| json!({"label": name, "icon": "star", "keys": name})).collect();
            let pages = vec![buttons::page("Main", true, buttons)];
            let deck = Snapshot { pages, rooms: [Room::default(), Room::SIDEWAYS], ..Default::default() };
            let mut hand = Self { editor: Editor::new(&context, true, View::Edit), context, deck, time: 0.0, window, places: HashMap::new() };
            hand.frame(&[]);
            hand.rest();
            hand
        }

        fn frame(&mut self, events: &[Event]) {
            self.time += 0.02;
            let screen = Rect::from_min_size(Pos2::ZERO, self.window);
            let input =
                RawInput { screen_rect: Some(screen), time: Some(self.time), events: events.to_vec(), ..Default::default() };
            let output = self.context.run_ui(input, |ui| _ = self.editor.show(ui, &self.deck));
            for (_, node) in output.platform_output.accesskit_update.iter().flat_map(|update| &update.nodes) {
                if let (Some(name), Some(at)) = (node.label(), node.bounds()) {
                    let rect = Rect::from_min_max(pos2(at.x0 as f32, at.y0 as f32), pos2(at.x1 as f32, at.y1 as f32));
                    self.places.insert(name.into(), rect);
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

        fn at(&self, name: &str) -> Pos2 {
            self.places.get(name).unwrap_or_else(|| panic!("no \"{name}\" in {:?}", self.places.keys())).center()
        }

        fn click(&mut self, name: &str) {
            let at = self.at(name);
            self.button(at, true);
            self.button(at, false);
            self.rest();
        }

        fn pull(&mut self, from: Pos2, to: Pos2) {
            self.frame(&[Event::PointerMoved(from)]);
            self.button(from, true);
            for step in 1..=10 {
                self.frame(&[Event::PointerMoved(from.lerp(to, step as f32 / 10.0))]);
            }
            self.button(to, false);
            self.rest();
        }

        fn drag(&mut self, name: &str, onto: &str) {
            self.pull(self.at(name), self.at(onto));
        }

        fn names(&mut self) -> String {
            let names = self.editor.page().tiles.iter().map(|tile| tile.button["label"].as_str().unwrap().to_string());
            names.collect::<Vec<_>>().join(" ")
        }

        fn size(&mut self, name: &str) -> Size {
            buttons::size(&self.editor.page().tiles.iter().find(|tile| tile.button["label"] == name).unwrap().button)
        }
    }

    #[test]
    fn buttons_can_be_dragged_and_put_back() {
        let mut hand = Hand::new(&["A", "B", "C", "D", "E", "F"]);
        assert_eq!(hand.names(), "A B C D E F");
        hand.drag("A button", "C button");
        assert_eq!(hand.names(), "B C A D E F");
        hand.drag("F button", "B button"); // from the last row to the first
        assert_eq!(hand.names(), "F B C A D E");
        assert_eq!(hand.editor.undo.len(), 2, "each drag is saved once");
        hand.drag("A button", "A button");
        assert_eq!(hand.editor.undo.len(), 2, "nothing moved, nothing saved");
        hand.click("Undo");
        hand.click("Undo");
        assert_eq!(hand.names(), "A B C D E F");
    }

    #[test]
    fn a_click_chooses_a_button_to_remove() {
        let mut hand = Hand::new(&["A", "B", "C"]);
        hand.click("B button");
        assert!(hand.editor.chosen == Some(Chosen::Tile(hand.editor.pages[0].tiles[1].id)));
        hand.click("Remove B");
        assert_eq!(hand.names(), "A C");
        hand.click("Undo");
        assert_eq!(hand.names(), "A B C");
        // A change made in deck.json shows up, but not while a button is being dragged.
        let at = hand.at("A button");
        hand.button(at, true);
        hand.frame(&[Event::PointerMoved(at + vec2(30.0, 0.0))]);
        hand.editor.sent = None;
        hand.deck.pages[0]["buttons"].as_array_mut().unwrap().truncate(1);
        hand.rest();
        assert_eq!(hand.names(), "A B C");
        hand.button(at, false);
        hand.rest();
        assert_eq!(hand.names(), "A");
    }

    #[test]
    fn a_corner_makes_it_larger() {
        let mut hand = Hand::new(&["A", "B", "C", "D", "E", "F"]);
        let (a, b) = (hand.places["A button"], hand.places["B button"]);
        let step = vec2(b.min.x - a.min.x, 0.0);
        let corner = a.max - Vec2::splat(6.0);
        hand.pull(corner, corner + step + vec2(0.0, a.height() * 0.2));
        assert_eq!(hand.size("A"), (2, 1));
        assert_eq!(hand.names(), "A B C D E F", "resizing doesn't move it");
        hand.click("More height");
        assert_eq!((hand.size("A"), hand.editor.undo.len()), ((2, 2), 2));
        // Dragged way too far, it stops at the edge of the screen.
        let corner = hand.places["A button"].max - Vec2::splat(6.0);
        hand.pull(corner, corner + vec2(900.0, 0.0));
        assert!(hand.size("A").0 <= buttons::LARGEST && hand.size("A").0 > 2);
        hand.click("Undo");
        hand.click("Undo");
        hand.click("Undo");
        assert_eq!(hand.size("A"), (1, 1));
    }

    #[test]
    fn things_come_from_the_list_by_click_or_drag() {
        let mut hand = Hand::new(&["A", "B", "C", "D"]);
        hand.click("Cards");
        hand.click("Clock");
        assert_eq!(hand.names(), "A B C D Clock");
        hand.click("Clock");
        assert_eq!(hand.names(), "A B C D", "a second click takes it off again");
        hand.drag("Now playing", "A button");
        assert_eq!((hand.names().as_str(), hand.size("Now playing")), ("Now playing A B C D", (4, 2)));
        // Let go beside the phone, it stays in the list.
        let clock = hand.at("Clock");
        hand.pull(clock, clock + vec2(0.0, 60.0));
        assert_eq!(hand.names(), "Now playing A B C D");
        hand.click("Volume and brightness");
        assert!(!hand.editor.pages[0].sliders);
        hand.click("Volume and brightness");
        assert!(hand.editor.pages[0].sliders);
    }

    #[test]
    fn pages_can_be_added_filled_and_deleted() {
        let mut hand = Hand::new(&["A", "B"]);
        hand.click("Add a page");
        assert_eq!((hand.editor.open, hand.names().as_str()), (1, ""));
        hand.click("Main page");
        hand.drag("A button", "Page 2 page");
        assert_eq!((hand.editor.open, hand.names().as_str()), (1, "A"));
        hand.click("Move this page left");
        assert_eq!((hand.editor.open, hand.editor.pages[0].name.as_str()), (0, "Page 2"));
        hand.click("Delete this page");
        assert_eq!((hand.editor.pages.len(), hand.names().as_str()), (1, "B"));
        hand.click("Undo");
        assert_eq!(hand.editor.pages.len(), 2);
    }

    #[test]
    fn it_also_works_in_a_small_window() {
        let mut hand = Hand::sized(&["A", "B", "C", "D"], vec2(340.0, 540.0));
        hand.drag("A button", "B button");
        assert_eq!(hand.names(), "B A C D");
        hand.click("Add");
        hand.click("Cards");
        hand.click("Clock");
        hand.click("Back");
        assert_eq!(hand.names(), "B A C D Clock");
        hand.click("Clock card");
        hand.click("Remove Clock");
        assert_eq!(hand.names(), "B A C D");
    }

    /// Someone who opened the gallery, on a laptop with only a few apps.
    fn visitor(view: View) -> Hand {
        let mut hand = Hand::new(&["mine"]);
        hand.editor.trail = vec![view];
        let apps = ["Spotify", "Terminal"].map(|name| App { id: name.into(), name: name.into(), used: 0 });
        (hand.editor.shelf.layouts, hand.editor.shelf.apps) = (controls::layouts(&apps), Some(apps.into()));
        hand.editor.shelf.answers = channel().1; // or this laptop's own would take their place
        hand.rest();
        hand
    }

    #[test]
    fn a_ready_made_layout_can_be_used_and_taken_back() {
        let mut hand = visitor(View::Gallery);
        hand.click("Office");
        assert_eq!(hand.names(), "mine", "only looking changes nothing");
        hand.click("Use this layout");
        assert_eq!(hand.editor.written(), hand.editor.shelf.layouts.iter().find(|layout| layout.name == "Office").unwrap().pages);
        hand.click("Undo");
        assert_eq!(hand.names(), "mine");
        // Back in the gallery, and from there to the main page.
        hand.click("Back");
        assert!(hand.editor.trail == [View::Gallery]);
        hand.click("Edit");
        assert!(hand.editor.trail == [View::Gallery, View::Edit] && hand.places.contains_key("mine button"));
        hand.click("Back");
        hand.click("Back");
        assert!(hand.editor.trail.is_empty());
    }

    #[test]
    fn a_page_can_come_up_with_an_app() {
        let mut hand = visitor(View::Edit);
        assert!(!hand.places.contains_key("Choose an app for this page"), "with one page there is nothing to turn to");
        hand.click("Add a page");
        hand.click("Choose an app for this page");
        hand.click("Spotify");
        let page = |hand: &Hand, at: usize| hand.editor.written()[at].clone();
        assert_eq!((page(&hand, 1)["apps"].clone(), page(&hand, 1)["name"].clone()), (json!(["Spotify"]), json!("Spotify")));
        assert!(hand.names().contains("Sound"), "an empty page is filled: {}", hand.names());
        hand.click("Terminal");
        assert_eq!(page(&hand, 1)["apps"], json!(["Spotify", "Terminal"]));
        hand.click("Terminal");
        hand.click("Done with apps");
        assert_eq!(page(&hand, 1)["apps"], json!(["Spotify"]));
        // Buttons are chosen from the same list again.
        let before = hand.names();
        hand.click("Terminal");
        assert_eq!(hand.names(), format!("{before} Terminal"));
        // Another page takes the app over, and its own buttons stay.
        hand.click("Main page");
        hand.click("Choose an app for this page");
        hand.click("Spotify");
        assert_eq!((page(&hand, 0)["apps"].clone(), page(&hand, 1)["apps"].clone()), (json!(["Spotify"]), Value::Null));
        assert_eq!((hand.names().as_str(), page(&hand, 0)["name"].clone()), ("mine", json!("Main")));
        hand.click("Undo");
        assert_eq!(page(&hand, 1)["apps"], json!(["Spotify"]));
        hand.click("Back");
        assert!(!hand.editor.picking && hand.editor.trail == [View::Edit]);
    }

    #[test]
    fn the_editor_leads_to_the_ready_made_layouts() {
        let mut hand = visitor(View::Edit);
        hand.click("Ready-made layouts");
        assert!(hand.editor.trail == [View::Gallery]);
        hand.deck.own_pages = vec![buttons::page("Main", true, vec![json!({"label": "old", "keys": "o"})])];
        hand.click("Simple");
        hand.click("Use this layout");
        hand.click("Back");
        hand.click("Back to my own");
        assert_eq!(hand.names(), "old");
    }

    #[test]
    fn every_theme_and_layout_can_be_drawn() {
        for window in [WINDOW, vec2(340.0, 580.0)] {
            for theme in &themes::THEMES {
                let mut hand = visitor(View::Themes);
                (hand.window, hand.deck.theme) = (window, theme.id.into());
                hand.rest();
                assert!(hand.places.contains_key("Glass"));
                for at in 0..hand.editor.shelf.layouts.len() {
                    hand.editor.trail = vec![View::Layout(at)];
                    hand.frame(&[]);
                }
            }
        }
    }
}
