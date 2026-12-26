//! What a button can do besides opening an app, and the ready-made layouts.

use serde_json::{Value, json};

pub use crate::shortcuts::CONTROLS;

/// An app on this laptop.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct App {
    /// What a button's "app" holds.
    pub id: String,
    pub name: String,
    /// Minutes of use the laptop has counted, with an extra one for each time it was opened.
    pub used: u64,
}

pub struct Control {
    pub group: &'static str,
    /// What layouts call it. The label is what people see.
    id: &'static str,
    pub label: &'static str,
    pub icon: &'static str,
    kind: &'static str,
    value: &'static str,
}

pub const SOUND: &str = "Music and sound";
pub const LAPTOP: &str = "Laptop";
pub const EDITING: &str = "Editing";
pub const BROWSER: &str = "Browser";
pub const SLIDES: &str = "Slides";
pub const CODING: &str = "VS Code";
pub const AGENTS: &str = "Claude Code and Codex";

pub const fn control(
    group: &'static str,
    id: &'static str,
    label: &'static str,
    icon: &'static str,
    kind: &'static str,
    value: &'static str,
) -> Control {
    Control { group, id, label, icon, kind, value }
}

/// Apps a new deck starts with if the laptop hasn't counted enough use yet.
const WELL_KNOWN: &[&str] = &[
    "Google Chrome", "Safari", "Microsoft Edge", "Firefox", "File Explorer", "Finder", "Spotify", "WhatsApp", "Messages",
    "FaceTime", "Discord", "Visual Studio Code", "Word", "Excel", "PowerPoint", "Notepad", "Notes", "Calendar",
    "Calculator", "Settings", "System Settings",
];
const MUSIC: &[&str] =
    &["Spotify", "Apple Music", "Music", "YouTube Music", "Amazon Music", "TIDAL", "Deezer", "SoundCloud", "iTunes", "VLC", "Media Player"];
const CALLS: &[&str] =
    &["WhatsApp", "FaceTime", "Discord", "Zoom", "zoom.us", "Microsoft Teams", "Slack", "Telegram", "Signal", "Skype", "Webex", "Google Meet"];
const BROWSERS: &[&str] =
    &["Google Chrome", "Safari", "Microsoft Edge", "Firefox", "Brave", "Opera", "Vivaldi", "Arc", "DuckDuckGo"];
const ASSISTANTS: &[&str] = &["Claude", "Codex", "ChatGPT", "Claude Code"];
const EDITORS: &[&str] = &[
    "Visual Studio Code", "Cursor", "Windsurf", "Zed", "IntelliJ IDEA", "PyCharm", "WebStorm", "Android Studio", "Xcode",
    "Visual Studio 2026", "Visual Studio 2022", "Sublime Text", "Notepad++",
];
const TERMINALS: &[&str] = &["Terminal", "Windows Terminal", "iTerm", "Warp", "Ghostty", "Git Bash", "Windows PowerShell"];
const TOOLS: &[&str] = &[
    "GitHub Desktop", "Docker Desktop", "TablePlus", "Postman", "DBeaver", "Insomnia", "Figma", "Notion", "Obsidian",
    "File Explorer", "Finder",
];
const PRESENTERS: &[&str] = &["PowerPoint", "Keynote", "Canva", "Google Slides", "OBS Studio"];

impl Control {
    pub fn button(&self) -> Value {
        json!({"label": self.label, "icon": self.icon, self.kind: self.value})
    }
}

/// What fits under a small picture: "Google Chrome" is "Chrome".
pub fn short_name(name: &str) -> String {
    match name {
        "Visual Studio Code" => return "VS Code".into(),
        "File Explorer" => return "Files".into(),
        "System Settings" => return "Settings".into(),
        "zoom.us" => return "Zoom".into(),
        _ => {}
    }
    let short = ["Google ", "Microsoft ", "Mozilla "].iter().find_map(|maker| name.strip_prefix(maker));
    short.unwrap_or(name).into()
}

pub fn app_button(app: &App) -> Value {
    json!({"label": short_name(&app.name), "app": app.id})
}

pub struct Card {
    id: &'static str,
    pub label: &'static str,
    pub icon: &'static str,
}

