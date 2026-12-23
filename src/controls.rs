//! What a button can do besides opening an app, and the ready-made layouts.

use serde_json::{Value, json};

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

const SOUND: &str = "Music and sound";
const LAPTOP: &str = "Laptop";
const EDITING: &str = "Editing";
const BROWSER: &str = "Browser";
const SLIDES: &str = "Slides";

const fn control(
    group: &'static str,
    id: &'static str,
    label: &'static str,
    icon: &'static str,
    kind: &'static str,
    value: &'static str,
) -> Control {
    Control { group, id, label, icon, kind, value }
}

pub const CONTROLS: &[Control] = &[
    control(SOUND, "previous", "Previous", "previous", "do", "previous"),
    control(SOUND, "play", "Play", "play", "do", "play"),
    control(SOUND, "next", "Next", "next", "do", "next"),
    control(SOUND, "sound", "Sound", "sound", "do", "mute"),
    control(SOUND, "volume-down", "Quieter", "volume-down", "keys", "volumedown"),
    control(SOUND, "volume-up", "Louder", "volume-up", "keys", "volumeup"),
    control(SOUND, "mic", "Mic", "mic", "do", "mic"),
    control(SOUND, "call", "Call", "call", "do", "call"),
    control(LAPTOP, "switch", "Last app", "switch", "keys", "alt+tab"),
    control(LAPTOP, "windows", "Windows", "windows", "keys", "win+tab"),
    control(LAPTOP, "desktop", "Desktop", "desktop", "keys", "win+d"),
    control(LAPTOP, "snap-left", "Snap left", "snap-left", "keys", "win+left"),
    control(LAPTOP, "snap-right", "Snap right", "snap-right", "keys", "win+right"),
    control(LAPTOP, "screenshot", "Screenshot", "screenshot", "keys", "win+printscreen"),
    control(LAPTOP, "snip", "Snip", "snip", "keys", "win+shift+s"),
    control(LAPTOP, "full-screen", "Full screen", "expand", "keys", "f11"),
    control(LAPTOP, "close", "Close window", "close", "keys", "alt+f4"),
    control(LAPTOP, "tasks", "Task Manager", "pulse", "keys", "ctrl+shift+esc"),
    control(LAPTOP, "lock", "Lock", "lock", "do", "lock"),
    control(EDITING, "copy", "Copy", "copy", "keys", "ctrl+c"),
    control(EDITING, "paste", "Paste", "paste", "keys", "ctrl+v"),
    control(EDITING, "undo", "Undo", "undo", "keys", "ctrl+z"),
    control(EDITING, "emoji", "Emoji", "smile", "keys", "win+."),
    control(BROWSER, "back", "Back", "back", "keys", "alt+left"),
    control(BROWSER, "forward", "Forward", "forward", "keys", "alt+right"),
    control(BROWSER, "refresh", "Refresh", "refresh", "keys", "f5"),
    control(BROWSER, "new-tab", "New tab", "plus", "keys", "ctrl+t"),
    control(BROWSER, "close-tab", "Close tab", "close", "keys", "ctrl+w"),
    control(BROWSER, "reopen-tab", "Reopen tab", "undo", "keys", "ctrl+shift+t"),
    control(BROWSER, "next-tab", "Next tab", "next-tab", "keys", "ctrl+tab"),
    control(SLIDES, "slide-back", "Slide back", "back", "keys", "pageup"),
    control(SLIDES, "next-slide", "Next slide", "forward", "keys", "pagedown"),
    control(SLIDES, "start-slides", "Start slides", "play", "keys", "f5"),
    control(SLIDES, "end-slides", "End slides", "close", "keys", "esc"),
    control(SLIDES, "black-screen", "Black screen", "hide", "keys", "b"),
];

/// Apps a new deck starts with if the laptop hasn't counted enough use yet.
const WELL_KNOWN: &[&str] = &[
    "Google Chrome", "Microsoft Edge", "Firefox", "File Explorer", "Spotify", "WhatsApp", "Discord", "Visual Studio Code",
    "Word", "Excel", "PowerPoint", "Notepad", "Calculator", "Settings",
];
const MUSIC: &[&str] =
    &["Spotify", "Apple Music", "YouTube Music", "Amazon Music", "TIDAL", "Deezer", "SoundCloud", "iTunes", "VLC", "Media Player"];
