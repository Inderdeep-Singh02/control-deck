//! Coding sessions on this laptop, and which of them are waiting for you.
//!
//! Only reads the notes these tools keep about themselves: Claude Code writes one small file per
//! session, and Codex a log per conversation. Nothing in them is changed, and no conversation is read.

use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

use crate::open_apps;

/// Codex says nothing about closed sessions, so they disappear after this long.
const CODEX_REMEMBERS: Duration = Duration::from_secs(3 * 60 * 60);
/// Codex writes all the time while it works. After this much silence it was stopped.
const CODEX_SILENCE: Duration = Duration::from_secs(10 * 60);
/// Enough for the last few entries of its log.
const TAIL: u64 = 256 << 10;

pub struct Places {
    pub claude: PathBuf,
    pub codex: PathBuf,
}

impl Places {
    pub fn usual() -> Self {
        let home = std::env::home_dir().unwrap_or_default();
        let or = |name: &str, usual: &str| std::env::var_os(name).map_or_else(|| home.join(usual), PathBuf::from);
        Self {
            claude: or("CLAUDE_CONFIG_DIR", ".claude").join("sessions"),
            codex: or("CODEX_HOME", ".codex").join("sessions"),
        }
    }

    /// None if this laptop has no such tools. Otherwise the ones that wait first, then those at work.
    pub fn read(&self) -> Option<Vec<Value>> {
        if !self.claude.is_dir() && !self.codex.is_dir() {
            return None;
        }
        let mut found = self.claude();
        found.extend(self.codex());
        let rank = |session: &Value| match session["status"].as_str() {
            Some("waiting") => 0,
            Some("working") => 1,
            _ => 2,
        };
        // Within each, the latest change first.
        found.sort_by_key(|session| (rank(session), -session["since"].as_i64().unwrap_or(0)));
        Some(found)
    }

    fn claude(&self) -> Vec<Value> {
        let files = fs::read_dir(&self.claude).into_iter().flatten().flatten().map(|file| file.path());
        // The folder also holds keys, which are none of our business.
        let files = files.filter(|path| path.extension().is_some_and(|kind| kind == "json"));
        files.filter_map(|path| claude_session(&serde_json::from_slice(&fs::read(path).ok()?).ok()?)).collect()
    }

    fn codex(&self) -> Vec<Value> {
        let mut found = Vec::new();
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
        for day in days {
            for path in newest(day, 40) {
                let changed = fs::metadata(&path).and_then(|file| file.modified());
                let quiet = changed.ok().and_then(|at| at.elapsed().ok()).unwrap_or_default();
                if quiet < CODEX_REMEMBERS {
                    found.extend(codex_session(&path, quiet));
                }
            }
        }
        found
    }
}

fn folder(session: &Value) -> String {
    let path = session["cwd"].as_str().unwrap_or_default();
    path.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().unwrap_or_default().to_string()
}

/// None for one that ended, and for one that was opened but never given anything to do.
fn claude_session(note: &Value) -> Option<Value> {
    let pid = note["pid"].as_u64()? as u32;
    let started = note["procStart"].as_str().and_then(|start| start.parse().ok());
    if !open_apps::is_running(pid, started) {
        return None;
    }
    let since = note["statusUpdatedAt"].as_i64().or(note["updatedAt"].as_i64()).unwrap_or(0);
    let status = match note["status"].as_str() {
        Some("waiting") => "waiting",
        Some("busy" | "shell") => "working",
        _ => "done",
    };
    let opened = note["startedAt"].as_i64().unwrap_or(0);
    if status == "done" && note["promptedAt"].is_null() && since - opened < 10_000 {
        return None;
    }
    let folder = folder(note);
    let name = note["name"].as_str().filter(|name| !name.is_empty()).unwrap_or(&folder);
    Some(json!({
        "id": pid.to_string(), "tool": "Claude Code", "name": name, "folder": folder, "status": status,
        "why": note["waitingFor"].as_str().filter(|_| status == "waiting").map(reason), "since": since,
        "window": true,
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

fn codex_session(path: &Path, quiet: Duration) -> Option<Value> {
    let mut file = File::open(path).ok()?;
    let mut first = String::new();
    BufReader::new((&mut file).take(TAIL)).read_line(&mut first).ok()?;
    let about = serde_json::from_str::<Value>(&first).ok()?["payload"].take();
    let length = file.metadata().ok()?.len();
    file.seek(SeekFrom::Start(length.saturating_sub(TAIL))).ok()?;
    let mut end = Vec::new();
    file.take(TAIL).read_to_end(&mut end).ok()?;
    let end = String::from_utf8_lossy(&end);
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
        "since": if working { 0 } else { changed.as_millis() as i64 },
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn places(name: &str) -> Places {
        let home = std::env::temp_dir().join(format!("sidelap_sessions_{}_{name}", std::process::id()));
        let _ = fs::remove_dir_all(&home);
        Places { claude: home.join("claude"), codex: home.join("codex") }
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
    fn this_laptops_own_can_be_read() {
        let began = std::time::Instant::now();
        let found = Places::usual().read();
        let count = |status: &str| found.iter().flatten().filter(|session| session["status"] == status).count();
        println!("{} waiting, {} working, {} done in {:?}", count("waiting"), count("working"), count("done"), began.elapsed());
    }
}
