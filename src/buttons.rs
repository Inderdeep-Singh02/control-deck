//! deck.json: the pages with the phone's buttons and cards, and the sound settings, checked so
//! mistakes get a useful message.

use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::Path;

use serde_json::{Map, Value, json};

use crate::grid::Size;
use crate::pc;
use crate::themes::THEMES;

#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    /// play, next, previous, mute, mic, lock or call
    Do(String),
    Keys(String),
    App(String),
    Open(String),
    Text(String),
    /// Something to look at rather than press, one of CARDS.
    Card(String),
}

pub const KINDS: [&str; 6] = ["do", "keys", "app", "open", "text", "card"];
const DOES: [&str; 7] = ["play", "next", "previous", "mute", "mic", "lock", "call"];
/// (what it is called, its usual size, its smallest)
const CARDS: [(&str, Size, Size); 12] = [
    ("music", (4, 2), (2, 1)),
    ("sessions", (4, 2), (2, 1)),
    ("usage", (4, 1), (2, 1)),
    ("volume", (2, 1), (2, 1)),
    ("brightness", (2, 1), (2, 1)),
    ("clock", (2, 1), (2, 1)),
    ("processor", (2, 1), (2, 1)),
    ("memory", (2, 1), (2, 1)),
    ("graphics", (2, 1), (2, 1)),
    ("disk", (2, 1), (2, 1)),
    ("network", (2, 1), (2, 1)),
    ("space", (1, 1), (1, 1)),
];
pub const LARGEST: usize = 4;
/// What a page is called until someone names it.
pub const FIRST_PAGE: &str = "Main";

#[derive(Clone, Debug, PartialEq)]
pub struct Button {
    label: String,
    icon: Value,
    pub action: Action,
    size: Size,
}

