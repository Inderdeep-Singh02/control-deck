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

/// Which of these lists the app in front is on. None while that can't be said, such as while we are.
pub fn in_front(lists: &[Vec<String>]) -> Option<Option<usize>> {
    let app = NSWorkspace::sharedWorkspace().frontmostApplication()?;
    if app.processIdentifier() == std::process::id() as i32 || app.activationPolicy() != NSApplicationActivationPolicy::Regular {
        return None;
    }
    let id = match app.bundleIdentifier() {
        Some(id) => id.to_string(),
        None => app.bundleURL()?.path()?.to_string(),
    };
    Some(lists.iter().position(|ids| ids.contains(&id)))
}

/// Macs are looked at once a second, which has to do.
pub fn on_switch(_tell: impl Fn() + Send + Sync + 'static) {}

/// For one of the others, by the ID that `read` gave it.
pub fn to_front(id: &str) -> Done {
    match open().iter().find(|app| sound::offer_icon(&app.place) == id) {
        Some(app) => pc::open_app(&app.place),
        None => say("That app isn't open any more."),
    }
}

/// Whether there is such a process. Macs write its start down in a way that differs per tool, so that is not compared.
pub fn is_running(pid: u32, _started: Option<u64>) -> bool {
    // Signal 0 only asks. Being refused means it exists.
    let there = unsafe { libc::kill(pid as i32, 0) } == 0;
    there || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

/// Which of these have started one of `programs` that is still running.
pub fn still_run(pids: &[u32], programs: &[&str]) -> Vec<u32> {
    let Ok(mut system) = sysinfo::System::new() else { return Vec::new() };
    system.refresh_processes(sysinfo::ProcessesToUpdate::All, true);
    let is_one = |process: &&sysinfo::Process| process.name().to_str().is_some_and(|name| programs.contains(&name));
    let parents = system.processes().values().filter(is_one).filter_map(|process| Some(process.parent()?.as_u32()));
    parents.filter(|parent| pids.contains(parent)).collect()
}

/// Brings the app a program runs in to the front, such as its terminal.
pub fn bring_process(pid: u32) -> bool {
    let Ok(mut system) = sysinfo::System::new() else { return false };
    system.refresh_processes(sysinfo::ProcessesToUpdate::All, true);
    let mut next = Some(sysinfo::Pid::from_u32(pid));
    for _ in 0..20 {
        let Some(pid) = next else { break };
        let app = NSRunningApplication::runningApplicationWithProcessIdentifier(pid.as_u32() as i32);
        let app = app.filter(|app| app.activationPolicy() == NSApplicationActivationPolicy::Regular);
        if let Some(place) = app.and_then(|app| app.bundleURL()).and_then(|url| url.path()) {
            return pc::open_app(&place.to_string()).is_ok();
        }
        next = system.process(pid).and_then(|process| process.parent());
    }
    false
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