/// What can be looked at on the Deck, next to what can be pressed.
pub const CARDS: &[Card] = &[
    Card { id: "music", label: "Now playing", icon: "note" },
    Card { id: "sessions", label: "Coding sessions", icon: "code" },
    Card { id: "usage", label: "AI usage", icon: "gauge" },
    Card { id: "volume", label: "Volume", icon: "sound" },
    Card { id: "brightness", label: "Brightness", icon: "sun" },
    Card { id: "clock", label: "Clock", icon: "clock" },
    Card { id: "processor", label: "Processor", icon: "pulse" },
    Card { id: "memory", label: "Memory", icon: "pulse" },
    Card { id: "graphics", label: "Graphics", icon: "pulse" },
    Card { id: "disk", label: "Disk", icon: "pulse" },
    Card { id: "network", label: "Network", icon: "wifi" },
    Card { id: "space", label: "Empty space", icon: "space" },
];

impl Card {
    pub fn button(&self) -> Value {
        json!({"label": self.label, "icon": self.icon, "card": self.id})
    }
}

fn card(id: &str, size: &str) -> Value {
    let mut button = CARDS.iter().find(|card| card.id == id).map(Card::button).unwrap_or_default();
    button["size"] = json!(size);
    button
}

fn website(label: &str, address: &str) -> Value {
    json!({"label": label, "icon": "link", "open": address})
}

/// The part of a button that says what it does, without its label and icon.
pub fn action(button: &Value) -> Option<(&str, &str)> {
    crate::buttons::KINDS.iter().find_map(|kind| Some((*kind, button.get(kind)?.as_str()?)))
}

/// A website or a shortcut, if that is what the person typed.
pub fn typed(text: &str, is_shortcut: impl Fn(&str) -> bool) -> Option<Value> {
    let text = text.trim();
    let combo = text.to_lowercase().replace(' ', "");
    if combo.contains('+') && combo.split('+').count() > 1 && is_shortcut(&combo) {
        let names = combo.split('+').map(|key| {
            let mut letters = key.chars();
            letters.next().map(|first| first.to_uppercase().collect::<String>() + letters.as_str()).unwrap_or_default()
        });
        return Some(json!({"label": names.collect::<Vec<_>>().join("+"), "icon": "key", "keys": combo}));
    }
    if text.contains(char::is_whitespace) {
        return None;
    }
    let plain = text.strip_prefix("https://").or(text.strip_prefix("http://")).unwrap_or(text);
    let host = plain.split(['/', '?', '#']).next()?.trim_start_matches("www.");
    let (site, ending) = host.rsplit_once('.')?;
    let ending = ending.split(':').next()?;
    if site.is_empty() || ending.len() < 2 || !ending.chars().all(char::is_alphabetic) {
        return None;
    }
    let address = if plain.len() == text.len() { format!("https://{text}") } else { text.into() };
    Some(website(host, &address))
}

// ------------------------------------------------------------------- layouts

pub struct Layout {
    pub name: &'static str,
    /// Who it is for, or what it is good at.
    pub about: &'static str,
    /// Made for people who write code.
    pub coders: bool,
    /// As they go in deck.json.
    pub pages: Vec<Value>,
}

/// Most used first. Apps nobody opened are left out.
pub fn most_used(apps: &[App]) -> Vec<&App> {
    let mut used: Vec<_> = apps.iter().filter(|app| app.used > 1).collect();
    used.sort_by(|a, b| b.used.cmp(&a.used).then_with(|| a.name.cmp(&b.name)));
    used
}

/// The apps with these names, in this order. "Zoom" also finds "Zoom Workplace".
fn named<'a>(apps: &'a [App], names: &[&str]) -> Vec<&'a App> {
    let find = |name: &&str| {
        let starts = |app: &&App| app.name.strip_prefix(name).is_some_and(|rest| rest.is_empty() || rest.starts_with(' '));
        apps.iter().find(|app| app.name == **name).or_else(|| apps.iter().find(starts))
    };
    let mut found: Vec<&App> = Vec::new();
    for app in names.iter().filter_map(find) {
        if !found.contains(&app) {
            found.push(app);
        }
    }
    found
}

