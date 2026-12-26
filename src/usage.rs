//! How much of their limits the coding agents have used, in their own words.
//!
//! Claude Code prints it for whoever asks `claude -p /usage`. That asks no model, and only Claude Code
//! itself gets to see its sign-in. Codex writes the same into the log of each conversation.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

use crate::fault::{Done, Fault, say};
use crate::host;
use crate::sessions::{Places, end_of, moment};

/// Asking Claude Code takes more than a second of work, so once in a while has to do.
const AGAIN: Duration = Duration::from_secs(5 * 60);
/// After one that went wrong, and after signing in.
const SOONER: Duration = Duration::from_secs(60);
const PATIENCE: Duration = Duration::from_secs(25);
/// What Claude Code should leave out: our question needs no tools, no servers and no log of its own.
const ASK: [&str; 8] = ["-p", "/usage", "--no-session-persistence", "--strict-mcp-config", "--setting-sources", "", "--tools", ""];

/// The number of the Claude Code we ask, which is not one of the person's sessions.
static ASKED: AtomicU32 = AtomicU32::new(0);

pub fn is_ours(pid: u32) -> bool {
    pid != 0 && ASKED.load(Ordering::Relaxed) == pid
}

#[derive(Clone, Debug, PartialEq)]
enum Claude {
    /// {name, used, resets}, the short one first.
    Limits(Vec<Value>),
    SignedOut,
    /// Not installed, or paid for in a way that has no limits.
    Nothing,
}

#[derive(Default)]
pub struct Usage {
    claude: Mutex<Option<(Instant, Duration, Claude)>>,
}

impl Usage {
    /// What phones show. Takes a while if it is time to ask Claude Code again.
    pub fn read(&self, places: &Places, folder: &Path) -> Value {
        let mut all = Vec::new();
        match self.claude(folder) {
            Claude::Limits(limits) => all.push(json!({"tool": "Claude", "limits": limits})),
            Claude::SignedOut => all.push(json!({"tool": "Claude", "signedOut": true})),
            Claude::Nothing => {}
        }
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs() as i64;
        all.extend(places.codex_logs().iter().find_map(|log| codex(&end_of(log)?, now)));
        json!({"t": "usage", "all": all})
    }

    /// Next time it is asked for sure.
    pub fn forget(&self) {
        *self.claude.lock().unwrap() = None;
    }

    fn claude(&self, folder: &Path) -> Claude {
        let mut known = self.claude.lock().unwrap();
        if let Some((at, pause, claude)) = &*known
            && at.elapsed() < *pause
        {
            return claude.clone();
        }
        let before = known.take().map(|(_, _, claude)| claude);
        let (pause, claude) = match ask(folder) {
            Ok(claude) => (if claude == Claude::SignedOut { SOONER } else { AGAIN }, claude),
            Err(_) => (SOONER, before.unwrap_or(Claude::Nothing)),
        };
        *known = Some((Instant::now(), pause, claude.clone()));
        claude
    }
}

fn ask(folder: &Path) -> std::io::Result<Claude> {
    let Some(program) = program() else { return Ok(Claude::Nothing) };
    let limits = limits(&said(&program, &ASK, folder)?);
    if !limits.is_empty() {
        return Ok(Claude::Limits(limits));
    }
    let about = said(&program, &["auth", "status"], folder)?;
    let about: Value = serde_json::from_str(about.trim()).unwrap_or_default();
    Ok(if about["loggedIn"] == false { Claude::SignedOut } else { Claude::Nothing })
}

/// Lets the person sign in on the laptop, in a window of Claude Code's own. Comes back when that closes.
pub fn sign_in(folder: &Path) -> Done {
    let Some(program) = program() else { return say("Claude Code isn't installed on the laptop.") };
    let mut command = Command::new(&program);
    clean(&mut command).args(["auth", "login"]).current_dir(folder);
    host::with_console(&mut command).status().map(|_| ()).map_err(|error| Fault::Other(error.to_string()))
}

