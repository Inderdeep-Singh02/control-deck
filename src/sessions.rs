//! Coding sessions on this laptop, and which of them are waiting for you.
//!
//! Only reads the notes these tools keep about themselves: Claude Code writes one small file per
//! session, and Codex a log per conversation. Nothing in them is changed. The one thing read from a
//! conversation is what Claude said last, when someone opens that session on their phone.

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

use crate::answers::Agent;
use crate::{open_apps, replies, usage};

/// Codex says nothing about closed sessions, so they disappear after this long.
const CODEX_REMEMBERS: Duration = Duration::from_secs(3 * 60 * 60);
/// Codex writes all the time while it works. After this much silence it was stopped.
const CODEX_SILENCE: Duration = Duration::from_secs(10 * 60);
/// What Claude Code runs its commands with. One that is still there after its turn is work in the background.
const SHELLS: [&str; 4] = ["bash", "zsh", "pwsh", "powershell"];
/// How long to go by that. Listing everything that runs is the most work here by far.
const LOOK_AGAIN: Duration = Duration::from_secs(6);
/// Enough for the last few entries of its log.
const TAIL: u64 = 256 << 10;
/// Enough for the last turn, even with a picture in it.
const LAST_TURN: u64 = 3 << 20;
/// What a phone gets to read of what was said last.
const LONGEST: usize = 12_000;
/// How the Claude app ends a turn with a question and buttons that answer it.
const CLOSING: &str = "mcp__ccd_turn__wrap_up";

/// How a message gets to a session.
#[derive(Clone, Debug, PartialEq)]
pub enum Way {
    /// It is open in the Claude app, which calls it this.
    App(String),
    /// It has a terminal, and this number.
    Terminal(u32),
}

pub struct Places {
    pub claude: PathBuf,
    pub codex: PathBuf,
    /// When was looked for running commands, of which sessions, and which had one.
    looked: Mutex<Option<(Instant, Vec<u32>, Vec<u32>)>>,
    /// {log: how long it was, and when its last entry is from}
    entries: Mutex<HashMap<PathBuf, (u64, Option<SystemTime>)>>,
}

impl Places {
    pub fn usual() -> Self {
        let home = std::env::home_dir().unwrap_or_default();
        let or = |name: &str, usual: &str| std::env::var_os(name).map_or_else(|| home.join(usual), PathBuf::from);
        Self {
            claude: or("CLAUDE_CONFIG_DIR", ".claude").join("sessions"),
            codex: or("CODEX_HOME", ".codex").join("sessions"),
            looked: Mutex::default(),
            entries: Mutex::default(),
        }
    }

    /// None if this laptop has no such tools. Otherwise the ones that wait first, then those at work.
    pub fn read(&self) -> Option<Vec<Value>> {
        if !self.claude.is_dir() && !self.codex.is_dir() {
            return None;
        }
        let mut found = self.claude();
        found.extend(self.codex());
        let done = found.iter().filter(|session| session["status"] == "done");
        let done: Vec<u32> = done.filter_map(|session| session["id"].as_str()?.parse().ok()).collect();
        look_closer(&mut found, &self.busy(done));
        let rank = |session: &Value| match session["status"].as_str() {
            Some("waiting") => 0,
            Some("working") => 1,
            Some("background") => 2,
            _ => 3,
        };
        // Within each, the latest change first.
        found.sort_by_key(|session| (rank(session), -session["since"].as_i64().unwrap_or(0)));
        Some(found)
    }

    /// The note of the session with this number, if that is still running.
    fn note_of(&self, pid: u32) -> Option<Value> {
        let note: Value = serde_json::from_slice(&fs::read(self.claude.join(format!("{pid}.json"))).ok()?).ok()?;
        claude_session(&note).map(|_| note)
    }

    /// The address that shows this session in the app it runs in. Those in a terminal have none.
    pub fn link(&self, pid: u32) -> Option<String> {
        Some(format!("claude://code/continue?session={}", host_id(&self.note_of(pid)?)?))
    }

    pub fn is_there(&self, pid: u32) -> bool {
        self.note_of(pid).is_some()
    }

    pub fn way(&self, pid: u32) -> Option<Way> {
        way(&self.note_of(pid)?)
    }