/// Something to tell a coding assistant. It is only typed, so Yes still has to be pressed.
fn prompt(label: &str, icon: &str, text: &str) -> Value {
    json!({"label": label, "icon": icon, "text": text, "size": "2x1"})
}

/// Made for this laptop: only apps it has, most used first. A new deck gets the first one.
pub fn layouts(apps: &[App]) -> Vec<Layout> {
    let used = most_used(apps);
    // On a new laptop there is little to count yet.
    let mut favourites = used.clone();
    favourites.extend(named(apps, WELL_KNOWN).into_iter().filter(|app| !used.contains(app)));

    let first = |many: usize| favourites.iter().take(many).map(|app| app_button(app)).collect::<Vec<_>>();
    let these = |names: &[&str], many: usize| named(apps, names).into_iter().take(many).map(app_button).collect::<Vec<_>>();
    let keys = |names: &str| -> Vec<Value> {
        let find = |id: &str| CONTROLS.iter().find(|control| control.id == id).map(Control::button);
        names.split_whitespace().filter_map(find).collect()
    };
    // Macs keep what is playing to themselves, so there the card has no song to show.
    let player = |size: &str, otherwise: &str| if cfg!(windows) { vec![card("music", size)] } else { keys(otherwise) };
    let ids = |names: &[&str]| named(apps, names).into_iter().map(|app| app.id.clone()).collect::<Vec<_>>();
    let page = |name: &str, sliders: bool, parts: Vec<Vec<Value>>| crate::buttons::page(name, sliders, parts.concat());

    let main = |name: &str| {
        let music = player("4x1", "previous play next screenshot");
        page(name, true, vec![music, keys("sound mic switch lock"), first(12)])
    };
    let code = || {
        let mut tools = [these(ASSISTANTS, 2), these(EDITORS, 2), these(TERMINALS, 1), these(BROWSERS, 1), these(TOOLS, 6)].concat();
        tools.truncate(8);
        page("Code", false, vec![vec![card("sessions", "4x2")], tools, keys("copy paste snip switch")])
    };
    let shortcuts = || {
        page("Shortcuts", false, vec![keys(SHORTCUTS)])
    };
    let machine = || {
        let dials = ["processor", "memory", "graphics", "network"].map(|dial| card(dial, "2x2")).to_vec();
        page("Laptop", false, vec![dials, vec![card("clock", "2x1"), card("disk", "2x1")], keys("tasks windows desktop lock")])
    };
    let layout = |name, about, coders, pages| Layout { name, about, coders, pages };
    vec![
        layout("Everyday", "What's playing, quick controls and your most used apps.", false, vec![main(crate::buttons::FIRST_PAGE)]),
        layout(
            "Simple",
            "Eight big buttons: music, sound, lock and four apps.",
            false,
            vec![page("Main", true, vec![keys("play next sound lock"), first(4)])],
        ),
        layout(
            "Music and films",
            "A big player for the sofa, with volume and full screen.",
            false,
            vec![page(
                "Player",
                true,
                vec![
                    player("4x4", "previous play next"),
                    keys("sound full-video"),
                    these(MUSIC, 3),
                    vec![website("YouTube", "https://www.youtube.com"), website("Netflix", "https://www.netflix.com")],
                ],
            )],
        ),
        layout(
            "Calls and slides",
            "Mute with one tap. Slides come up with your slides app.",
            false,
            vec![
                page("Calls", true, vec![keys("call mic sound screenshot switch lock"), these(CALLS, 6)]),
                // It comes up by itself once the slides do.
                crate::buttons::page_with(page("Slides", false, vec![slides(), these(PRESENTERS, 4)]), &ids(PRESENTERS)),
            ],
        ),
        layout(
            "Office",
            "Copy, paste and windows side by side, next to your apps.",
            false,
            vec![
                page("Work", true, vec![keys("copy paste undo snip snap-left snap-right windows desktop switch lock"), first(6)]),
                page("Browser", false, vec![
                    keys("back forward refresh full-screen new-tab close-tab reopen-tab next-tab"),
                    these(BROWSERS, 4),
                ]),
            ],
        ),
        layout(
            "Coding",
            "Sessions that wait for you, your tools and shortcuts.",
            true,
            vec![code(), shortcuts()],
        ),
        layout(
            "AI assistants",
            "Say yes, stop, or send a ready-made prompt.",
            true,
            vec![
                page("Assistants", false, vec![
                    vec![card("sessions", "4x3")],
                    keys("yes stop earlier mode dictate paste snip switch"),
                    these(ASSISTANTS, 2),
                    these(TERMINALS, 2),
                ]),
                page("Prompts", false, vec![
                    vec![
                        prompt("Continue", "forward", "Continue."),
                        prompt("Plan first", "list", "Make a plan first and wait for my OK."),
                        prompt("Run the tests", "check", "Run the tests and fix what fails."),
                        prompt("Look for bugs", "bug", "Review your changes and look for bugs."),
                        prompt("Explain", "comment", "Explain in simple words what you changed and why."),
                        prompt("Commit", "save", "Commit this with a clear message."),
                    ],
                    vec![sized("yes", "2x1"), sized("stop", "2x1")],
                ]),
            ],
        ),
        layout("Laptop at a glance", "Processor, memory, graphics and network, live.", true, vec![machine()]),
        layout(
            "Full desk",
            "Four pages: home, code, shortcuts and live numbers.",
            true,
            vec![main("Home"), code(), shortcuts(), machine()],
        ),
    ]
}

