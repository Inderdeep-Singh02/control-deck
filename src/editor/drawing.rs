//! The phone's page as a picture, in any theme and at any size.

use eframe::egui::epaint::RectShape;
use eframe::egui::{
    Align2, Color32, ColorImage, CornerRadius, FontId, Id, Pos2, Rect, Stroke, StrokeKind, TextureHandle, TextureOptions, Ui,
    Vec2, pos2, vec2,
};
use serde_json::Value;

use super::{EDGES, Measure, Shelf, line};
use crate::link::Room;
use crate::themes::Theme;
use crate::window::BLUE_HOVER;
use crate::{buttons, symbols};

pub fn quieter(colour: Color32) -> Color32 {
    colour.gamma_multiply(0.62)
}

/// The colours a theme's page goes through, as a picture that can be stretched.
fn sky(ui: &Ui, theme: &'static Theme) -> TextureHandle {
    let id = Id::unique(("sky", theme.id));
    if let Some(known) = ui.data(|data| data.get_temp::<TextureHandle>(id)) {
        return known;
    }
    let picture = ColorImage::new([1, theme.page.len()], theme.page.to_vec());
    let sky = ui.ctx().load_texture(theme.id, picture, TextureOptions::LINEAR);
    ui.data_mut(|data| data.insert_temp(id, sky.clone()));
    sky
}

pub fn screen(ui: &Ui, theme: &'static Theme, rect: Rect, round: f32) {
    let half = 0.5 / theme.page.len() as f32;
    let middle = Rect::from_min_max(pos2(0.5, half), pos2(0.5, 1.0 - half));
    let shape = RectShape::filled(rect, CornerRadius::from(round), Color32::WHITE);
    ui.painter().add(shape.with_texture(sky(ui, theme).id(), middle));
}

/// How round something this large is in this theme. `scale` is how large the phone is drawn.
fn round(theme: &Theme, rect: Rect, scale: f32) -> f32 {
    (theme.round * scale).min(rect.height() / 2.0)
}

pub fn key(ui: &Ui, theme: &Theme, rect: Rect, scale: f32, lit: bool) {
    let round = round(theme, rect, scale);
    if let Some(lip) = theme.lip {
        ui.painter().rect_filled(rect.translate(vec2(0.0, 4.0 * scale)), round, lip);
    }
    ui.painter().rect_filled(rect, round, theme.key);
    if lit {
        ui.painter().rect_filled(rect, round, theme.ink.gamma_multiply(0.1));
    }
    ui.painter().rect_stroke(rect, round, Stroke::new(1.0, theme.edge), StrokeKind::Inside);
}

pub fn card(ui: &Ui, theme: &Theme, rect: Rect, scale: f32, lit: bool) {
    let round = round(theme, rect, scale);
    ui.painter().rect_filled(rect, round, theme.card);
    if lit {
        ui.painter().rect_filled(rect, round, theme.card_ink.gamma_multiply(0.1));
    }
    if theme.lip.is_none() {
        ui.painter().rect_stroke(rect, round, Stroke::new(1.0, theme.edge), StrokeKind::Inside);
    }
}

pub fn outline(ui: &Ui, theme: &Theme, rect: Rect, scale: f32) {
    ui.painter().rect_stroke(rect, round(theme, rect, scale), Stroke::new(2.0, BLUE_HOVER), StrokeKind::Outside);
}

/// One of the phone's sliders.
pub fn slider(ui: &Ui, theme: &Theme, rect: Rect, symbol: &str, at: f32) {
    let ink = theme.card_ink;
    let middle = rect.center().y;
    let side = (rect.height() * 0.5).clamp(6.0, 18.0);
    symbols::paint(ui, symbol, pos2(rect.left() + side * 0.5 + side / 2.0, middle), side, ink);
    let (from, to) = (rect.left() + side * 2.0, rect.right() - side * 0.8);
    let here = from + (to - from) * at;
    let (painter, thick) = (ui.painter(), (side / 6.0).max(1.0));
    let full = if theme.round < 14.0 { theme.on } else { ink };
    painter.line_segment([pos2(from, middle), pos2(to, middle)], Stroke::new(thick, ink.gamma_multiply(0.2)));
    painter.line_segment([pos2(from, middle), pos2(here, middle)], Stroke::new(thick, full));
    painter.circle_filled(pos2(here, middle), side * 0.36, full);
}

