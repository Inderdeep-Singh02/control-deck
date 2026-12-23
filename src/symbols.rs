//! The line drawings the phone shows, also used in the window on the laptop.

use std::cell::RefCell;
use std::collections::HashMap;

use eframe::egui::{Color32, ColorImage, Pos2, Rect, TextureHandle, TextureOptions, Ui, Vec2, pos2};
use resvg::{tiny_skia, usvg};
use serde_json::Value;

/// {name: what goes inside a 24 by 24 <svg>}
pub const FILE: &str = include_str!("../web/icons.json");

thread_local! {
    static DRAWN: RefCell<HashMap<(String, u32), TextureHandle>> = RefCell::default();
}

/// What goes inside a 24 by 24 <svg>, in white and `side` pixels wide.
fn drawn(shapes: &str, side: u32) -> Option<tiny_skia::Pixmap> {
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" color="white" fill="none" stroke="white" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round">{shapes}</svg>"#
    );
    let tree = usvg::Tree::from_str(&svg, &usvg::Options::default(), &usvg::Resolvers::default()).ok()?;
    let mut picture = tiny_skia::Pixmap::new(side, side)?;
    let scale = side as f32 / 24.0;
    resvg::render(&tree, tiny_skia::Transform::from_scale(scale, scale), &mut picture.as_mut());
    Some(picture)
}

/// The same as red, green, blue and alpha, for a menu bar that picks its own colour.
#[cfg_attr(windows, allow(dead_code))]
pub fn render(shapes: &str, side: u32) -> Option<Vec<u8>> {
    Some(drawn(shapes, side)?.data().chunks_exact(4).flat_map(|pixel| [0, 0, 0, pixel[3]]).collect())
}

/// An unknown name gets the picture of a key, like on the phone.
fn draw(name: &str, side: u32) -> Option<ColorImage> {
    let known: Value = serde_json::from_str(FILE).ok()?;
    let picture = drawn(known.get(name).or(known.get("key"))?.as_str()?, side)?;
    Some(ColorImage::from_rgba_premultiplied([side as usize; 2], picture.data()))
}

pub fn paint(ui: &Ui, name: &str, centre: Pos2, side: f32, colour: Color32) {
    let scale = ui.pixels_per_point();
    let pixels = (side * scale).round().max(1.0) as u32;
    let texture = DRAWN.with_borrow_mut(|drawn| {
        if let Some(texture) = drawn.get(&(name.to_string(), pixels)) {
            return Some(texture.clone());
        }
        let texture = ui.ctx().load_texture(name, draw(name, pixels)?, TextureOptions::LINEAR);
        drawn.insert((name.into(), pixels), texture.clone());
        Some(texture)
    });
    let Some(texture) = texture else { return };
    let side = pixels as f32 / scale;
    // On whole pixels, or it gets blurry.
    let corner = centre - Vec2::splat(side / 2.0);
    let corner = pos2((corner.x * scale).round() / scale, (corner.y * scale).round() / scale);
    let whole = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
    ui.painter().image(texture.id(), Rect::from_min_size(corner, Vec2::splat(side)), whole, colour);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_symbol_can_be_drawn() {
        let known: serde_json::Map<String, Value> = serde_json::from_str(FILE).unwrap();
        for name in known.keys() {
            let picture = draw(name, 48).unwrap();
            let inked = picture.pixels().iter().filter(|pixel| pixel.a() > 128).count();
            assert!(inked > 60, "{name}: {inked}");
        }
        assert_eq!(draw("nothing like it", 24).unwrap(), draw("key", 24).unwrap());
    }
}