/// What a page for this app starts with.
pub fn buttons_for(app: &App) -> Vec<Value> {
    let is_one = |names: &[&str]| !named(std::slice::from_ref(app), names).is_empty();
    let keys = |names: &str| -> Vec<Value> {
        let find = |id: &str| CONTROLS.iter().find(|control| control.id == id).map(Control::button);
        names.split_whitespace().filter_map(find).collect()
    };
    if is_one(BROWSERS) {
        keys("back forward refresh full-screen new-tab close-tab reopen-tab next-tab")
    } else if is_one(PRESENTERS) {
        slides()
    } else if is_one(CALLS) {
        keys("call mic sound screenshot")
    } else if is_one(MUSIC) {
        let player = if cfg!(windows) { vec![card("music", "4x4")] } else { keys("previous play next") };
        [player, keys("sound full-video")].concat()
    } else if is_one(EDITORS) {
        keys(SHORTCUTS)
    } else if is_one(ASSISTANTS) || is_one(TERMINALS) {
        [vec![card("sessions", "4x2")], keys("yes stop earlier mode dictate paste snip switch")].concat()
    } else {
        keys("copy paste undo save snip close snap-left snap-right")
    }
}

const SHORTCUTS: &str = "palette open-file find-all terminal comment format rename definition run breakpoint step save";

fn slides() -> Vec<Value> {
    let mut slides = vec![sized("next-slide", "2x2"), sized("slide-back", "2x2")];
    let more = ["start-slides", "end-slides", "black-screen", "sound"];
    slides.extend(more.iter().filter_map(|id| CONTROLS.iter().find(|control| control.id == *id)).map(Control::button));
    slides
}