    /// Whether it is the person's turn. In front of a question, whatever is typed could answer it.
    pub fn is_free(&self, pid: u32) -> bool {
        self.note_of(pid).is_some_and(|note| status(&note) == "done")
    }

    /// When it was last given something to do.
    pub fn prompted(&self, pid: u32) -> Option<i64> {
        self.note_of(pid)?["promptedAt"].as_i64()
    }

    /// What Claude said last, and what it asked with that.
    pub fn last_words(&self, pid: u32) -> Option<Value> {
        let note = self.note_of(pid)?;
        let id = note["sessionId"].as_str().filter(|id| is_plain(id))?;
        let folders = fs::read_dir(self.claude.parent()?.join("projects")).ok()?.flatten();
        let mut log = folders.map(|folder| folder.path().join(format!("{id}.jsonl"))).find_map(|path| File::open(path).ok())?;
        let length = log.metadata().ok()?.len();
        log.seek(SeekFrom::Start(length.saturating_sub(LAST_TURN))).ok()?;
        let mut end = Vec::new();
        log.take(LAST_TURN).read_to_end(&mut end).ok()?;
        Some(last_words(&String::from_utf8_lossy(&end)))
    }

    /// The note of the session that calls itself this.
    fn note(&self, session: &str) -> Option<Value> {
        self.notes().find(|note| note["sessionId"] == session)
    }

    /// What a session is called and where it works, for a question it asks. None for the helpers nobody sits at.
    pub fn who_asks(&self, agent: Agent, session: &str, folder_path: &str) -> Option<Value> {
        if agent == Agent::Codex {
            let folder = folder(&json!({"cwd": folder_path}));
            return Some(json!({"session": session, "name": folder, "folder": folder}));
        }
        let note = self.note(session).unwrap_or_else(|| json!({"cwd": folder_path}));
        if is_helper(&note) {
            return None;
        }
        let folder = folder(&note);
        let name = note["name"].as_str().filter(|name| !name.is_empty()).unwrap_or(&folder);
        Some(json!({"session": note["pid"].as_u64().map(|pid| pid.to_string()), "name": name, "folder": folder}))
    }

    /// Whether a session also shows its question on the laptop.
    pub fn is_waiting(&self, session: &str) -> bool {
        self.note(session).is_some_and(|note| note["status"] == "waiting")
    }

    /// Those that still run something. Looks right away when another session ends its turn.
    fn busy(&self, done: Vec<u32>) -> Vec<u32> {
        if done.is_empty() {
            return done;
        }
        let mut looked = self.looked.lock().unwrap();
        match &*looked {
            Some((at, before, busy)) if *before == done && at.elapsed() < LOOK_AGAIN => busy.clone(),
            _ => {
                let busy = open_apps::still_run(&done, &SHELLS);
                *looked = Some((Instant::now(), done, busy.clone()));
                busy
            }
        }
    }

    fn notes(&self) -> impl Iterator<Item = Value> {
        let files = fs::read_dir(&self.claude).into_iter().flatten().flatten().map(|file| file.path());
        // The folder also holds keys, which are none of our business.
        let files = files.filter(|path| path.extension().is_some_and(|kind| kind == "json"));
        files.filter_map(|path| serde_json::from_slice(&fs::read(path).ok()?).ok())
    }

    fn claude(&self) -> Vec<Value> {
        self.notes().filter_map(|note| claude_session(&note)).collect()
    }

    /// Those of the last few days, the newest first.
    pub fn codex_logs(&self) -> Vec<PathBuf> {
        // One folder per day, inside the month's, inside the year's.
        let newest = |folder: PathBuf, many: usize| -> Vec<PathBuf> {
            let mut inside: Vec<_> = fs::read_dir(folder).into_iter().flatten().flatten().map(|entry| entry.path()).collect();
            inside.sort();
            inside.into_iter().rev().take(many).collect()
        };
        let mut days = Vec::new();
        for year in newest(self.codex.clone(), 2) {
            for month in newest(year, 2) {
                days.extend(newest(month, 2));
            }
        }
        days.into_iter().flat_map(|day| newest(day, 40)).collect()
    }

