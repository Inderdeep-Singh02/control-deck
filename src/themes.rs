//! How the phone's page can look. web/index.html has the real styles under the same names. These
//! are their main colours, for the pictures in the window.

use eframe::egui::Color32;

pub struct Theme {
    /// As in deck.json and in the page.
    pub id: &'static str,
    pub name: &'static str,
    pub about: &'static str,
    /// The page from top to bottom.
    pub page: &'static [Color32],
    /// The strip behind the phone's own clock, if it isn't part of the page.
    pub band: Option<Color32>,
    pub key: Color32,
    pub edge: Color32,
    /// What a key stands on, for keys with some depth.
    pub lip: Option<Color32>,
    pub ink: Color32,
    /// Cards, and what is written on them.
    pub card: Color32,
    pub card_ink: Color32,
    /// What is switched on, and what is written on it.
    pub on: Color32,
    pub on_ink: Color32,
    /// How round a key of ordinary size is, on the phone.
    pub round: f32,
}

const fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

const WHITE: Color32 = Color32::WHITE;

/// The first is what a new deck has.
pub const THEMES: [Theme; 6] = [
    Theme {
        id: "glass",
        name: "Glass",
        about: "Your wallpaper behind frosted glass.",
        page: &[rgb(0x2b5b80), rgb(0x101c2c)],
        band: None,
        key: Color32::from_rgba_premultiplied(34, 34, 34, 34),
        edge: Color32::from_rgba_premultiplied(74, 74, 74, 74),
        lip: None,
        ink: WHITE,
        card: Color32::from_rgba_premultiplied(34, 34, 34, 34),
        card_ink: WHITE,
        on: rgb(0xe9edf2),
        on_ink: rgb(0x14181e),
        round: 20.0,
    },
    Theme {
        id: "midnight",
        name: "Midnight",
        about: "Black with thin outlines. Easy on the eyes and the battery.",
        page: &[Color32::BLACK],
        band: None,
        key: Color32::BLACK,
        edge: rgb(0x33363d),
        lip: None,
        ink: WHITE,
        card: Color32::BLACK,
        card_ink: WHITE,
        on: WHITE,
        on_ink: Color32::BLACK,
        round: 22.0,
    },
    Theme {
        id: "paper",
        name: "Paper",
        about: "Bright and warm, like a notebook.",
        page: &[rgb(0xe9e2d3)],
        band: Some(rgb(0x29231b)),
        key: rgb(0xfffcf5),
        edge: rgb(0xd5ccba),
        lip: None,
        ink: rgb(0x29231b),
        card: rgb(0xfffcf5),
        card_ink: rgb(0x29231b),
        on: rgb(0xb8321f),
        on_ink: rgb(0xfffcf5),
        round: 12.0,
    },
    Theme {
        id: "terminal",
        name: "Terminal",
        about: "A green screen with square corners.",
        page: &[rgb(0x07100b)],
        band: None,
        key: rgb(0x0c1912),
        edge: rgb(0x25533a),
        lip: None,
        ink: rgb(0x63e694),
        card: rgb(0x0c1912),
        card_ink: rgb(0xd3f8de),
        on: rgb(0x63e694),
        on_ink: rgb(0x04120a),
        round: 5.0,
    },
    Theme {
        id: "keyboard",
        name: "Keyboard",
        about: "Real keys that go down, and small displays.",
        page: &[rgb(0xd8d3c9), rgb(0xc5bfb3)],
        band: Some(rgb(0x211f1b)),
        key: rgb(0xf5f2eb),
        edge: rgb(0xfbf9f5),
        lip: Some(rgb(0x9f9889)),
        ink: rgb(0x26231e),
        card: rgb(0x211f1b),
        card_ink: rgb(0xf6f2ea),
        on: rgb(0xf97733),
        on_ink: rgb(0x211000),
        round: 13.0,
    },
    Theme {
        id: "dusk",
        name: "Dusk",
        about: "The sky just after sunset.",
        page: &[rgb(0x221640), rgb(0x4c2464), rgb(0x9c3b6c), rgb(0xdd6a5e), rgb(0xf2a06a)],
        band: None,
        key: Color32::from_rgba_premultiplied(18, 7, 32, 160),
        edge: Color32::from_rgba_premultiplied(66, 56, 48, 66),
        lip: None,
        ink: WHITE,
        card: Color32::from_rgba_premultiplied(18, 7, 32, 160),
        card_ink: WHITE,
        on: rgb(0xffd3a3),
        on_ink: rgb(0x3a1230),
        round: 26.0,
    },
];

pub fn named(id: &str) -> &'static Theme {
    THEMES.iter().find(|theme| theme.id == id).unwrap_or(&THEMES[0])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_page_knows_every_theme() {
        let page = include_str!("../web/index.html");
        assert!(page.contains(&format!("data-theme=\"{}\"", THEMES[0].id)), "a new deck starts with the first");
        for theme in &THEMES[1..] {
            assert!(page.contains(&format!("[data-theme={}] {{", theme.id)), "{}", theme.id);
        }
        assert_eq!((named("paper").name, named("nonsense").name), ("Paper", "Glass"));
    }
}