/// Where Claude Code is. Programs with a window don't always get to know the terminal's PATH.
fn program() -> Option<PathBuf> {
    let home = std::env::home_dir().unwrap_or_default();
    let mut folders = std::env::var_os("PATH").map(|path| std::env::split_paths(&path).collect::<Vec<_>>()).unwrap_or_default();
    folders.retain(|folder| folder.is_absolute()); // never whatever lies in the folder we were started from
    let usual = [home.join(".local/bin"), "/opt/homebrew/bin".into(), "/usr/local/bin".into()];
    let name = if cfg!(windows) { "claude.exe" } else { "claude" };
    // npm puts a script in the folder, which starts the program below it.
    let inside = Path::new("node_modules/@anthropic-ai/claude-code/bin").join(name);
    folders.iter().chain(&usual).flat_map(|folder| [folder.join(name), folder.join(&inside)]).find(|path| path.is_file())
}

/// Started from one of its own sessions, we would hand on what that was told.
fn clean(command: &mut Command) -> &mut Command {
    if std::env::var_os("CLAUDECODE").is_some() {
        for (name, _) in std::env::vars_os() {
            let text = name.to_string_lossy();
            if (text.starts_with("CLAUDE") || text.starts_with("ANTHROPIC")) && text != "CLAUDE_CONFIG_DIR" {
                command.env_remove(&name);
            }
        }
    }
    command
}

fn said(program: &Path, arguments: &[&str], folder: &Path) -> std::io::Result<String> {
    let mut command = Command::new(program);
    clean(&mut command).args(arguments).current_dir(folder);
    command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    let mut child = host::without_console(&mut command).spawn()?;
    ASKED.store(child.id(), Ordering::Relaxed);
    let mut out = child.stdout.take().expect("asked for above");
    let reading = std::thread::spawn(move || {
        let mut text = Vec::new();
        let _ = out.read_to_end(&mut text);
        String::from_utf8_lossy(&text).into_owned()
    });
    let started = Instant::now();
    let ended = loop {
        match child.try_wait()? {
            Some(ended) => break ended,
            None if started.elapsed() > PATIENCE => {
                let _ = child.kill();
                break child.wait()?;
            }
            None => std::thread::sleep(Duration::from_millis(50)),
        }
    };
    ASKED.store(0, Ordering::Relaxed);
    let text = reading.join().unwrap_or_default();
    // Signed out, `auth status` says so and ends with an error.
    if ended.success() || !text.trim().is_empty() { Ok(text) } else { Err(std::io::Error::other("it said nothing")) }
}

/// From lines like "Current week (all models): 7% used · resets Dec 27, 3:30pm (Asia/Kolkata)".
fn limits(text: &str) -> Vec<Value> {
    let mut found: Vec<Value> = Vec::new();
    for line in text.lines() {
        let Some((title, rest)) = line.trim().split_once(": ") else { continue };
        let Some((used, rest)) = rest.split_once("% used") else { continue };
        let Ok(used) = used.trim().parse::<u32>() else { continue };
        let name = match title.strip_prefix("Current ") {
            Some("session") => "5 hours".to_string(),
            Some("week (all models)") => "Week".into(),
            // One for a single model matters once it is the tighter one.
            Some(week) if week.starts_with("week (") => {
                if found.iter().any(|other| other["name"] != "5 hours" && other["used"].as_u64() >= Some(used.into())) {
                    continue;
                }
                let model = week.trim_start_matches("week (").trim_end_matches(')').trim_end_matches(" only");
                format!("Week, {model}")
            }
            _ => continue,
        };
        if name.starts_with("Week,") {
            found.retain(|other| other["name"] == "5 hours");
        }
        let resets = rest.split_once("resets ").map(|(_, when)| when.split(" (").next().unwrap_or(when).trim());
        found.push(json!({"name": name, "used": used.min(100), "resets": resets}));
    }
    found
}