    fn codex(&self) -> Vec<Value> {
        let mut found = Vec::new();
        let mut entries = self.entries.lock().unwrap();
        let known = std::mem::take(&mut *entries);
        for path in self.codex_logs() {
            let Ok(file) = fs::metadata(&path) else { continue };
            // While Codex has the file open, Windows can leave the date on it as it was.
            let entry = match known.get(&path) {
                Some((length, at)) if *length == file.len() => *at,
                _ => last_entry(&path),
            };
            entries.insert(path.clone(), (file.len(), entry));
            let changed = file.modified().ok().max(entry);
            let quiet = changed.and_then(|at| at.elapsed().ok()).unwrap_or_default();
            if quiet < CODEX_REMEMBERS {
                found.extend(codex_session(&path, quiet));
            }
        }
        found
    }
}

/// A session that ended its turn may not be done: it can have left something running, or wait for
/// another one in the same project. `busy` has the numbers of those that run something.
fn look_closer(sessions: &mut [Value], busy: &[u32]) {
    let done = |session: &Value| session["status"] == "done";
    for session in sessions.iter_mut().filter(|session| done(session)) {
        if session["id"].as_str().and_then(|id| id.parse().ok()).is_some_and(|pid| busy.contains(&pid)) {
            session["status"] = json!("background");
        }
    }
    let at_work = sessions.iter().filter(|session| !done(session) && session["status"] != "waiting");
    let places: Vec<Value> = at_work.map(|session| session["place"].clone()).collect();
    for session in sessions {
        let place = session.as_object_mut().and_then(|parts| parts.shift_remove("place"));
        if done(session) && place.is_some_and(|place| place != "" && places.contains(&place)) {
            session["others"] = json!(true);
        }
    }
}

/// The project a session is in, the same however it was written down.
fn place(session: &Value) -> String {
    let path = session["cwd"].as_str().unwrap_or_default().replace('\\', "/");
    let path = path.trim_end_matches('/');
    if cfg!(windows) { path.to_lowercase() } else { path.into() }
}

fn folder(session: &Value) -> String {
    let path = session["cwd"].as_str().unwrap_or_default();
    path.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().unwrap_or_default().to_string()
}

/// One that takes notes on the real sessions, over and over.
fn is_helper(note: &Value) -> bool {
    place(note).contains("/.claude-mem/")
}

fn is_plain(id: &str) -> bool {
    (1..=64).contains(&id.len()) && id.bytes().all(|letter| letter.is_ascii_alphanumeric() || letter == b'-')
}

/// What the Claude app calls a session that is open in it.
fn host_id(note: &Value) -> Option<&str> {
    note["hostSessionId"].as_str().filter(|id| id.strip_prefix("local_").is_some_and(is_plain))
}

fn way(note: &Value) -> Option<Way> {
    if let Some(id) = host_id(note) {
        return Some(Way::App(id.into()));
    }
    let in_terminal = note["entrypoint"] == "cli" && note["kind"] == "interactive";
    Some(Way::Terminal(note["pid"].as_u64()? as u32)).filter(|_| in_terminal)
}

