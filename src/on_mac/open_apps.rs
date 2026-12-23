//! Which apps are open, and bringing one to the front.

use objc2_app_kit::{NSApplicationActivationPolicy, NSRunningApplication, NSWorkspace};
use serde_json::{Value, json};

use super::{pc, sound};
use crate::fault::{Done, say};

struct Open {
    /// The bundle ID, or its place if it has none. The same as a button's "app".
    id: String,
    place: String,
    name: String,
}

/// Apps in the Dock, in the order they were opened. Helpers and menu bar apps are left out.
fn open() -> Vec<Open> {
    let describe = |app: &NSRunningApplication| {
        if app.activationPolicy() != NSApplicationActivationPolicy::Regular || app.isTerminated() {
            return None;
        }
        let place = app.bundleURL()?.path()?.to_string();
        let id = app.bundleIdentifier().map_or_else(|| place.clone(), |id| id.to_string());
        let name = app.localizedName().map_or_else(|| pc::name_of(&place), |name| name.to_string());
        Some(Open { id, place, name })
    };
    NSWorkspace::sharedWorkspace().runningApplications().iter().filter_map(|app| describe(&app)).collect()
}

/// {"deck": the apps with a button that are open, "others": the open apps without one, the newest first}
pub fn read(on_deck: &[String]) -> Value {
    let open = open();
    let deck: Vec<_> = on_deck.iter().filter(|id| open.iter().any(|app| app.id == **id)).collect();
    // Finder is always open, so that says nothing.
    let others = open.iter().rev().filter(|app| !on_deck.contains(&app.id) && app.id != "com.apple.finder");
    let others: Vec<_> =
        others.map(|app| json!({"id": sound::offer_icon(&app.place), "name": app.name})).collect();
    json!({"deck": deck, "others": others})
}

/// For one of the others, by the ID that `read` gave it.
pub fn to_front(id: &str) -> Done {
    match open().iter().find(|app| sound::offer_icon(&app.place) == id) {
        Some(app) => pc::open_app(&app.place),
        None => say("That app isn't open any more."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_apps_can_be_read() {
        let open = pc::tidily(|| read(&["com.apple.finder".into()]));
        println!("{open}");
        assert!(open["others"].is_array() && to_front("nothing like it").is_err());
    }
}