/// A control that is larger than usual.
fn sized(id: &str, size: &str) -> Value {
    let mut button = CONTROLS.iter().find(|control| control.id == id).map(Control::button).unwrap_or_default();
    button["size"] = json!(size);
    button
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::buttons;

    fn app(name: &str, used: u64) -> App {
        App { id: format!("id.{name}"), name: name.into(), used }
    }

    #[test]
    fn every_control_works_and_has_a_picture() {
        let icons: Value = serde_json::from_str(crate::symbols::FILE).unwrap();
        for control in CONTROLS {
            buttons::parse_list(&[control.button()]).unwrap();
            assert!(icons.get(control.icon).is_some(), "{}", control.icon);
            assert!(CONTROLS.iter().filter(|other| other.id == control.id).count() == 1, "{}", control.id);
        }
        for card in CARDS {
            buttons::parse_list(&[card.button()]).unwrap();
            assert!(icons.get(card.icon).is_some(), "{}", card.icon);
        }
    }

    #[test]
    fn layouts_use_what_the_laptop_has() {
        let apps = [
            app("Notepad", 0), app("Zoom Workplace", 0), app("Google Chrome", 40), app("Spotify", 300), app("Zoomer", 9),
            app("Terminal", 0), app("Claude", 3), app("Visual Studio Code", 5),
        ];
        let layouts = layouts(&apps);
        let labels = |name: &str, page: usize| -> Vec<String> {
            let layout = layouts.iter().find(|layout| layout.name == name).unwrap();
            let buttons = layout.pages[page]["buttons"].as_array().unwrap();
            buttons.iter().map(|button| button["label"].as_str().unwrap().to_string()).collect()
        };
        for layout in &layouts {
            assert!(layout.about.len() < 60 && layout.about.ends_with('.'), "{}", layout.about);
            for page in &layout.pages {
                let buttons = page["buttons"].as_array().unwrap();
                buttons::parse_list(buttons).unwrap();
                assert!(page["name"].as_str().unwrap().len() <= 16 && (6..=24).contains(&buttons.len()), "{page}");
            }
        }
        assert_eq!((layouts[0].name, layouts[0].coders), ("Everyday", false));
        let before = if cfg!(windows) { 5 } else { 8 };
        assert_eq!(labels("Everyday", 0)[before..], ["Spotify", "Chrome", "Zoomer", "VS Code", "Claude", "Notepad"]);
        assert_eq!(labels("Simple", 0), ["Play", "Next", "Sound", "Lock", "Spotify", "Chrome", "Zoomer", "VS Code"]);
        assert_eq!(labels("Calls and slides", 0).last().unwrap(), "Zoom Workplace");
        assert_eq!(labels("Coding", 0)[1..5], ["Claude", "VS Code", "Terminal", "Chrome"]);
        // Every name in a layout is a control that exists.
        assert_eq!((labels("Coding", 1).len(), labels("Office", 1).len(), labels("Calls and slides", 1).len()), (12, 8 + 1, 6));
        assert_eq!(labels("Laptop at a glance", 0).len(), 4 + 2 + 4);
        assert!(layouts.iter().filter(|layout| layout.coders).count() >= 3);
    }

    #[test]
    fn a_page_for_an_app_starts_with_what_goes_with_it() {
        let first = |name: &str| {
            let buttons = buttons_for(&app(name, 0));
            buttons::parse_list(&buttons).unwrap();
            assert!(buttons.len() >= 3, "{name}");
            buttons[0]["label"].as_str().unwrap().to_string()
        };
        let music = if cfg!(windows) { "Now playing" } else { "Previous" };
        for (name, label) in [
            ("Google Chrome", "Back"), ("PowerPoint", "Next slide"), ("Zoom Workplace", "Call"), ("Spotify", music),
            ("Cursor", "Commands"), ("Claude", "Coding sessions"), ("Terminal", "Coding sessions"), ("Word", "Copy"),
        ] {
            assert_eq!(first(name), label, "{name}");
        }
        let apps = [app("PowerPoint", 1), app("Zoom", 1)];
        let layouts = layouts(&apps);
        let slides = layouts.iter().find(|layout| layout.name == "Calls and slides").unwrap();
        assert_eq!((slides.pages[1]["apps"].clone(), slides.pages[0]["apps"].clone()), (json!(["id.PowerPoint"]), Value::Null));
    }

    #[test]
    fn typing_a_website_or_shortcut_offers_it() {
        let is_shortcut = |combo: &str| combo.split('+').all(|key| ["ctrl", "shift", "t"].contains(&key));
        let typed = |text: &str| typed(text, is_shortcut);
        assert_eq!(typed("Ctrl + Shift + T").unwrap(), json!({"label": "Ctrl+Shift+T", "icon": "key", "keys": "ctrl+shift+t"}));
        assert_eq!(typed("youtube.com").unwrap(), website("youtube.com", "https://youtube.com"));
        assert_eq!(typed("https://www.bbc.co.uk/news").unwrap(), website("bbc.co.uk", "https://www.bbc.co.uk/news"));
        for other in ["", "spotify", "c++", "ctrl+banana", "3.5", "hello world.com", ".com", "a."] {
            assert_eq!(typed(other), None, "{other}");
        }
    }
}
