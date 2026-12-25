//! Choosing instead of making: the ready-made layouts and the themes, each shown as it looks on the phone.

use eframe::egui::{
    Align, FontId, Frame, Layout as Flow, Margin, Rect, Response, RichText, Role, ScrollArea, Sense, Stroke, StrokeKind, Ui,
    Vec2, WidgetInfo, pos2, vec2,
};
use serde_json::Value;

use super::{Editor, View, drawing, line};
use crate::link::{Snapshot, Wish};
use crate::symbols;
use crate::themes::{self, THEMES, Theme};
use crate::window::{BLUE_HOVER, CARD, EDGE, MUTED, TEXT, main_button, quiet, semibold, text_button, wish};

const GAP: f32 = 14.0;

/// A place in the gallery that can be picked, with a name and a few words under its picture.
fn choice(ui: &mut Ui, size: Vec2, name: &str, about: &str, picked: bool, picture: impl FnOnce(&mut Ui, Rect)) -> Response {
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    response.widget_info(|| WidgetInfo::selected(Role::Button, true, picked, name));
    if !ui.is_rect_visible(rect) {
        return response;
    }
    let lit = response.hovered() || response.has_focus();
    ui.painter().rect_filled(rect, 16, if lit { EDGE } else { CARD });
    let edge = if picked { Stroke::new(2.0, BLUE_HOVER) } else { Stroke::new(1.0, EDGE) };
    ui.painter().rect_stroke(rect, 16, edge, StrokeKind::Inside);
    let inside = rect.shrink(12.0);
    let about = ui.painter().layout(about.into(), FontId::proportional(12.5), MUTED, inside.width());
    let mark = if picked { 22.0 } else { 0.0 };
    let title = line(ui, name, FontId::new(14.5, semibold()), TEXT, inside.width() - mark);
    // The words keep the same place on every card of a row, however many lines they take.
    let words = inside.bottom() - title.size().y - 52.0;
    if picked {
        symbols::paint(ui, "check", pos2(inside.right() - 8.0, words + title.size().y / 2.0), 17.0, BLUE_HOVER);
    }
    let below = words + title.size().y + 2.0;
    ui.painter().galley(pos2(inside.left(), words), title, TEXT);
    ui.painter().galley(pos2(inside.left(), below), about, MUTED);
    picture(ui, Rect::from_min_max(inside.min, pos2(inside.right(), words - 10.0)));
    response
}

/// Rows of equally wide things, as many next to each other as fit.
fn rows(ui: &mut Ui, many: usize, narrowest: f32, most: usize, mut each: impl FnMut(&mut Ui, usize, f32)) {
    let wide = ui.available_width() - 10.0; // the scroll bar's
    let columns = (((wide + GAP) / (narrowest + GAP)) as usize).clamp(1, most);
    let side = (wide - GAP * (columns - 1) as f32) / columns as f32;
    ui.spacing_mut().item_spacing = Vec2::splat(GAP);
    for row in 0..many.div_ceil(columns) {
        ui.horizontal(|ui| {
            for index in row * columns..many.min((row + 1) * columns) {
                each(ui, index, side);
            }
        });
    }
}

impl Editor {
    /// The ready-made layout that is on the phone, if it is one.
    fn in_use(&self) -> Option<usize> {
        let now = self.written();
        self.shelf.layouts.iter().position(|layout| layout.pages == now)
    }

    fn put_on_phone(&mut self, pages: &[Value]) {
        self.finish_renaming();
        let before = self.written();
        // Only what the person arranged themselves is worth keeping.
        let own = !self.pages.iter().all(|page| page.tiles.is_empty()) && self.in_use().is_none();
        self.fill(pages);
        self.open = 0;
        self.save(before.clone(), own.then_some(before));
    }