/// From the end of a conversation's log: what was said after the last thing Claude did, back to the
/// message it answers.
fn last_words(log: &str) -> Value {
    let (mut said, mut closing, mut complete) = (Vec::<String>::new(), None, false);
    for entry in log.lines().rev().filter_map(|line| serde_json::from_str::<Value>(line).ok()) {
        if entry["isSidechain"] == true || entry["isMeta"] == true {
            continue;
        }
        let content = &entry["message"]["content"];
        let parts = content.as_array().map(Vec::as_slice).unwrap_or_default();
        match entry["type"].as_str() {
            Some("user") if parts.iter().any(|part| part["type"] == "tool_result") => complete |= !said.is_empty(),
            Some("user") => break,
            Some("assistant") => {
                for part in parts.iter().rev() {
                    match part["type"].as_str() {
                        Some("text") if !complete => said.extend(part["text"].as_str().map(str::trim).filter(|text| !text.is_empty()).map(String::from)),
                        Some("tool_use") => {
                            complete |= !said.is_empty();
                            if part["name"] == CLOSING && closing.is_none() {
                                closing = Some(part["input"].clone());
                            }
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    said.reverse();
    let text = said.join("\n\n");
    let closing = closing.unwrap_or_default();
    // Buttons that do something in the app itself have no words to send.
    let buttons = closing["actions"].as_array().into_iter().flatten().filter(|button| button["action"].is_null());
    let buttons: Vec<&str> = buttons.filter_map(|button| button["label"].as_str()).collect();
    let short: String = text.chars().take(LONGEST).collect();
    json!({
        "text": short, "more": short.len() < text.len(),
        "recap": closing["recap"].as_str(), "ask": closing["ask"].as_str(), "buttons": buttons,
    })
}

fn status(note: &Value) -> &'static str {
    match note["status"].as_str() {
        Some("waiting") => "waiting",
        Some("busy" | "shell") => "working",
        _ => "done",
    }
}

/// None for one that ended, and for one that was opened but never given anything to do.
fn claude_session(note: &Value) -> Option<Value> {
    if is_helper(note) {
        return None;
    }
    let pid = note["pid"].as_u64()? as u32;
    if usage::is_ours(pid) {
        return None;
    }
    let started = note["procStart"].as_str().and_then(|start| start.parse().ok());
    if !open_apps::is_running(pid, started) {
        return None;
    }
    let since = note["statusUpdatedAt"].as_i64().or(note["updatedAt"].as_i64()).unwrap_or(0);
    let status = status(note);
    let opened = note["startedAt"].as_i64().unwrap_or(0);
    if status == "done" && note["promptedAt"].is_null() && since - opened < 10_000 {
        return None;
    }
    let folder = folder(note);
    let name = note["name"].as_str().filter(|name| !name.is_empty()).unwrap_or(&folder);
    Some(json!({
        "id": pid.to_string(), "tool": "Claude Code", "name": name, "folder": folder, "status": status,
        "why": note["waitingFor"].as_str().filter(|_| status == "waiting").map(reason), "since": since,
        "window": true, "reply": replies::WORKS && way(note).is_some(), "place": place(note),
    }))
}

/// What it waits for, in the words of someone who is asked for it.
fn reason(waiting_for: &str) -> &'static str {
    let text = waiting_for.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|word| text.contains(word));
    if has(&["permission", "approv"]) {
        "Needs your permission"
    } else if has(&["question", "input", "dialog", "answer"]) {
        "Has a question"
    } else {
        "Waiting for you"
    }
}

/// The last few entries of a log. The first of them may be cut.
pub fn end_of(path: &Path) -> Option<String> {
    let mut file = File::open(path).ok()?;
    let length = file.metadata().ok()?.len();
    file.seek(SeekFrom::Start(length.saturating_sub(TAIL))).ok()?;
    let mut end = Vec::new();
    file.take(TAIL).read_to_end(&mut end).ok()?;
    Some(String::from_utf8_lossy(&end).into_owned())
}

/// When the last entry of a log was written, as it says itself.
fn last_entry(path: &Path) -> Option<SystemTime> {
    let start = "{\"timestamp\":\"";
    end_of(path)?.lines().rev().find_map(|line| moment(line.strip_prefix(start)?.split('"').next()?))
}

/// "2026-12-25T18:45:31.123Z" as a moment.
pub fn moment(text: &str) -> Option<SystemTime> {
    let (day, time) = text.strip_suffix('Z')?.split_once('T')?;
    let numbers = |text: &str, between| text.split(between).map(|part| part.parse().ok()).collect::<Option<Vec<u64>>>();
    let [year, month @ 1..=12, day @ 1..=31] = numbers(day, '-')?[..] else { return None };
    let [hour, minute, second] = numbers(time.split('.').next()?, ':')?[..] else { return None };
    // Counted from March, so that a leap day is the last of its year.
    let (year, month) = if month > 2 { (year, month - 3) } else { (year.checked_sub(1)?, month + 9) };
    let days = (365 * year + year / 4 - year / 100 + year / 400 + (153 * month + 2) / 5 + day - 1).checked_sub(719_468)?;
    UNIX_EPOCH.checked_add(Duration::from_secs(((days * 24 + hour) * 60 + minute) * 60 + second))
}

fn codex_session(path: &Path, quiet: Duration) -> Option<Value> {
    let mut first = String::new();
    BufReader::new(File::open(path).ok()?.take(TAIL)).read_line(&mut first).ok()?;
    let about = serde_json::from_str::<Value>(&first).ok()?["payload"].take();
    let end = end_of(path)?;
    // The last time it began or finished something. Nothing else in the log is looked at.
    let turn = end.lines().rev().filter(|line| line.contains("\"event_msg\"")).find_map(|line| {
        match serde_json::from_str::<Value>(line).ok()?["payload"]["type"].as_str()? {
            "task_started" | "turn_started" => Some(true),
            "task_complete" | "turn_complete" | "turn_aborted" => Some(false),
            _ => None,
        }
    });
    let working = turn? && quiet < CODEX_SILENCE;
    let changed = SystemTime::now().checked_sub(quiet)?.duration_since(UNIX_EPOCH).ok()?;
    let folder = folder(&about);
    Some(json!({
        "id": about["id"].as_str()?, "tool": "Codex", "name": folder, "folder": folder,
        // While it works its log changes all the time, which would be news every second.
        "status": if working { "working" } else { "done" }, "why": null,
        "since": if working { 0 } else { changed.as_millis() as i64 }, "place": place(&about),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn places(name: &str) -> Places {
        let home = std::env::temp_dir().join(format!("sidelap_sessions_{}_{name}", std::process::id()));
        let _ = fs::remove_dir_all(&home);
        Places { claude: home.join("claude"), codex: home.join("codex"), looked: Mutex::default(), entries: Mutex::default() }
    }

    fn done(places: Places) {
        fs::remove_dir_all(places.claude.parent().unwrap()).unwrap();
    }

    #[test]
    fn claude_sessions_that_wait_come_first() {
        let places = places("claude");
        assert!(places.read().is_none(), "nothing to show on a laptop without these tools");
        fs::create_dir_all(&places.claude).unwrap();
        let me = std::process::id();
        let write = |file: &str, note: Value| fs::write(places.claude.join(file), note.to_string()).unwrap();
        let note = |name: &str, status: &str, at: i64| {
            json!({"pid": me, "name": name, "cwd": "C:\\code\\shop", "status": status, "startedAt": 1, "statusUpdatedAt": at, "promptedAt": 5})
        };
        write("1.json", note("Old and done", "idle", 50_000));
        write("2.json", note("Busy", "busy", 60_000));
        let mut helper = note("Taking notes", "busy", 70_000);
        helper["cwd"] = json!("C:\\Users\\me\\.claude-mem\\observer-sessions\\1");
        write("4.json", helper);
        let mut waits = note("Fix the basket", "waiting", 40_000);
        waits["waitingFor"] = json!("permission prompt");
        write("3.json", waits);
        write("4.json", note("Just done", "idle", 90_000));
        // Opened and never used, ended long ago, and things that are no session at all.
        write("5.json", json!({"pid": me, "status": "idle", "startedAt": 70_000, "statusUpdatedAt": 70_200}));
        write("6.json", json!({"pid": 0xFFFF_FFF0u32, "status": "busy", "name": "Gone"}));
        fs::write(places.claude.join("7.json"), "{half").unwrap();
        fs::write(places.claude.join("8.key"), note("A key", "busy", 1).to_string()).unwrap();
        let found = places.read().unwrap();
        let names: Vec<_> = found.iter().map(|session| session["name"].as_str().unwrap()).collect();
        assert_eq!(names, ["Fix the basket", "Busy", "Just done", "Old and done"]);
        assert_eq!((&found[0]["why"], &found[0]["folder"]), (&json!("Needs your permission"), &json!("shop")));
        assert_eq!((&found[1]["status"], &found[1]["why"]), (&json!("working"), &Value::Null));
        done(places);
    }

    #[test]
    fn a_reply_finds_its_way() {
        let id = "local_0a-1";
        assert_eq!(way(&json!({"pid": 7, "entrypoint": "claude-desktop", "hostSessionId": id})), Some(Way::App(id.into())));
        assert_eq!(way(&json!({"pid": 7, "entrypoint": "cli", "kind": "interactive"})), Some(Way::Terminal(7)));
        // One in an editor's side bar, one that runs by itself, and an address that is none.
        assert_eq!(way(&json!({"pid": 7, "entrypoint": "claude-vscode", "kind": "interactive"})), None);
        assert_eq!(way(&json!({"pid": 7, "entrypoint": "cli", "kind": "bg"})), None);
        assert_eq!(way(&json!({"pid": 7, "entrypoint": "claude-desktop", "hostSessionId": "local_1&x=2"})), None);
        let places = places("free");
        fs::create_dir_all(&places.claude).unwrap();
        let me = std::process::id();
        for (status, free) in [("idle", true), ("busy", false), ("waiting", false), ("shell", false)] {
            fs::write(places.claude.join(format!("{me}.json")), json!({"pid": me, "status": status, "promptedAt": 5}).to_string()).unwrap();
            assert_eq!(places.is_free(me), free, "{status}");
        }
        assert_eq!((places.prompted(me), places.is_free(me + 1)), (Some(5), false));
        assert_eq!((places.is_there(me), places.is_there(me + 1)), (true, false));
        done(places);
    }

    #[test]
    fn what_was_said_last() {
        let line = |who: &str, content: Value| json!({"type": who, "message": {"content": content}}).to_string();
        let text = |text: &str| json!([{"type": "text", "text": text}]);
        let result = || line("user", json!([{"type": "tool_result", "content": "ok"}]));
        let closing = json!([{"type": "tool_use", "name": CLOSING, "input": {
            "recap": "Done.", "ask": "Publish it?", "actions": [{"label": "Publish"}, {"action": "commit"}, {"label": "Not now"}]}}]);
        let earlier = [line("user", json!("Do it")), line("assistant", closing.clone()), line("assistant", text("An old answer"))];
        let log = [&earlier[..], &[
            line("user", json!("And now this")), line("assistant", text("On it")), line("assistant", closing), result(),
            line("assistant", json!([{"type": "thinking", "thinking": "hm"}])), line("assistant", text(" It works. ")), line("assistant", text("Try it")),
            json!({"type": "assistant", "isSidechain": true, "message": {"content": text("A helper")}}).to_string(), json!({"type": "summary"}).to_string(),
        ]].concat().join("\n");
        assert_eq!(last_words(&log), json!({"text": "It works.\n\nTry it", "more": false, "recap": "Done.", "ask": "Publish it?", "buttons": ["Publish", "Not now"]}));
        // The question belongs to the turn it was asked in.
        let log = format!("half a line}}\n{log}\n{}\n{}", line("user", json!("Publish")), line("assistant", text("It's out")));
        assert_eq!(last_words(&log), json!({"text": "It's out", "more": false, "recap": null, "ask": null, "buttons": []}));
        assert_eq!(last_words(""), json!({"text": "", "more": false, "recap": null, "ask": null, "buttons": []}));
        assert_eq!(last_words(&line("assistant", text(&"é".repeat(LONGEST + 1))))["more"], true);
    }

    #[test]
    fn codex_is_at_work_between_start_and_end() {
        let places = places("codex");
        let day = places.codex.join("2026").join("12").join("25");
        fs::create_dir_all(&day).unwrap();
        let log = |id: &str, events: &[&str]| {
            let mut text = json!({"type": "session_meta", "payload": {"id": id, "cwd": "/home/me/site/"}}).to_string() + "\n";
            for event in events {
                text += &(json!({"type": "event_msg", "payload": {"type": event}}).to_string() + "\n");
            }
            fs::write(day.join(format!("rollout-{id}.jsonl")), text).unwrap();
        };
        log("a", &["task_started", "agent_message", "task_complete"]);
        log("b", &["task_started", "task_complete", "task_started", "token_count"]);
        log("c", &[]);
        let found = places.read().unwrap();
        let states: Vec<_> = found.iter().map(|one| (one["id"].as_str().unwrap(), one["status"].as_str().unwrap())).collect();
        assert_eq!(states, [("b", "working"), ("a", "done")]);
        assert_eq!(found[0]["name"], "site");
        done(places);
    }

    #[test]
    fn codex_is_at_work_even_if_its_file_looks_old() {
        assert_eq!(moment("1970-01-02T00:00:01.5Z"), Some(UNIX_EPOCH + Duration::from_secs(86_401)));
        assert_eq!(moment("2024-02-29T12:30:00Z"), Some(UNIX_EPOCH + Duration::from_secs(1_709_209_800)));
        assert_eq!(moment("2026-12-25T18:45:31.123Z"), Some(UNIX_EPOCH + Duration::from_secs(1_798_224_331)));
        for wrong in ["", "Z", "yesterday", "2026-13-01T00:00:00Z", "2026-12-25", "2026-12-25T18:45Z", "0000-01-01T00:00:00Z"] {
            assert_eq!(moment(wrong), None, "{wrong}");
        }

        let places = places("late");
        let day = places.codex.join("2026").join("12").join("25");
        fs::create_dir_all(&day).unwrap();
        // Entries as Codex writes them, with the time first.
        let log = |id: &str, at: &str| {
            let entry = |kind: &str, about: Value| format!("{{\"timestamp\":\"{at}\",\"type\":\"{kind}\",\"payload\":{about}}}\n");
            let text = entry("session_meta", json!({"id": id, "cwd": "/home/me/site"})) + &entry("event_msg", json!({"type": "task_started"}));
            let path = day.join(format!("rollout-{id}.jsonl"));
            fs::write(&path, text).unwrap();
            let old = SystemTime::now() - Duration::from_secs(5 * 60 * 60);
            File::options().write(true).open(path).unwrap().set_modified(old).unwrap();
        };
        log("busy", "2999-01-01T00:00:00.000Z"); // surely not in the past
        log("old", "2025-01-01T00:00:00.000Z");
        for _ in 0..2 {
            let found = places.read().unwrap();
            assert_eq!(found.len(), 1);
            assert_eq!((&found[0]["id"], &found[0]["status"]), (&json!("busy"), &json!("working")));
        }
        done(places);
    }

    #[test]
    fn sessions_in_the_app_can_be_opened() {
        let places = places("links");
        fs::create_dir_all(&places.claude).unwrap();
        let me = std::process::id();
        let link = |host: Value| {
            let note = json!({"pid": me, "status": "idle", "startedAt": 1, "statusUpdatedAt": 60_000, "promptedAt": 5, "hostSessionId": host});
            fs::write(places.claude.join(format!("{me}.json")), note.to_string()).unwrap();
            places.link(me)
        };
        assert_eq!(link(json!("local_1a-2B")).unwrap(), "claude://code/continue?session=local_1a-2B");
        for other in [json!(null), json!("local_"), json!("cloud_1"), json!("local_1&prompt=x"), json!("local_../new")] {
            assert_eq!(link(other), None);
        }
        assert_eq!(places.link(0), None);
        done(places);
    }

    #[test]
    fn a_turn_that_ended_is_not_always_done() {
        let one = |id: &str, status: &str, place: &str| json!({"id": id, "status": status, "place": place});
        let mut all = [
            one("1", "done", "c:/glass"), one("2", "working", "c:/glass"), one("3", "done", "c:/shop"),
            one("4", "done", "c:/site"), one("5", "waiting", "c:/shop"), one("6", "done", "c:/site"),
        ];
        look_closer(&mut all, &[4]);
        let states = all.each_ref().map(|session| (session["status"].as_str().unwrap(), session["others"] == true));
        let expected = [("done", true), ("working", false), ("done", false), ("background", false), ("waiting", false), ("done", true)];
        assert_eq!(states, expected);
        assert!(all.iter().all(|session| session.get("place").is_none()), "phones don't need to know where it is");
    }

    #[test]
    fn programs_a_session_left_running_are_found() {
        // Something that waits like a shell, but that no other test starts at the same time.
        let (program, name) = if cfg!(windows) { ("sort", "sort") } else { ("/bin/sh", "sh") };
        let me = std::process::id();
        let mut shell = std::process::Command::new(program);
        let mut shell = shell.stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::null()).spawn().unwrap();
        std::thread::sleep(Duration::from_millis(100));
        assert!(open_apps::still_run(&[me], &[name]).contains(&me));
        assert!(open_apps::still_run(&[me], &["no such program"]).is_empty());
        drop(shell.stdin.take());
        shell.wait().unwrap();
        assert!(!open_apps::still_run(&[me], &[name]).contains(&me));
    }

    #[test]
    fn this_laptops_own_can_be_read() {
        let began = std::time::Instant::now();
        let found = Places::usual().read();
        let count = |status: &str| found.iter().flatten().filter(|session| session["status"] == status).count();
        println!("{} waiting, {} working, {} done in {:?}", count("waiting"), count("working"), count("done"), began.elapsed());
    }
}