const CALLS: &[&str] =
    &["WhatsApp", "Discord", "Zoom", "Microsoft Teams", "Slack", "Telegram", "Signal", "Skype", "Webex", "Google Meet"];
const BROWSERS: &[&str] =
    &["Google Chrome", "Microsoft Edge", "Firefox", "Brave", "Opera", "Vivaldi", "Arc", "DuckDuckGo"];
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
        _ => {}
    }
    let short = ["Google ", "Microsoft ", "Mozilla "].iter().find_map(|maker| name.strip_prefix(maker));
    short.unwrap_or(name).into()
}

pub fn app_button(app: &App) -> Value {
    json!({"label": short_name(&app.name), "app": app.id})
}

fn website(label: &str, address: &str) -> Value {
    json!({"label": label, "icon": "link", "open": address})
}

/// The part of a button that says what it does, without its label and icon.
pub fn action(button: &Value) -> Option<(&str, &str)> {
    ["do", "keys", "app", "open", "text"].iter().find_map(|kind| Some((*kind, button.get(kind)?.as_str()?)))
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
    pub buttons: Vec<Value>,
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

/// Made for this laptop: only apps it has, most used first.
pub fn layouts(apps: &[App]) -> Vec<Layout> {
    let used = most_used(apps);
    // On a new laptop there is little to count yet.
    let mut favourites = used.clone();
    favourites.extend(named(apps, WELL_KNOWN).into_iter().filter(|app| !used.contains(app)));
    let make = |name, controls: &str, apps: Vec<&App>, more: Vec<Value>| {
        let control = |id| CONTROLS.iter().find(|control| control.id == id).map(Control::button);
        let mut buttons: Vec<_> = controls.split_whitespace().filter_map(control).collect();
        buttons.extend(apps.into_iter().map(app_button));
        buttons.extend(more);
        Layout { name, buttons }
    };
    let first = |many: usize| favourites.iter().take(many).copied().collect::<Vec<_>>();
    vec![
        make("Everyday", "previous play next sound mic screenshot switch lock", first(12), vec![]),
        make("Most used apps", "", first(16), vec![]),
        make(
            "Music",
            "previous play next sound volume-down volume-up",
            named(apps, MUSIC),
            vec![website("YouTube", "https://www.youtube.com")],
        ),
        make("Calls", "call mic sound volume-down volume-up screenshot switch lock", named(apps, CALLS), vec![]),
        make("Work", "copy paste undo snip snap-left snap-right windows desktop switch lock", first(6), vec![]),
        make(
            "Browser",
            "back forward refresh full-screen new-tab close-tab reopen-tab next-tab",
            named(apps, BROWSERS),
            vec![],
        ),
        make(
            "Slides",
            "slide-back next-slide start-slides end-slides black-screen sound",
            named(apps, PRESENTERS),
            vec![],
        ),
    ]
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
    }

    #[test]
    fn layouts_use_what_the_laptop_has() {
        let apps = [app("Notepad", 0), app("Zoom Workplace", 0), app("Google Chrome", 40), app("Spotify", 300), app("Zoomer", 9)];
        let layouts = layouts(&apps);
        let labels = |name: &str| -> Vec<String> {
            let layout = layouts.iter().find(|layout| layout.name == name).unwrap();
            buttons::parse_list(&layout.buttons).unwrap();
            layout.buttons.iter().map(|button| button["label"].as_str().unwrap().to_string()).collect()
        };
        assert_eq!(labels("Most used apps"), ["Spotify", "Chrome", "Zoomer", "Notepad"]);
        assert_eq!(labels("Everyday")[8..], ["Spotify", "Chrome", "Zoomer", "Notepad"]);
        assert_eq!(labels("Calls").last().unwrap(), "Zoom Workplace");
        assert_eq!(labels("Music")[6..], ["Spotify", "YouTube"]);
        // Every name in a layout is a control that exists.
        assert_eq!((labels("Work").len(), labels("Browser").len(), labels("Slides").len()), (10 + 4, 8 + 1, 6));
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