/// Volume and brightness across the top.
pub fn sliders(ui: &Ui, theme: &Theme, rect: Rect, scale: f32, lit: bool) {
    card(ui, theme, rect, scale, lit);
    let (one, two) = if rect.width() > rect.height() * 5.0 {
        rect.split_left_right_at_fraction(0.5)
    } else {
        rect.split_top_bottom_at_fraction(0.5)
    };
    slider(ui, theme, one, "sound", 0.45);
    slider(ui, theme, two, "sun", 0.7);
}

/// The song on the card for what is playing.
fn player(ui: &Ui, theme: &Theme, name: &str, rect: Rect, scale: f32) {
    let (ink, soft) = (theme.card_ink, quieter(theme.card_ink));
    let (high, wide, edge) = (rect.height(), rect.width(), 10.0 * scale);
    let tall = high > wide * 0.85;
    let side = if tall { (high * 0.52).min(wide * 0.7) } else { (high - edge * 2.0).min(wide * 0.36) };
    let side = if high > 120.0 * scale && !tall { side.min(high * 0.58) } else { side };
    let left = if tall { rect.center().x - side / 2.0 } else { rect.left() + edge };
    let cover = Rect::from_min_size(pos2(left, rect.top() + edge), Vec2::splat(side));
    let painter = ui.painter();
    painter.rect_filled(cover, (8.0 * scale).min(theme.round * scale), ink.gamma_multiply(0.14));
    symbols::paint(ui, "note", cover.center(), side * 0.42, soft);
    let play = |at: Pos2, size: f32| {
        painter.circle_filled(at, size, theme.on);
        symbols::paint(ui, "play", at, size, theme.on_ink);
    };
    let size = (12.5 * scale).max(5.0);
    if tall {
        let text = line(ui, name, FontId::proportional(size), ink, wide - edge * 2.0);
        painter.galley(pos2(rect.center().x - text.size().x / 2.0, cover.bottom() + edge * 0.6), text, ink);
    } else {
        let text = line(ui, name, FontId::proportional(size), ink, (rect.right() - cover.right() - edge * 2.0).max(1.0));
        painter.galley(pos2(cover.right() + edge, cover.center().y - text.size().y / 2.0), text, ink);
    }
    let middle = pos2(rect.center().x, (cover.bottom() + rect.bottom()) / 2.0 + if tall { edge } else { 0.0 });
    if tall || high > 120.0 * scale {
        for (sign, at) in [("previous", -1.0), ("next", 1.0)] {
            symbols::paint(ui, sign, middle + vec2(at * wide * 0.2, 0.0), 19.0 * scale, ink);
        }
        play(middle, 17.0 * scale);
    } else if wide > high * 2.5 {
        play(pos2(rect.right() - high * 0.42, rect.center().y), (high * 0.24).min(20.0 * scale));
    }
}

fn sessions(ui: &Ui, theme: &Theme, name: &str, rect: Rect, scale: f32) {
    let (ink, edge) = (theme.card_ink, 11.0 * scale);
    let text = line(ui, name, FontId::proportional((12.5 * scale).max(5.0)), quieter(ink), rect.width() - edge * 2.0);
    let begin = rect.top() + edge * 0.8 + text.size().y;
    ui.painter().galley(rect.min + vec2(edge, edge * 0.7), text, ink);
    let row = 32.0 * scale;
    let colours = [Color32::from_rgb(255, 176, 58), Color32::from_rgb(90, 180, 255), quieter(ink)];
    for (index, wide) in [0.62, 0.48, 0.56, 0.4].iter().enumerate() {
        let middle = begin + row * (index as f32 + 0.6);
        if middle + row * 0.4 > rect.bottom() {
            break;
        }
        let from = rect.left() + edge;
        ui.painter().circle_filled(pos2(from + 5.0 * scale, middle), 4.5 * scale, colours[index.min(2)]);
        let bar = |top: f32, wide: f32, shade: f32| {
            let begin = pos2(from + 19.0 * scale, middle + top * scale);
            let bar = Rect::from_min_size(begin, vec2((rect.width() - edge * 4.0) * wide, 5.0 * scale));
            ui.painter().rect_filled(bar, 2.5 * scale, ink.gamma_multiply(shade));
        };
        bar(-8.0, *wide, 0.8);
        bar(3.0, wide * 0.7, 0.3);
    }
}