    pub(super) fn gallery(&mut self, ui: &mut Ui, now: &Snapshot) {
        if self.shelf.apps.is_none() {
            return quiet(ui, "Looking for your apps", MUTED);
        }
        let in_use = self.in_use();
        self.on_phone(ui, now, in_use);
        let theme = themes::named(&now.theme);
        let mut open = None;
        ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            for (title, coders) in [("For everyone", false), ("For people who code", true)] {
                ui.add_space(4.0);
                ui.label(RichText::new(title).size(13.5).family(semibold()).color(MUTED));
                let those: Vec<_> = (0..self.shelf.layouts.len()).filter(|&at| self.shelf.layouts[at].coders == coders).collect();
                rows(ui, those.len(), 148.0, 5, |ui, index, wide| {
                    let at = those[index];
                    let layout = &self.shelf.layouts[at];
                    let (name, about, pages) = (layout.name, layout.about, layout.pages.clone());
                    let picture = |ui: &mut Ui, space: Rect| {
                        let dots = if pages.len() > 1 { 12.0 } else { 0.0 };
                        let size = drawing::phone_size(&now.rooms[0], space.size() - vec2(0.0, 12.0));
                        let phone = Rect::from_center_size(space.center() - vec2(0.0, 6.0), size);
                        drawing::page(ui, &mut self.shelf, theme, &pages[0], &now.rooms[0], phone);
                        if dots > 0.0 {
                            for index in 0..pages.len() {
                                let along = (index as f32 - (pages.len() - 1) as f32 / 2.0) * 9.0;
                                let at = pos2(space.center().x + along, phone.bottom() + 9.0);
                                ui.painter().circle_filled(at, 2.5, if index == 0 { TEXT } else { MUTED.gamma_multiply(0.6) });
                            }
                        }
                    };
                    if choice(ui, vec2(wide, 254.0), name, about, in_use == Some(at), picture).clicked() {
                        open = Some(at);
                    }
                });
                ui.add_space(6.0);
            }
        });
        if let Some(at) = open {
            self.trail.push(View::Layout(at));
        }
    }

    /// What is on the phone now, and the way back to what the person made.
    fn on_phone(&mut self, ui: &mut Ui, now: &Snapshot, in_use: Option<usize>) {
        let frame = Frame::new().fill(CARD).stroke(Stroke::new(1.0, EDGE)).corner_radius(14);
        frame.inner_margin(Margin::symmetric(14, 6)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.allocate_ui_with_layout(vec2(ui.available_width(), 34.0), Flow::right_to_left(Align::Center), |ui| {
                if ui.button("Edit").clicked() {
                    self.trail.push(View::Edit);
                }
                if in_use.is_some() && !now.own_pages.is_empty() {
                    ui.add_space(6.0);
                    if text_button(ui, "Back to my own", BLUE_HOVER, "Back to my own".into()).clicked() {
                        self.put_on_phone(&now.own_pages);
                    }
                }
                ui.with_layout(Flow::left_to_right(Align::Center), |ui| {
                    let (spot, _) = ui.allocate_exact_size(vec2(20.0, 20.0), Sense::hover());
                    symbols::paint(ui, "phone", spot.center(), 18.0, MUTED);
                    ui.spacing_mut().item_spacing.x = 5.0;
                    ui.label(RichText::new("In use:").color(MUTED));
                    let name = in_use.map_or("Your own layout", |at| self.shelf.layouts[at].name);
                    ui.add(eframe::egui::Label::new(RichText::new(name).family(semibold())).truncate());
                });
            });
        });
        ui.add_space(4.0);
    }

    /// One layout with all its pages, and the button to use it.
    pub(super) fn layout_page(&mut self, ui: &mut Ui, now: &Snapshot, at: usize) {
        let Some(layout) = self.shelf.layouts.get(at) else { return };
        let (about, pages) = (layout.about, layout.pages.clone());
        ui.label(RichText::new(about).color(MUTED));
        let (all, foot) = (ui.available_rect_before_wrap(), 56.0);
        let space = Rect::from_min_max(all.min + vec2(0.0, 6.0), pos2(all.right(), all.bottom() - foot));
        let named = if pages.len() > 1 { 26.0 } else { 0.0 };
        // Four pages in a small window go in two rows.
        let across = if space.width() < 480.0 { pages.len().min(2) } else { pages.len() };
        let down = pages.len().div_ceil(across);
        let one = vec2((space.width() - 20.0 * (across - 1) as f32) / across as f32, space.height() / down as f32 - named - 8.0);
        let phone = drawing::phone_size(&now.rooms[0], one);
        let wide = phone.x * across as f32 + 20.0 * (across - 1) as f32;
        let theme = themes::named(&now.theme);
        for (index, page) in pages.iter().enumerate() {
            let (column, row) = ((index % across) as f32, (index / across) as f32);
            let left = space.center().x - wide / 2.0 + column * (phone.x + 20.0);
            let high = space.height() / down as f32;
            let corner = pos2(left, space.top() + named + row * high + (high - named - phone.y).max(0.0) / 2.0);
            let screen = Rect::from_min_size(corner, phone);
            if named > 0.0 {
                let text = line(ui, page["name"].as_str().unwrap_or_default(), FontId::new(13.5, semibold()), MUTED, phone.x);
                ui.painter().galley(pos2(screen.center().x - text.size().x / 2.0, corner.y - 22.0), text, MUTED);
            }
            drawing::page(ui, &mut self.shelf, theme, page, &now.rooms[0], screen);
        }
        let below = Rect::from_min_max(pos2(all.left(), all.bottom() - foot + 12.0), all.max);
        let used = self.in_use() == Some(at);
        ui.scope_builder(eframe::egui::UiBuilder::new().max_rect(below).layout(Flow::top_down(Align::Center)), |ui| {
            if !used {
                if main_button(ui, "Use this layout", true) {
                    self.put_on_phone(&pages);
                }
                return;
            }
            let words = "In use";
            let font = FontId::new(14.5, semibold());
            let text = line(ui, words, font, TEXT, 300.0);
            let rest = if self.undo.is_empty() { 78.0 } else { 134.0 };
            ui.allocate_ui_with_layout(vec2(text.size().x + 34.0 + rest, 36.0), Flow::left_to_right(Align::Center), |ui| {
                let (spot, _) = ui.allocate_exact_size(vec2(20.0, 20.0), Sense::hover());
                symbols::paint(ui, "check", spot.center(), 18.0, BLUE_HOVER);
                ui.label(RichText::new(words).family(semibold()));
                if ui.button("Edit").clicked() {
                    self.trail.push(View::Edit);
                }
                if !self.undo.is_empty() && text_button(ui, "Undo", MUTED, "Undo".into()).clicked() {
                    self.go_back();
                }
            });
        });
    }

    pub(super) fn themes(&mut self, ui: &mut Ui, now: &Snapshot) {
        ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            rows(ui, THEMES.len(), 240.0, 3, |ui, index, wide| {
                let theme: &'static Theme = &THEMES[index];
                let picked = themes::named(&now.theme).id == theme.id;
                let sample = |ui: &mut Ui, space: Rect| drawing::sample(ui, theme, space);
                if choice(ui, vec2(wide, 285.0), theme.name, theme.about, picked, sample).clicked() && !picked {
                    wish(Wish::Theme(theme.id.into()));
                }
            });
        });
    }
}
