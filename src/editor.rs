//! The window's layout editor: the Deck's pages as the phone shows them, and what can be put on them.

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
use crate::window::{AMBER, BLUE_HOVER, CARD, CONTROL, CONTROL_HOVER, EDGE, MUTED, TEXT, quiet, semibold, text_button, wish};
use crate::{buttons, pc, symbols};

/// What the window grows to, so the phone and the list fit next to each other.
pub const WINDOW: Vec2 = vec2(860.0, 680.0);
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
}

impl Measure {
    fn new(room: &Room, sliders: bool, sizes: &[Size], scale: f32) -> Self {
        let high = room.high - if sliders { room.sliders } else { 0.0 };
        let (columns, row) = grid::arrange(room.wide, high, room.gap, sizes);
        let wide = (room.wide - room.gap * (columns - 1) as f32) / columns as f32;
        Self { columns, cell: vec2(wide, row) * scale, gap: room.gap * scale }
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
    Layouts,
}

/// A heading, and what is under it: its full name and the button.
type Group = (Option<&'static str>, Vec<(String, Value)>);

const LISTS: [(&str, List); 4] =
    [("Apps", List::Apps), ("Controls", List::Controls), ("Cards", List::Cards), ("Layouts", List::Layouts)];

pub struct Editor {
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

fn icon_button(ui: &mut Ui, symbol: &str, label: &str, on: bool) -> Response {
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
    pub fn new(context: &Context, lively: bool) -> Self {
        Self {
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
        self.pages.iter().map(|page| buttons::page(&page.name, page.sliders, page.buttons())).collect()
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
        if self.pages.is_empty() {
            return true; // the deck is still making its first buttons
        }
        let wide = ui.available_width() >= SIDE_BY_SIDE;
        self.adding &= !wide;
        let mut stay = !self.header(ui);
        ui.add_space(4.0);
        if !stay && self.adding {
            (self.adding, stay) = (false, true);
        }
        let all = ui.available_rect_before_wrap();
        if wide {
            let line = all.right() - LIST;
            let phone = Rect::from_min_max(all.min, pos2(line - 18.0, all.bottom()));
            ui.scope_builder(UiBuilder::new().max_rect(phone), |ui| self.phone(ui, now));
            let side = Rect::from_min_max(pos2(line, all.top()), all.max);
            ui.scope_builder(UiBuilder::new().max_rect(side), |ui| {
                self.details(ui);
                self.lists(ui, now);
            });
        } else if self.adding {
            self.lists(ui, now);
        } else {
            let foot = if matches!(self.chosen, Some(Chosen::Tile(_))) { 112.0 } else { 66.0 };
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
        stay
    }

    /// Returns whether the person wants to go back.
    fn header(&mut self, ui: &mut Ui) -> bool {
        let mut back = ui.input(|input| input.key_pressed(Key::Escape));
        let title = if self.adding { "Add to this page" } else { "Layout" };
        let mut undo = false;
        ui.allocate_ui_with_layout(vec2(ui.available_width(), 32.0), Flow::left_to_right(Align::Center), |ui| {
            back |= icon_button(ui, "back", "Back", false).clicked();
            ui.label(RichText::new(title).size(17.0).family(semibold()));
            ui.with_layout(Flow::right_to_left(Align::Center), |ui| {
                if self.adding {
                    return;
                }
                ui.spacing_mut().item_spacing.x = 4.0;
                for (symbol, label, sideways) in [("phone-side", "Sideways", true), ("phone", "Upright", false)] {
                    if icon_button(ui, symbol, label, self.sideways == sideways).clicked() {
                        self.sideways = sideways;
                    }
                }
                ui.add_space(6.0);
                undo = !self.undo.is_empty() && text_button(ui, "Undo", MUTED, "Undo".into()).clicked();
            });
        });
        if undo && let Some(before) = self.undo.pop() {
            self.fill(&before);
            self.send(Wish::Pages(before, None));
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
        ui.painter().rect_filled(screen, 24.0 * scale, CARD);
        ui.painter().rect_stroke(screen, 24.0 * scale, Stroke::new(1.0, EDGE), StrokeKind::Inside);
        let inside = screen.shrink(EDGES * scale);
        let sliders = if self.page().sliders { room.sliders * scale } else { 0.0 };
        if sliders > 0.0 {
            self.sliders(ui, Rect::from_min_size(inside.min, vec2(inside.width(), sliders - room.gap * scale)));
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
            (self.open, self.chosen) = (index, None);
        }
        if add {
            self.change(|editor| {
                let page = Page { id: editor.new_id(), name: format!("Page {}", editor.pages.len() + 1), sliders: false, tiles: vec![] };
                editor.pages.push(page);
                (editor.open, editor.chosen) = (editor.pages.len() - 1, None);
            });
        }
        ui.add_space(2.0);
    }

    fn sliders(&mut self, ui: &mut Ui, rect: Rect) {
        let response = ui.interact(rect, ui.scope_id().with("sliders"), Sense::click());
        response.widget_info(|| WidgetInfo::labeled(Role::Button, true, "Volume and brightness"));
        let chosen = self.chosen == Some(Chosen::Sliders);
        self.shape(ui, rect, response.hovered(), chosen || response.has_focus());
        let (one, two) = if rect.width() > rect.height() * 5.0 {
            rect.split_left_right_at_fraction(0.5)
        } else {
            rect.split_top_bottom_at_fraction(0.5)
        };
        slider(ui, one, "sound", 0.45);
        slider(ui, two, "sun", 0.7);
        if response.clicked() {
            self.finish_renaming();
            self.chosen = (!chosen).then_some(Chosen::Sliders);
        }
    }

    fn shape(&self, ui: &Ui, rect: Rect, lit: bool, chosen: bool) {
        let round = (rect.height() * 0.2).min(16.0);
        ui.painter().rect_filled(rect, round, if lit { CONTROL_HOVER } else { CONTROL });
        if chosen {
            ui.painter().rect_stroke(rect, round, Stroke::new(2.0, BLUE_HOVER), StrokeKind::Inside);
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
            ui.painter().text(middle, Align2::CENTER_CENTER, "Nothing here yet", font, MUTED);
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
                ui.painter().rect_stroke(rect, 12, Stroke::new(1.5, EDGE), StrokeKind::Inside);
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
            self.tile(ui, index, rect, lit || changing.is_some(), chosen || response.has_focus());
            if lit || chosen || changing.is_some() {
                let end = rect.max - Vec2::splat(6.0);
                for reach in [4.0, 9.0] {
                    let stroke = Stroke::new(1.5, if handle.hovered() || handle.dragged() { TEXT } else { MUTED });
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
                    self.tile(ui, index, rect, true, false);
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

    fn tile(&mut self, ui: &Ui, index: usize, rect: Rect, lit: bool, chosen: bool) {
        self.shape(ui, rect, lit, chosen);
        let button = &self.pages[self.open].tiles[index].button.clone();
        let name = button["label"].as_str().unwrap_or_default();
        let painter = ui.painter();
        let (high, wide) = (rect.height(), rect.width());
        match button["card"].as_str() {
            Some(card @ ("volume" | "brightness")) => {
                slider(ui, rect, if card == "volume" { "sound" } else { "sun" }, 0.55);
            }
            Some("music") => {
                let side = (high - 18.0).min(wide * 0.36).min(110.0);
                let cover = Rect::from_min_size(rect.min + Vec2::splat(9.0), Vec2::splat(side));
                painter.rect_filled(cover, 8, Color32::from_white_alpha(12));
                symbols::paint(ui, "note", cover.center(), side * 0.46, MUTED);
                let text = line(ui, name, FontId::proportional(12.5), TEXT, rect.right() - cover.right() - 18.0);
                let below = pos2(cover.right() + 10.0, cover.top() + (side - text.size().y) / 2.0);
                painter.galley(below, text, TEXT);
                if high > 120.0 {
                    let middle = pos2(rect.center().x, (cover.bottom() + rect.bottom()) / 2.0);
                    for (sign, at) in [("previous", -1.0), ("play", 0.0), ("next", 1.0)] {
                        symbols::paint(ui, sign, middle + vec2(at * wide * 0.2, 0.0), 19.0, TEXT);
                    }
                }
            }
            Some("clock") => {
                let font = FontId::proportional((wide * 0.27).min(high * 0.5));
                painter.text(rect.center(), Align2::CENTER_CENTER, "10:09", font, TEXT);
            }
            Some("processor" | "memory" | "graphics" | "disk" | "network") => {
                let text = line(ui, name, FontId::proportional(12.5), TEXT, wide - 20.0);
                painter.galley(rect.min + vec2(11.0, 8.0), text, TEXT);
                let wave = |part: f32| {
                    let up = (part * 11.0).sin() * 0.35 + (part * 23.0).sin() * 0.2;
                    pos2(rect.left() + 11.0 + part * (wide - 22.0), rect.bottom() - high * 0.24 - up * high * 0.16)
                };
                painter.line((0..=24).map(|step| wave(step as f32 / 24.0)).collect(), Stroke::new(1.5, MUTED));
            }
            _ => {
                let text = line(ui, name, FontId::proportional(11.5), TEXT, wide - 8.0);
                // A little less room for the name on a small picture of a phone.
                let foot = if high < 46.0 { 0.0 } else { text.size().y + 6.0 };
                let picture = ((high - foot).min(wide) * 0.46).clamp(12.0, 44.0);
                if foot > 0.0 {
                    let at = pos2(rect.center().x - text.size().x / 2.0, rect.bottom() - 5.0 - text.size().y);
                    painter.galley(at, text, TEXT);
                }
                let middle = pos2(rect.center().x, rect.top() + (high - foot) / 2.0 + if foot > 0.0 { 1.0 } else { 0.0 });
                self.shelf.paint(ui, button, middle, picture);
            }
        }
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
                (self.adding, self.begin_search) = (true, true);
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

    fn lists(&mut self, ui: &mut Ui, now: &Snapshot) {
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
                ui.spacing_mut().item_spacing.x = 4.0;
                for (name, list) in LISTS {
                    if pill(ui, name, name, self.list == list).clicked() {
                        self.list = list;
                    }
                }
            });
            if self.list == List::Layouts {
                return self.layouts(ui, now);
            }
        }
        // Which list it is, so each keeps its own scroll position.
        let list = (search.is_empty(), self.list as u8);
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

    fn choices(&self, search: &str) -> Vec<Group> {
        let app = |app: &App| (app.name.clone(), controls::app_button(app));
        let control = |control: &controls::Control| (control.label.to_string(), control.button());
        let card = |card: &controls::Card| (card.label.to_string(), card.button());
        let sliders = || ("Volume and brightness".to_string(), json!({"icon": "sun", "sliders": true}));
        let apps = self.shelf.apps.as_deref();
        if search.is_empty() && self.list == List::Controls {
            let mut groups: Vec<Group> = Vec::new();
            for each in CONTROLS {
                match groups.last_mut() {
                    Some((group, choices)) if *group == Some(each.group) => choices.push(control(each)),
                    _ => groups.push((Some(each.group), vec![control(each)])),
                }
            }
            return groups;
        }
        if search.is_empty() && self.list == List::Cards {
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
        let every = CONTROLS.iter().map(|each| (each.label, control(each)));
        let every = every.chain(CARDS.iter().map(|each| (each.label, card(each))));
        let every = every.chain(apps.iter().map(|each| (&*each.name, app(each))));
        let mut matches: Vec<_> = every.filter_map(|(name, choice)| Some((rank(name)?, choice))).collect();
        matches.sort_by_key(|(rank, _)| *rank);
        found.extend(matches.into_iter().map(|(_, choice)| choice));
        let nothing = found.is_empty().then_some("Nothing found");
        vec![(nothing, found)]
    }

    /// One thing to add, or to take off again if it is already on the page. It can also be dragged there.
    fn choice(&mut self, ui: &mut Ui, name: &str, button: Value) {
        let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width() - 10.0, 42.0), Sense::click_and_drag());
        let sliders = button["sliders"] == true;
        // There can be more than one empty space.
        let single = button["card"] != "space";
        let same = |tile: &Tile| controls::action(&tile.button) == controls::action(&button);
        let there = if sliders { self.page().sliders } else { single && self.page().tiles.iter().any(same) };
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

    fn layouts(&mut self, ui: &mut Ui, now: &Snapshot) {
        if self.shelf.apps.is_none() {
            return quiet(ui, "Looking for your apps", MUTED);
        }
        let present = self.page().buttons();
        // Once a layout was picked, only buttons the person arranged themselves are worth keeping.
        let ready_made = present.is_empty() || self.shelf.layouts.iter().any(|layout| layout.buttons == present);
        let mut choices: Vec<(&str, Vec<Value>)> = Vec::new();
        if !now.earlier_buttons.is_empty() && now.earlier_buttons != present {
            choices.push(("Your earlier buttons", now.earlier_buttons.clone()));
        }
        choices.extend(self.shelf.layouts.iter().map(|layout| (layout.name, layout.buttons.clone())));
        ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            for (name, buttons) in choices {
                if self.layout(ui, name, &buttons, buttons == present) {
                    self.finish_renaming();
                    let before = self.written();
                    self.page().tiles = self.tiles(&buttons);
                    self.chosen = None;
                    self.save(before, (!ready_made).then(|| present.clone()));
                    self.adding = false;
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

fn deleted(ui: &Ui) -> bool {
    ui.input(|input| input.key_pressed(Key::Delete))
}

/// A small picture of one of the phone's sliders.
fn slider(ui: &Ui, rect: Rect, symbol: &str, at: f32) {
    let middle = rect.center().y;
    let side = (rect.height() * 0.5).clamp(10.0, 18.0);
    symbols::paint(ui, symbol, pos2(rect.left() + 9.0 + side / 2.0, middle), side, TEXT);
    let (from, to) = (rect.left() + 17.0 + side, rect.right() - 13.0);
    let here = from + (to - from) * at;
    let painter = ui.painter();
    painter.line_segment([pos2(from, middle), pos2(to, middle)], Stroke::new(3.0, Color32::from_white_alpha(28)));
    painter.line_segment([pos2(from, middle), pos2(here, middle)], Stroke::new(3.0, MUTED));
    painter.circle_filled(pos2(here, middle), (side * 0.4).min(6.0), TEXT);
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
            let mut hand = Self { editor: Editor::new(&context, true), context, deck, time: 0.0, window, places: HashMap::new() };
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
}