/// A page of the phone's Deck. Its buttons are the next `many` in the deck's list.
#[derive(Clone, Debug, PartialEq)]
pub struct Page {
    pub name: String,
    /// Volume and brightness across the top.
    pub sliders: bool,
    pub many: usize,
    /// Phones turn to this page while one of these is in front.
    pub apps: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Deck {
    /// Those of all pages, one after the other.
    pub buttons: Vec<Button>,
    pub pages: Vec<Page>,
    /// The same as in the file, each made by `page`.
    pub written: Vec<Value>,
    /// Changes whenever the buttons do.
    pub version: String,
    pub call_output: String,
    pub hide_outputs: Vec<String>,
    pub hide_apps: Vec<String>,
    /// Whether to look for new versions.
    pub updates: bool,
    /// Whether coding agents ask phones too. None if the file doesn't say.
    pub answers: Option<bool>,
    /// How the phone's page looks, one of THEMES.
    pub theme: &'static str,
}

impl Default for Deck {
    fn default() -> Self {
        Self {
            buttons: Vec::new(),
            pages: Vec::new(),
            written: Vec::new(),
            version: String::new(),
            call_output: "Headphones".into(),
            hide_outputs: Vec::new(),
            hide_apps: Vec::new(),
            updates: true,
            answers: None,
            theme: THEMES[0].id,
        }
    }
}

impl Button {
    /// What the phone needs to draw it.
    pub fn face(&self) -> Value {
        let does = if let Action::Do(what) = &self.action { Some(what) } else { None };
        let card = if let Action::Card(card) = &self.action { Some(card) } else { None };
        let (wide, high) = self.size;
        json!({
            "label": self.label, "icon": self.icon, "do": does, "app": matches!(self.action, Action::App(_)),
            "card": card, "w": wide, "h": high,
        })
    }
}

/// A page as it is kept, always written the same way.
pub fn page(name: &str, sliders: bool, buttons: Vec<Value>) -> Value {
    let mut page = json!({"name": name});
    if !sliders {
        page["sliders"] = json!(false);
    }
    page["buttons"] = buttons.into();
    page
}

/// The same page, for when one of these apps is in front.
pub fn page_with(mut page: Value, apps: &[String]) -> Value {
    if let (false, Some(parts)) = (apps.is_empty(), page.as_object_mut()) {
        let place = parts.len().saturating_sub(1); // before the buttons
        parts.shift_insert(place, "apps".into(), json!(apps));
    }
    page
}

/// The usual and the smallest size of a button or card.
fn sizes(button: &Value) -> (Size, Size) {
    let card = CARDS.iter().find(|(name, ..)| button["card"].as_str() == Some(name));
    card.map_or(((1, 1), (1, 1)), |&(_, usual, smallest)| (usual, smallest))
}

/// How much room it takes. One without a readable size gets its usual one.
pub fn size(button: &Value) -> Size {
    let (usual, smallest) = sizes(button);
    let written = button["size"].as_str().and_then(|size| size.split_once('x'));
    let read = written.and_then(|(wide, high)| Some((wide.trim().parse().ok()?, high.trim().parse().ok()?)));
    let (wide, high): Size = read.unwrap_or(usual);
    (wide.clamp(smallest.0, LARGEST), high.clamp(smallest.1, LARGEST))
}

/// Only writes it down if it isn't the usual one.
pub fn set_size(button: &mut Value, (wide, high): Size) {
    let Some(parts) = button.as_object_mut() else { return };
    parts.shift_remove("size");
    button["size"] = json!(format!("{wide}x{high}"));
    let clamped = size(button);
    let usual = sizes(button).0;
    let Some(parts) = button.as_object_mut() else { return };
    if clamped == usual {
        parts.shift_remove("size");
    } else {
        parts.insert("size".into(), json!(format!("{}x{}", clamped.0, clamped.1)));
    }
}

pub fn read(path: &Path) -> Result<Deck, String> {
    parse(&std::fs::read_to_string(path).map_err(|_| "deck.json is missing")?)
}

fn read_file(text: &str) -> Result<Value, String> {
    serde_json::from_str(text.trim_start_matches('\u{feff}')).map_err(|error| {
        let reason = error.to_string();
        let reason = reason.split(" at line ").next().unwrap_or_default().to_string();
        format!("deck.json has a typo on line {}: {reason}", error.line())
    })
}

#[cfg(test)]
pub fn parse_list(list: &[Value]) -> Result<Vec<Button>, String> {
    parse_buttons(list, "in deck.json")
}

/// `place` is where the list is, for the message about a mistake.
fn parse_buttons(list: &[Value], place: &str) -> Result<Vec<Button>, String> {
    let read = |(index, button): (usize, &Value)| {
        let label = button["label"].as_str().unwrap_or_default().to_string();
        let name = format!("Button {} (\"{label}\") {place}", index + 1);
        let used: Vec<_> = KINDS.iter().filter_map(|kind| Some((*kind, button.get(kind)?.as_str()))).collect();
        let &[(kind, Some(value))] = used.as_slice() else {
            return Err(format!("{name} needs exactly one of: {}", KINDS.join(", ")));
        };
        let text = value.to_string();
        let action = match kind {
            "do" if !DOES.contains(&value) => {
                return Err(format!("{name}: \"do\" can be {}", DOES.join(", ")));
            }
            "do" => Action::Do(text),
            "keys" => {
                pc::parse_keys(value).map_err(|error| format!("{name}: {error}"))?;
                Action::Keys(text)
            }
            "app" => Action::App(text),
            "open" => Action::Open(text),
            "card" if !CARDS.iter().any(|(card, ..)| *card == value) => {
                let cards = CARDS.map(|(card, ..)| card).join(", ");
                return Err(format!("{name}: \"card\" can be {cards}"));
            }
            "card" => Action::Card(text),
            _ => Action::Text(text),
        };
        Ok(Button { label, icon: button["icon"].clone(), action, size: size(button) })
    };
    list.iter().enumerate().map(read).collect()
}

/// The pages in the file, or the one page of a file with only a list of buttons.
fn parse_pages(file: &Value) -> Result<Deck, String> {
    let mut deck = Deck::default();
    let missing = || "deck.json needs a \"buttons\" list".to_string();
    let pages = match file.get("pages") {
        Some(pages) => pages.as_array().ok_or("\"pages\" in deck.json is a list of pages")?.clone(),
        None => vec![json!({"buttons": file["buttons"].as_array().ok_or_else(missing)?})],
    };
    for (index, written) in pages.iter().enumerate() {
        let usual = if index == 0 { FIRST_PAGE.into() } else { format!("Page {}", index + 1) };
        let name = written["name"].as_str().filter(|name| !name.trim().is_empty()).unwrap_or(&usual);
        let place = if pages.len() == 1 { "in deck.json".into() } else { format!("on page \"{name}\" in deck.json") };
        let list = written["buttons"].as_array().ok_or_else(|| {
            if pages.len() == 1 { missing() } else { format!("Page \"{name}\" in deck.json needs a \"buttons\" list") }
        })?;
        let sliders = written["sliders"].as_bool().unwrap_or(true);
        let apps: Vec<String> = match written.get("apps") {
            Some(apps) => serde_json::from_value(apps.clone()).map_err(|_| format!("\"apps\" of page \"{name}\" in deck.json is a list of names"))?,
            None => Vec::new(),
        };
        deck.buttons.extend(parse_buttons(list, &place)?);
        deck.written.push(page_with(page(name, sliders, list.clone()), &apps));
        deck.pages.push(Page { name: name.into(), sliders, many: list.len(), apps });
    }
    if deck.pages.is_empty() {
        return Err("deck.json needs at least one page".into());
    }
    Ok(deck)
}

/// Changes something in deck.json and leaves the rest of the file as it was.
fn change(path: &Path, act: impl FnOnce(&mut Map<String, Value>)) -> Result<(), String> {
    let problem = |error: std::io::Error| format!("deck.json could not be saved: {error}");
    let mut file = Map::new();
    if let Ok(text) = std::fs::read_to_string(path) {
        match read_file(&text) {
            Ok(Value::Object(known)) => file = known,
            // Someone's work, even with a mistake in it.
            _ => std::fs::rename(path, path.with_file_name("deck.broken.json")).map_err(problem)?,
        }
    }
    act(&mut file);
    let temporary = path.with_extension("tmp");
    std::fs::write(&temporary, lay_out(&file)).map_err(problem)?;
    std::fs::rename(&temporary, path).map_err(problem)
}

pub fn save_theme(path: &Path, theme: &str) -> Result<(), String> {
    let known = THEMES.iter().find(|known| known.id == theme).ok_or("There is no such theme")?;
    // Changing only the looks of a file that can't be read would throw away what is in it.
    read(path)?;
    change(path, |file| {
        file.insert("theme".into(), json!(known.id));
    })
}

pub fn save(path: &Path, pages: &[Value]) -> Result<(), String> {
    parse_pages(&json!({"pages": pages}))?;
    change(path, |file| put_pages(file, pages))
}

fn put_pages(file: &mut Map<String, Value>, pages: &[Value]) {
    // One plain page stays a simple list, which is easier to change by hand.
    let (key, value) = match pages {
        [only] if *only == page(FIRST_PAGE, true, only["buttons"].as_array().cloned().unwrap_or_default()) => {
            ("buttons", only["buttons"].clone())
        }
        _ => ("pages", pages.into()),
    };
    if !file.contains_key(key) {
        // In the place of the other one.
        let is_layout = |name: &str| name == "buttons" || name == "pages";
        let place = file.keys().position(|name| is_layout(name)).unwrap_or(0);
        file.shift_insert(place, key.into(), Value::Null);
        file.retain(|name, _| name == key || !is_layout(name));
    }
    file.insert(key.into(), value);
}

/// One button per line, so the file stays easy to read and change by hand.
fn lay_out(file: &Map<String, Value>) -> String {
    let on_one_line = |button: &Value| match button.as_object() {
        Some(parts) => {
            let parts: Vec<_> = parts.iter().map(|(key, value)| format!("{}: {value}", json!(key))).collect();
            format!("    {{ {} }}", parts.join(", "))
        }
        None => format!("    {button}"),
    };
    let one_per_line = |buttons: &Vec<Value>| buttons.iter().map(on_one_line).collect::<Vec<_>>().join(",\n");
    let a_page = |page: &Value| {
        let parts = page.as_object().into_iter().flatten().map(|(key, value)| match value.as_array() {
            Some(buttons) if key == "buttons" && !buttons.is_empty() => {
                format!("\"buttons\": [\n{}\n  ]", one_per_line(buttons))
            }
            _ => format!("{}: {value}", json!(key)),
        });
        format!("  {{ {} }}", parts.collect::<Vec<_>>().join(", "))
    };
    let entries: Vec<_> = file
        .iter()
        .map(|(key, value)| match value.as_array() {
            Some(buttons) if key == "buttons" && !buttons.is_empty() => {
                format!("  {}: [\n{}\n  ]", json!(key), one_per_line(buttons))
            }
            Some(pages) if key == "pages" => {
                format!("  \"pages\": [\n{}\n  ]", pages.iter().map(a_page).collect::<Vec<_>>().join(",\n"))
            }
            _ => format!("  {}: {}", json!(key), format!("{value:#}").replace('\n', "\n  ")),
        })
        .collect();
    format!("{{\n{}\n}}\n", entries.join(",\n\n"))
}

fn parse(text: &str) -> Result<Deck, String> {
    let file = read_file(text)?;
    let mut deck = parse_pages(&file)?;
    let mut hasher = DefaultHasher::new();
    json!(deck.written).to_string().hash(&mut hasher);
    deck.version = format!("{:016x}", hasher.finish());
    if let Some(answers) = file.get("answers") {
        deck.answers = Some(answers.as_bool().ok_or("\"answers\" in deck.json can be true or false")?);
    }
    if let Some(updates) = file.get("updates") {
        deck.updates = updates.as_bool().ok_or("\"updates\" in deck.json can be true or false")?;
    }
    if let Some(theme) = file.get("theme") {
        let known = THEMES.iter().find(|known| theme.as_str() == Some(known.id));
        let names = || format!("\"theme\" in deck.json can be {}", THEMES.map(|theme| theme.id).join(", "));
        deck.theme = known.ok_or_else(names)?.id;
    }
    if let Some(sound) = file.get("sound") {
        let wrong = "\"sound\" in deck.json: call_output is a name, hide_outputs and hide_apps are lists of names";
        let sound = sound.as_object().ok_or(wrong)?;
        let names = |key: &str| -> Result<Vec<String>, String> {
            match sound.get(key) {
                None => Ok(Vec::new()),
                Some(list) => serde_json::from_value(list.clone()).map_err(|_| wrong.to_string()),
            }
        };
        if let Some(name) = sound.get("call_output") {
            deck.call_output = name.as_str().ok_or(wrong)?.to_string();
        }
        (deck.hide_outputs, deck.hide_apps) = (names("hide_outputs")?, names("hide_apps")?);
    }
    Ok(deck)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_good_file_is_read() {
        let deck = parse(
            "\u{feff}{\"buttons\": [{\"label\": \"Play\", \"icon\": \"play\", \"do\": \"play\"}, {\"app\": \"Chrome\"}],
              \"sound\": {\"call_output\": \"Buds\", \"hide_apps\": [\"Steam\"]}}",
        )
        .unwrap();
        assert_eq!(
            deck.buttons[0].face(),
            json!({"label": "Play", "icon": "play", "do": "play", "app": false, "card": null, "w": 1, "h": 1})
        );
        assert_eq!(
            deck.buttons[1].face(),
            json!({"label": "", "icon": null, "do": null, "app": true, "card": null, "w": 1, "h": 1})
        );
        assert_eq!(deck.pages, [Page { name: "Main".into(), sliders: true, many: 2, apps: vec![] }]);
        assert_eq!((deck.call_output.as_str(), deck.hide_apps.len(), deck.hide_outputs.len()), ("Buds", 1, 0));
        assert_eq!(parse("{\"buttons\": []}").unwrap().call_output, "Headphones");
    }

    #[test]
    fn saving_changes_only_the_buttons() {
        let folder = std::env::temp_dir().join(format!("sidelap_buttons_{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join("deck.json");
        std::fs::write(&path, r#"{"buttons": [{"do": "play"}], "sound": {"call_output": "Buds"}, "mine": [1]}"#).unwrap();
        let buttons = vec![json!({"label": "A \"quoted\" name", "icon": "key", "keys": "a"}), json!({"app": "x\\y"})];
        let new = [page("Main", true, buttons)];
        save(&path, &new).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("\n    { \"label\": \"A \\\"quoted\\\" name\", \"icon\": \"key\", \"keys\": \"a\" },\n"), "{text}");
        assert_eq!(read_file(&text).unwrap()["mine"], json!([1]));
        let deck = read(&path).unwrap();
        assert_eq!((deck.written.as_slice(), deck.call_output.as_str()), (&new[..], "Buds"));
        // Nothing wrong is ever written, and saving again changes nothing.
        assert!(save(&path, &[page("Main", true, vec![json!({"do": "explode"})])]).is_err() && save(&path, &[]).is_err());
        save(&path, &new).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
        // The look is one more line in the file, and the buttons stay.
        save_theme(&path, "dusk").unwrap();
        let deck = read(&path).unwrap();
        assert_eq!((deck.written.as_slice(), deck.theme), (&new[..], "dusk"));
        assert!(save_theme(&path, "pink").is_err());
        // A file with a typo is put aside, not lost.
        std::fs::write(&path, "{oops").unwrap();
        save(&path, &[page("Main", true, vec![])]).unwrap();
        assert_eq!(std::fs::read_to_string(folder.join("deck.broken.json")).unwrap(), "{oops");
        assert!(read(&path).unwrap().buttons.is_empty());
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn pages_are_kept_once_there_is_more_than_one() {
        let folder = std::env::temp_dir().join(format!("sidelap_pages_{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join("deck.json");
        std::fs::write(&path, r#"{"mine": 1, "buttons": [{"do": "play"}], "sound": {}}"#).unwrap();
        let two = [
            page("Main", true, vec![json!({"do": "play"}), json!({"card": "music", "size": "4x1"})]),
            page_with(page("Work", false, vec![json!({"label": "A", "keys": "a"})]), &["Chrome".into(), "x y".into()]),
        ];
        save(&path, &two).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(!text.contains("\n  \"buttons\"") && text.contains("\n    { \"card\": \"music\", \"size\": \"4x1\" }"), "{text}");
        let order: Vec<_> = read_file(&text).unwrap().as_object().unwrap().keys().cloned().collect();
        assert_eq!(order, ["mine", "pages", "sound"]);
        let deck = read(&path).unwrap();
        assert_eq!((deck.written.as_slice(), deck.buttons.len()), (&two[..], 3));
        let pages: Vec<_> = deck.pages.iter().map(|page| (page.name.as_str(), page.sliders, page.many)).collect();
        assert_eq!(pages, [("Main", true, 2), ("Work", false, 1)]);
        assert!(text.contains(r#""sliders": false, "apps": ["Chrome","x y"], "buttons": ["#), "{text}");
        assert!(deck.pages[0].apps.is_empty() && deck.pages[1].apps == ["Chrome", "x y"]);
        assert!(parse_pages(&json!({"pages": [{"apps": "Chrome", "buttons": []}]})).unwrap_err().contains("is a list of names"));
        // Back to one plain page, and it is a simple list again.
        save(&path, &two[..1]).unwrap();
        let file = read_file(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert!(file.get("pages").is_none() && file["buttons"].as_array().unwrap().len() == 2);
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn sizes_stay_within_reason() {
        let sized = |size: &str| json!({"card": "music", "size": size});
        assert_eq!((size(&json!({"do": "play"})), size(&json!({"card": "music"}))), ((1, 1), (4, 2)));
        assert_eq!((size(&sized("2x1")), size(&sized("1x1")), size(&sized("9x9"))), ((2, 1), (2, 1), (4, 4)));
        assert_eq!((size(&sized("big")), size(&sized("-1x2"))), ((4, 2), (4, 2)));
        let mut button = json!({"label": "A", "do": "play"});
        set_size(&mut button, (2, 2));
        assert_eq!(button, json!({"label": "A", "do": "play", "size": "2x2"}));
        set_size(&mut button, (1, 1));
        assert_eq!(button, json!({"label": "A", "do": "play"}), "the usual size needs no mention");
    }

    #[test]
    fn mistakes_are_explained() {
        let error = |text: &str| parse(text).unwrap_err();
        assert!(error("{\"buttons\": [\n{\"label\": \"A\"\n\"do\": \"play\"}]}").contains("typo on line 3"));
        assert_eq!(error("{}"), "deck.json needs a \"buttons\" list");
        assert_eq!(error("[]"), "deck.json needs a \"buttons\" list");
        assert_eq!(error(r#"{"buttons": [], "updates": "no"}"#), "\"updates\" in deck.json can be true or false");
        assert!(parse(r#"{"buttons": []}"#).unwrap().updates);
        assert!(!parse(r#"{"buttons": [], "updates": false}"#).unwrap().updates);
        assert_eq!(error(r#"{"buttons": [], "answers": 1}"#), "\"answers\" in deck.json can be true or false");
        assert_eq!(parse(r#"{"buttons": [], "answers": false}"#).unwrap().answers, Some(false));
        assert_eq!(parse(r#"{"buttons": [], "theme": "paper"}"#).unwrap().theme, "paper");
        assert!(error(r#"{"buttons": [], "theme": "pink"}"#).starts_with("\"theme\" in deck.json can be glass, midnight"));
        let one_of = "Button 1 (\"A\") in deck.json needs exactly one of: do, keys, app, open, text, card";
        assert_eq!(error(r#"{"buttons": [{"label": "A"}]}"#), one_of);
        assert_eq!(error(r#"{"buttons": [{"label": "A", "do": "play", "keys": "a"}]}"#), one_of);
        assert_eq!(error(r#"{"buttons": [{"label": "A", "do": 5}]}"#), one_of);
        assert!(error(r#"{"buttons": ["A"]}"#).starts_with("Button 1"));
        assert!(error(r#"{"buttons": [{"do": "explode"}]}"#).contains("\"do\" can be play, next"));
        assert!(error(r#"{"buttons": [{"card": "tarot"}]}"#).contains("\"card\" can be music, sessions"));
        assert_eq!(error(r#"{"pages": []}"#), "deck.json needs at least one page");
        assert_eq!(error(r#"{"pages": [{"buttons": []}, {"name": "B"}]}"#), "Page \"B\" in deck.json needs a \"buttons\" list");
        assert!(error(r#"{"pages": [{"buttons": []}, {"buttons": [{}]}]}"#).starts_with("Button 1 (\"\") on page \"Page 2\""));
        assert!(error(r#"{"buttons": [{"keys": "win+zz"}]}"#).contains("\"zz\" is not a key"));
        assert!(error(r#"{"buttons": [], "sound": {"hide_apps": "Steam"}}"#).starts_with("\"sound\""));
        assert!(error(r#"{"buttons": [], "sound": []}"#).starts_with("\"sound\""));
    }
}