/// A button or card as the phone shows it.
pub fn tile(ui: &Ui, shelf: &mut Shelf, theme: &Theme, button: &Value, rect: Rect, scale: f32, lit: bool) {
    let name = button["label"].as_str().unwrap_or_default();
    let kind = button["card"].as_str();
    match kind {
        Some("space") => {
            let painter = ui.painter();
            let edge = Stroke::new(1.0, theme.ink.gamma_multiply(if lit { 0.4 } else { 0.16 }));
            painter.rect_stroke(rect, round(theme, rect, scale), edge, StrokeKind::Inside);
            return;
        }
        Some(_) => card(ui, theme, rect, scale, lit),
        None => key(ui, theme, rect, scale, lit),
    }
    let (ink, painter) = (theme.card_ink, ui.painter());
    let (high, wide) = (rect.height(), rect.width());
    let size = (12.5 * scale).max(5.0);
    match kind {
        Some(card @ ("volume" | "brightness")) => {
            slider(ui, theme, rect, if card == "volume" { "sound" } else { "sun" }, 0.55);
        }
        Some("music") => player(ui, theme, name, rect, scale),
        Some("sessions") => sessions(ui, theme, name, rect, scale),
        Some("clock") => {
            let font = FontId::proportional((wide * 0.27).min(high * 0.5));
            painter.text(rect.center(), Align2::CENTER_CENTER, "10:09", font, ink);
        }
        Some(_) => {
            let edge = 11.0 * scale;
            let text = line(ui, name, FontId::proportional(size), ink, wide - edge * 2.0);
            painter.galley(rect.min + vec2(edge, edge * 0.7), text, ink);
            let wave = |part: f32| {
                let up = (part * 11.0).sin() * 0.35 + (part * 23.0).sin() * 0.2;
                pos2(rect.left() + edge + part * (wide - edge * 2.0), rect.bottom() - high * 0.24 - up * high * 0.16)
            };
            let trend = Stroke::new((1.6 * scale).max(1.0), quieter(ink));
            painter.line((0..=24).map(|step| wave(step as f32 / 24.0)).collect(), trend);
        }
        None => {
            let text = line(ui, name, FontId::proportional((11.5 * scale.min(1.15)).max(5.0)), theme.ink, wide - 5.0);
            // A little less room for the name on a small picture of a phone.
            let foot = if high < 46.0 && scale > 0.5 || scale < 0.42 { 0.0 } else { text.size().y + 6.0 * scale };
            let picture = ((high - foot).min(wide) * 0.46).clamp(6.0, 44.0);
            if foot > 0.0 {
                let at = pos2(rect.center().x - text.size().x / 2.0, rect.bottom() - 5.0 * scale - text.size().y);
                painter.galley(at, text, theme.ink);
            }
            let middle = pos2(rect.center().x, rect.top() + (high - foot) / 2.0 + if foot > 0.0 { 1.0 } else { 0.0 });
            shelf.paint(ui, button, middle, picture, theme.ink);
        }
    }
}

/// How large a phone is with this much width, or with this much height.
pub fn phone_size(room: &Room, space: Vec2) -> Vec2 {
    let whole = vec2(room.wide, room.high) + Vec2::splat(EDGES * 2.0);
    whole * (space.x / whole.x).min(space.y / whole.y)
}