/// From the end of a log: what Codex was told with its latest answer.
fn codex(log: &str, now: i64) -> Option<Value> {
    log.lines().rev().filter(|line| line.contains("\"rate_limits\"")).find_map(|line| {
        let entry: Value = serde_json::from_str(line).ok()?;
        let limits = &entry["payload"]["rate_limits"];
        if limits["limit_id"].as_str().is_some_and(|id| id != "codex") {
            return None; // for a single model
        }
        let said = moment(entry["timestamp"].as_str()?)?.duration_since(UNIX_EPOCH).ok()?.as_secs() as i64;
        let window = |part: &Value| {
            let used = part["used_percent"].as_f64()?;
            let resets = part["resets_at"].as_i64().or_else(|| Some(said + part["resets_in_seconds"].as_i64()?));
            let over = resets.is_some_and(|at| at <= now);
            let minutes = part["window_minutes"].as_i64().or_else(|| Some(part["window_seconds"].as_i64()? / 60)).unwrap_or(0);
            let name = match minutes {
                0 => "Limit".to_string(),
                ..1440 => format!("{} hours", (minutes + 30) / 60),
                10_000..=10_100 => "Week".into(),
                40_000..=45_000 => "Month".into(),
                _ => format!("{} days", (minutes + 720) / 1440),
            };
            let resets = resets.filter(|_| !over).map(|at| at * 1000);
            Some(json!({"name": name, "used": if over { 0 } else { used.round() as i64 }.clamp(0, 100), "resetsAt": resets}))
        };
        let found: Vec<Value> = [&limits["primary"], &limits["secondary"]].into_iter().filter_map(window).collect();
        (!found.is_empty()).then(|| json!({"tool": "Codex", "limits": found}))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claude_code_is_understood() {
        let text = "You are currently using your subscription to power your Claude Code usage\n\n\
            Current session: 24% used · resets Dec 26, 9:30pm (Asia/Kolkata)\n\
            Current week (all models): 7% used · resets Dec 27, 3:30pm (Asia/Kolkata)\n\
            Current week (Fable): 0% used\n\nWhat's contributing to your limits usage?\nLast 24h: 90% of your usage was at >150k context\n";
        let found = limits(text);
        assert_eq!(found, [
            json!({"name": "5 hours", "used": 24, "resets": "Dec 26, 9:30pm"}),
            json!({"name": "Week", "used": 7, "resets": "Dec 27, 3:30pm"}),
        ]);
        let tighter = limits(&text.replace("(Fable): 0% used", "(Fable): 81% used · resets Dec 28, 1am (Asia/Kolkata)"));
        assert_eq!(tighter[1], json!({"name": "Week, Fable", "used": 81, "resets": "Dec 28, 1am"}));
        assert_eq!(tighter.len(), 2);
        let signed_out = "Total cost:            $0.0000\nUsage:                 0 input, 0 output, 0 cache read, 0 cache write\n";
        assert!(limits(signed_out).is_empty());
    }

    #[test]
    fn codex_logs_are_understood() {
        let line = |at: &str, limits: Value| {
            json!({"timestamp": at, "type": "event_msg", "payload": {"type": "token_count", "info": null, "rate_limits": limits}}).to_string()
        };
        let both = json!({
            "primary": {"used_percent": 41.6, "window_minutes": 300, "resets_at": 2_000}, "secondary": {"used_percent": 9.0, "window_minutes": 10080, "resets_at": 9_000},
        });
        let log = [
            line("1970-01-01T00:10:00.000Z", json!({"primary": {"used_percent": 1.0, "window_minutes": 300, "resets_at": 2_000}})),
            line("1970-01-01T00:20:00.000Z", both),
            line("1970-01-01T00:21:00.000Z", json!({"limit_id": "codex_other", "primary": {"used_percent": 99.0, "window_minutes": 300}})),
            line("1970-01-01T00:22:00.000Z", Value::Null),
        ];
        let found = codex(&log.join("\n"), 1_500).unwrap();
        assert_eq!(found["limits"][0], json!({"name": "5 hours", "used": 42, "resetsAt": 2_000_000}));
        assert_eq!(found["limits"][1], json!({"name": "Week", "used": 9, "resetsAt": 9_000_000}));
        let later = codex(&log.join("\n"), 2_500).unwrap();
        assert_eq!(later["limits"][0], json!({"name": "5 hours", "used": 0, "resetsAt": null}), "that window is over");
        let older = line("1970-01-01T00:10:00.000Z", json!({"primary": {"used_percent": 5.0, "window_minutes": 299, "resets_in_seconds": 1_400}}));
        assert_eq!(codex(&older, 700).unwrap()["limits"][0], json!({"name": "5 hours", "used": 5, "resetsAt": 2_000_000}));
        assert!(codex("{\"timestamp\":\"1970-01-01T00:10:00.000Z\"}", 0).is_none());
    }
}
