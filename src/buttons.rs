//! deck.json: the phone's buttons and the sound settings, checked so mistakes get a useful message.

use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::Path;

use serde_json::{Map, Value, json};

use crate::pc;

#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    /// play, next, previous, mute, mic, lock or call
    Do(String),
    Keys(String),
    App(String),
    Open(String),
    Text(String),
}

const KINDS: [&str; 5] = ["do", "keys", "app", "open", "text"];
const DOES: [&str; 7] = ["play", "next", "previous", "mute", "mic", "lock", "call"];

#[derive(Clone, Debug, PartialEq)]
pub struct Button {
    label: String,
    icon: Value,
    pub action: Action,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Deck {
    pub buttons: Vec<Button>,
    /// The same, as written in the file.
    pub written: Vec<Value>,
    /// Changes whenever the buttons do.
    pub version: String,
    pub call_output: String,
    pub hide_outputs: Vec<String>,
    pub hide_apps: Vec<String>,
    /// Whether to look for new versions.
    pub updates: bool,
}

impl Default for Deck {
    fn default() -> Self {
        Self {
            buttons: Vec::new(),
            written: Vec::new(),
            version: String::new(),
            call_output: "Headphones".into(),
            hide_outputs: Vec::new(),
            hide_apps: Vec::new(),
            updates: true,
        }
    }
}

impl Button {
    /// What the phone needs to draw it.
    pub fn face(&self) -> Value {
        let does = if let Action::Do(what) = &self.action { Some(what) } else { None };
        json!({"label": self.label, "icon": self.icon, "do": does, "app": matches!(self.action, Action::App(_))})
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

pub fn parse_list(list: &[Value]) -> Result<Vec<Button>, String> {
    let read = |(index, button): (usize, &Value)| {
        let label = button["label"].as_str().unwrap_or_default().to_string();
        let name = format!("Button {} (\"{label}\") in deck.json", index + 1);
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
            _ => Action::Text(text),
        };
        Ok(Button { label, icon: button["icon"].clone(), action })
    };
    list.iter().enumerate().map(read).collect()
}

/// Puts new buttons in deck.json and leaves the rest of the file as it was.
pub fn save(path: &Path, buttons: &[Value]) -> Result<(), String> {
    parse_list(buttons)?;
    let problem = |error: std::io::Error| format!("deck.json could not be saved: {error}");
    let mut file = Map::new();
    if let Ok(text) = std::fs::read_to_string(path) {
        match read_file(&text) {
            Ok(Value::Object(known)) => file = known,
            // Someone's work, even with a mistake in it.
            _ => std::fs::rename(path, path.with_file_name("deck.broken.json")).map_err(problem)?,
        }
    }
    file.insert("buttons".into(), buttons.into());
    let temporary = path.with_extension("tmp");
    std::fs::write(&temporary, lay_out(&file)).map_err(problem)?;
    std::fs::rename(&temporary, path).map_err(problem)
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
    let entries: Vec<_> = file
        .iter()
        .map(|(key, value)| match value.as_array() {
            Some(buttons) if key == "buttons" && !buttons.is_empty() => {
                format!("  {}: [\n{}\n  ]", json!(key), buttons.iter().map(on_one_line).collect::<Vec<_>>().join(",\n"))
            }
            _ => format!("  {}: {}", json!(key), format!("{value:#}").replace('\n', "\n  ")),
        })
        .collect();
    format!("{{\n{}\n}}\n", entries.join(",\n\n"))
}

fn parse(text: &str) -> Result<Deck, String> {
    let file = read_file(text)?;
    let list = file["buttons"].as_array().ok_or("deck.json needs a \"buttons\" list")?;
    let mut deck = Deck { buttons: parse_list(list)?, written: list.clone(), ..Deck::default() };
    let mut hasher = DefaultHasher::new();
    file["buttons"].to_string().hash(&mut hasher);
    deck.version = format!("{:016x}", hasher.finish());
    if let Some(updates) = file.get("updates") {
        deck.updates = updates.as_bool().ok_or("\"updates\" in deck.json can be true or false")?;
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
        assert_eq!(deck.buttons[0].face(), json!({"label": "Play", "icon": "play", "do": "play", "app": false}));
        assert_eq!(deck.buttons[1].face(), json!({"label": "", "icon": null, "do": null, "app": true}));
        assert_eq!((deck.call_output.as_str(), deck.hide_apps.len(), deck.hide_outputs.len()), ("Buds", 1, 0));
        assert_eq!(parse("{\"buttons\": []}").unwrap().call_output, "Headphones");
    }

    #[test]
    fn saving_changes_only_the_buttons() {
        let folder = std::env::temp_dir().join(format!("control_deck_buttons_{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join("deck.json");
        std::fs::write(&path, r#"{"buttons": [{"do": "play"}], "sound": {"call_output": "Buds"}, "mine": [1]}"#).unwrap();
        let new = [json!({"label": "A \"quoted\" name", "icon": "key", "keys": "a"}), json!({"app": "x\\y"})];
        save(&path, &new).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("\n    { \"label\": \"A \\\"quoted\\\" name\", \"icon\": \"key\", \"keys\": \"a\" },\n"), "{text}");
        assert_eq!(read_file(&text).unwrap()["mine"], json!([1]));
        let deck = read(&path).unwrap();
        assert_eq!((deck.written.as_slice(), deck.call_output.as_str()), (&new[..], "Buds"));
        // Nothing wrong is ever written, and saving again changes nothing.
        assert!(save(&path, &[json!({"do": "explode"})]).is_err());
        save(&path, &new).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
        // A file with a typo is put aside, not lost.
        std::fs::write(&path, "{oops").unwrap();
        save(&path, &[]).unwrap();
        assert_eq!(std::fs::read_to_string(folder.join("deck.broken.json")).unwrap(), "{oops");
        assert!(read(&path).unwrap().buttons.is_empty());
        std::fs::remove_dir_all(&folder).unwrap();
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
        let one_of = "Button 1 (\"A\") in deck.json needs exactly one of: do, keys, app, open, text";
        assert_eq!(error(r#"{"buttons": [{"label": "A"}]}"#), one_of);
        assert_eq!(error(r#"{"buttons": [{"label": "A", "do": "play", "keys": "a"}]}"#), one_of);
        assert_eq!(error(r#"{"buttons": [{"label": "A", "do": 5}]}"#), one_of);
        assert!(error(r#"{"buttons": ["A"]}"#).starts_with("Button 1"));
        assert!(error(r#"{"buttons": [{"do": "explode"}]}"#).contains("\"do\" can be play, next"));
        assert!(error(r#"{"buttons": [{"keys": "win+zz"}]}"#).contains("\"zz\" is not a key"));
        assert!(error(r#"{"buttons": [], "sound": {"hide_apps": "Steam"}}"#).starts_with("\"sound\""));
        assert!(error(r#"{"buttons": [], "sound": []}"#).starts_with("\"sound\""));
    }
}
