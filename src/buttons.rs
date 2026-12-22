//! deck.json: the phone's buttons and the sound settings, checked so mistakes get a useful message.

use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::Path;

use serde_json::{Value, json};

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
    /// Changes whenever the buttons do.
    pub version: String,
    pub call_output: String,
    pub hide_outputs: Vec<String>,
    pub hide_apps: Vec<String>,
}

impl Default for Deck {
    fn default() -> Self {
        Self {
            buttons: Vec::new(),
            version: String::new(),
            call_output: "Headphones".into(),
            hide_outputs: Vec::new(),
            hide_apps: Vec::new(),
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

fn parse(text: &str) -> Result<Deck, String> {
    let file: Value = serde_json::from_str(text.trim_start_matches('\u{feff}')).map_err(|error| {
        let reason = error.to_string();
        let reason = reason.split(" at line ").next().unwrap_or_default().to_string();
        format!("deck.json has a typo on line {}: {reason}", error.line())
    })?;
    let list = file["buttons"].as_array().ok_or("deck.json needs a \"buttons\" list")?;
    let mut deck = Deck::default();
    for (index, button) in list.iter().enumerate() {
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
        deck.buttons.push(Button { label, icon: button["icon"].clone(), action });
    }
    let mut hasher = DefaultHasher::new();
    file["buttons"].to_string().hash(&mut hasher);
    deck.version = format!("{:016x}", hasher.finish());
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
    fn mistakes_are_explained() {
        let error = |text: &str| parse(text).unwrap_err();
        assert!(error("{\"buttons\": [\n{\"label\": \"A\"\n\"do\": \"play\"}]}").contains("typo on line 3"));
        assert_eq!(error("{}"), "deck.json needs a \"buttons\" list");
        assert_eq!(error("[]"), "deck.json needs a \"buttons\" list");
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