/// A whole page, only to look at.
pub fn page(ui: &Ui, shelf: &mut Shelf, theme: &'static Theme, page: &Value, room: &Room, rect: Rect) {
    let scale = rect.width() / (room.wide + EDGES * 2.0);
    screen(ui, theme, rect, 26.0 * scale);
    let inside = rect.shrink(EDGES * scale);
    let with_sliders = page["sliders"].as_bool().unwrap_or(true);
    let top = if with_sliders { room.sliders * scale } else { 0.0 };
    if with_sliders {
        sliders(ui, theme, Rect::from_min_size(inside.min, vec2(inside.width(), top - room.gap * scale)), scale, false);
    }
    let buttons = page["buttons"].as_array().map_or(&[][..], Vec::as_slice);
    let sizes: Vec<_> = buttons.iter().map(buttons::size).collect();
    if sizes.is_empty() {
        return;
    }
    let places = Measure::new(room, with_sliders, &sizes, scale).places(&sizes).0;
    for (button, place) in buttons.iter().zip(places) {
        let place = place.translate(inside.min.to_vec2() + vec2(0.0, top));
        if place.top() < inside.bottom() {
            tile(ui, shelf, theme, button, place, scale, false);
        }
    }
}

/// A theme with one of everything.
pub fn sample(ui: &Ui, theme: &'static Theme, rect: Rect) {
    const SCALE: f32 = 0.62;
    screen(ui, theme, rect, 14.0);
    let mut inside = rect.shrink2(vec2(13.0, 12.0));
    if let Some(band) = theme.band {
        let strip = Rect::from_min_size(rect.min, vec2(rect.width(), 17.0));
        ui.painter().rect_filled(strip, CornerRadius { nw: 14, ne: 14, sw: 0, se: 0 }, band);
        inside.min.y = strip.bottom() + 9.0;
    }
    let (tabs, gap) = (28.0, 7.0);
    let bar = Rect::from_min_max(pos2(inside.left(), inside.bottom() - tabs), inside.max);
    let above = bar.top() - gap - inside.top();
    let song = Rect::from_min_size(inside.min, vec2(inside.width(), (above - gap) * 0.5));
    card(ui, theme, song, SCALE, false);
    player(ui, theme, "Now playing", song, SCALE);
    let keys = Rect::from_min_max(pos2(inside.left(), song.bottom() + gap), pos2(inside.right(), bar.top() - gap));
    let wide = (keys.width() - gap * 3.0) / 4.0;
    for (index, sign) in ["headphones", "mic", "screenshot", "lock"].iter().enumerate() {
        let place = Rect::from_min_size(keys.min + vec2(index as f32 * (wide + gap), 0.0), vec2(wide, keys.height()));
        key(ui, theme, place, SCALE, false);
        if index == 0 {
            ui.painter().rect_filled(place, round(theme, place, SCALE), theme.on);
        }
        symbols::paint(ui, sign, place.center(), 19.0, if index == 0 { theme.on_ink } else { theme.ink });
    }
    let round = if theme.round < 15.0 { theme.round * SCALE } else { bar.height() / 2.0 };
    ui.painter().rect_filled(bar, round, theme.card);
    ui.painter().rect_stroke(bar, round, Stroke::new(1.0, theme.edge.gamma_multiply(0.8)), StrokeKind::Inside);
    let step = bar.width() / 4.0;
    for (index, sign) in ["grid", "sound", "code", "pulse"].iter().enumerate() {
        let place = Rect::from_min_size(bar.min + vec2(index as f32 * step, 0.0), vec2(step, bar.height())).shrink(3.0);
        if index == 0 {
            let open = match theme.id {
                "glass" => Color32::from_white_alpha(70),
                "paper" => theme.ink,
                _ => theme.on,
            };
            ui.painter().rect_filled(place, (round - 3.0).max(0.0), open);
        }
        let ink = if index > 0 || theme.id == "glass" { theme.card_ink } else { theme.on_ink };
        symbols::paint(ui, sign, place.center(), 15.0, ink);
    }
}
