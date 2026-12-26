//! Answering coding agents from the phone.
//!
//! When Claude Code or Codex wants a permission, it can also ask an address on this laptop: a
//! "PermissionRequest" hook in its settings. Claude Code shows the same question on the laptop meanwhile,
//! and whoever answers first is heard. Codex shows its own only after ours, so there a phone has a minute.
//! With Sidelap closed nobody picks up, and all is as it was.
//!
//! Others have no hook for this. Cursor's and Copilot's run before every command, also where nobody would be asked.

use std::fs;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, SystemTime};

use serde_json::{Value, json};

use crate::host;

const EVENT: &str = "PermissionRequest";
/// How long Claude Code waits for a phone, in seconds. The laptop can answer all that time.
const PATIENCE: u64 = 12 * 60 * 60;
/// How long we keep a question of Codex. Whoever sits at the laptop has to wait for that.
pub const CODEX_WAITS: Duration = Duration::from_secs(60);
/// Anything longer can't be read on a phone, and nobody should say yes to what they can't read.
const LONGEST: usize = 40_000;

const NO: &str = "The person said no on their phone. Don't try to do it another way. Ask them how to go on.";
const NOT_YET: &str = "The person wants to keep planning. Ask them what to change.";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Agent {
    Claude,
    Codex,
}

impl Agent {
    pub fn name(self) -> &'static str {
        if self == Self::Claude { "Claude Code" } else { "Codex" }
    }

    /// Where it finds us. It only exists on the laptop itself.
    pub fn path(self) -> &'static str {
        if self == Self::Claude { "/claude" } else { "/codex" }
    }
}

// ---------------------------------------------------------- the agents' settings

/// All agents on this laptop that can ask us.
pub struct Agents(Vec<Settings>);

impl Agents {
    pub fn usual(port: u16) -> Self {
        let home = std::env::home_dir().unwrap_or_default();
        let file = |variable: &str, folder: &str, name: &str| {
            std::env::var_os(variable).map_or_else(|| home.join(folder), PathBuf::from).join(name)
        };
        Self(vec![
            Settings::new(Agent::Claude, file("CLAUDE_CONFIG_DIR", ".claude", "settings.json"), port),
            Settings::new(Agent::Codex, file("CODEX_HOME", ".codex", "hooks.json"), port),
        ])
    }

    /// None if this laptop has no such agent.
    pub fn is_on(&self) -> Option<bool> {
        self.0.iter().filter_map(Settings::standing).map(|standing| standing != Standing::Out).reduce(|one, other| one || other)
    }

    /// Whether that changed anything. One that can't be changed doesn't keep the others from it.
    pub fn set(&self, on: bool) -> Result<bool, String> {
        let wanted = if on { Standing::In } else { Standing::Out };
        let others = self.0.iter().filter(|agent| agent.standing().is_some_and(|standing| standing != wanted));
        let done: Vec<_> = others.map(|agent| agent.set(on)).collect();
        let changed = done.iter().any(Result::is_ok);
        let problems: Vec<String> = done.into_iter().filter_map(Result::err).collect();
        if problems.is_empty() { Ok(changed) } else { Err(problems.join(" ")) }
    }
}

/// How an agent's settings stand to us.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Standing {
    In,
    /// With a command that we no longer use.
    Outdated,
    Out,
}

struct Settings {
    agent: Agent,
    file: PathBuf,
    address: String,
    /// When the file was last changed, and what was in it.
    seen: Mutex<Option<(Option<SystemTime>, Standing)>>,
}

impl Settings {
    fn new(agent: Agent, file: PathBuf, port: u16) -> Self {
        Self { agent, file, address: format!("http://127.0.0.1:{port}{}", agent.path()), seen: Mutex::default() }
    }

    /// What it has to know to ask us.
    fn hook(&self) -> Value {
        if self.agent == Agent::Claude {
            return json!({"type": "http", "url": self.address, "timeout": PATIENCE});
        }
        // Codex can only start programs, in whichever shell the person uses. If we are closed, that is no failure.
        let ask = format!("-q -s --noproxy 127.0.0.1 -H Content-Type:application/json --data-binary @- {}", self.address);
        // With the whole path. By name alone, Windows first looks in the project's folder, where anything can be.
        let command = match host::system_folder() {
            Some(folder) => {
                let folder = folder.replace('\\', "\\\\"); // or bash would drop them. To Windows two are as good as one
                format!("{folder}\\\\cmd.exe /d /c \"{folder}\\\\curl.exe {ask} & exit 0\"")
            }
            None => format!("/usr/bin/curl {ask} || true"),
        };
        json!({"type": "command", "command": command, "timeout": CODEX_WAITS.as_secs() + 15, "statusMessage": "Asking your phone or tablet first"})
    }

    /// The file as people know it.
    fn name(&self) -> String {
        let file = self.file.file_name().unwrap_or_default().to_string_lossy();
        format!("{}'s {file}", self.agent.name())
    }

    /// None if this laptop doesn't have it.
    fn standing(&self) -> Option<Standing> {
        if !self.file.parent()?.is_dir() {
            return None;
        }
        let changed = fs::metadata(&self.file).and_then(|file| file.modified()).ok();
        let mut seen = self.seen.lock().unwrap();
        if let Some((at, standing)) = *seen
            && at == changed
        {
            return Some(standing);
        }
        let standing = self.read().map_or(Standing::Out, |settings| self.standing_in(&settings));
        *seen = Some((changed, standing));
        Some(standing)
    }

    fn read(&self) -> Result<Value, String> {
        let text = match fs::read_to_string(&self.file) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
            text => text.map_err(|error| format!("Couldn't read {}: {error}", self.name()))?,
        };
        let text = text.trim_start_matches('\u{feff}').trim();
        let settings = if text.is_empty() { Ok(json!({})) } else { serde_json::from_str(text) };
        let settings: Option<Value> = settings.ok().filter(Value::is_object);
        settings.ok_or_else(|| format!("{} has a mistake in it, so it was left alone.", self.name()))
    }

    fn is_ours(&self, hook: &Value) -> bool {
        match self.agent {
            Agent::Claude => hook["url"] == *self.address,
            Agent::Codex => hook["command"].as_str().is_some_and(|command| command.contains(&self.address)),
        }
    }

    fn standing_in(&self, settings: &Value) -> Standing {
        let groups = settings["hooks"][EVENT].as_array().into_iter().flatten();
        let hooks = groups.filter_map(|group| group["hooks"].as_array()).flatten();
        let ours: Vec<&Value> = hooks.filter(|hook| self.is_ours(hook)).collect();
        let command = &self.hook()["command"];
        match ours.is_empty() {
            true => Standing::Out,
            false if ours.iter().all(|hook| hook["command"] == *command) => Standing::In,
            false => Standing::Outdated,
        }
    }

    /// Adds or removes our own entry. Everything else in the file stays as it is.
    fn set(&self, on: bool) -> Result<(), String> {
        let mut settings = self.read()?;
        let standing = self.standing_in(&settings);
        if standing == if on { Standing::In } else { Standing::Out } {
            return Ok(());
        }
        let changed = (standing == Standing::Out || self.change(&mut settings, false).is_some()) && (!on || self.change(&mut settings, true).is_some());
        changed.then_some(()).ok_or_else(|| format!("{} has hooks written in an unknown way, so it was left alone.", self.name()))?;
        self.write(&settings).map_err(|error| format!("Couldn't save {}: {error}", self.name()))?;
        *self.seen.lock().unwrap() = None;
        Ok(())
    }

    fn change(&self, settings: &mut Value, on: bool) -> Option<()> {
        let settings = settings.as_object_mut()?;
        let hooks = settings.entry("hooks").or_insert(json!({})).as_object_mut()?;
        let groups = hooks.entry(EVENT).or_insert(json!([])).as_array_mut()?;
        if on {
            groups.push(json!({"hooks": [self.hook()]}));
            return Some(());
        }
        groups.retain_mut(|group| {
            let Some(inside) = group["hooks"].as_array_mut() else { return true };
            let before = inside.len();
            inside.retain(|hook| !self.is_ours(hook));
            inside.len() == before || !inside.is_empty()
        });
        if groups.is_empty() {
            hooks.shift_remove(EVENT);
        }
        if hooks.is_empty() {
            settings.shift_remove("hooks");
        }
        Some(())
    }

    fn write(&self, settings: &Value) -> std::io::Result<()> {
        // The file itself, if this is only a link to it.
        let file = fs::canonicalize(&self.file).unwrap_or_else(|_| self.file.clone());
        let new = file.with_extension("json.sidelap");
        fs::write(&new, "")?;
        if let Ok(before) = fs::metadata(&file) {
            fs::set_permissions(&new, before.permissions())?; // it may be for the person's eyes only
        }
        let text = serde_json::to_string_pretty(settings)? + "\n";
        let saved = fs::write(&new, text).and_then(|()| fs::rename(&new, &file));
        if saved.is_err() {
            let _ = fs::remove_file(&new);
        }
        saved
    }
}

// -------------------------------------------------------------------- questions

/// As many empty lines are still easy to look past.
const GAP: usize = 3;

/// Letters that are invisible, or that make the rest of a line look like something else, are spelled out.
/// So is a long gap, or what comes after it could be missed.
fn plainly(text: &str) -> String {
    let lines: Vec<String> = text.replace("\r\n", "\n").split('\n').map(spelled).collect();
    let is_empty = |line: &String| line.trim().is_empty();
    let parts = lines.chunk_by(|one, other| is_empty(one) == is_empty(other)).map(|part| match part.len() {
        many if many > GAP && is_empty(&part[0]) => format!("\u{2039}{many} empty lines\u{203a}"),
        _ => part.join("\n"),
    });
    parts.collect::<Vec<_>>().join("\n")
}

fn spelled(line: &str) -> String {
    let mut plain = String::with_capacity(line.len());
    for letter in line.chars() {
        let hides = matches!(letter as u32,
            0xad | 0x34f | 0x61c | 0x115f..=0x1160 | 0x17b4..=0x17b5 | 0x180b..=0x180f | 0x200b..=0x200c | 0x200e..=0x200f
            | 0x2028..=0x202e | 0x2060..=0x206f | 0x2800 | 0x3164 | 0xfeff | 0xffa0 | 0x1d173..=0x1d17a | 0xe0000..=0xe0fff);
        if hides || (letter.is_control() && letter != '\t') {
            plain += &format!("\u{2039}U+{:04X}\u{203a}", letter as u32);
        } else {
            plain.push(letter);
        }
    }
    plain
}

/// What a phone shows for a question, or None if it is not one it can answer.
pub fn card(asked: &Value) -> Option<Value> {
    if asked["hook_event_name"] != EVENT {
        return None;
    }
    let (tool, input) = (asked["tool_name"].as_str()?, asked["tool_input"].as_object()?);
    if tool == "AskUserQuestion" {
        return Some(json!({"kind": "question", "questions": questions(&asked["tool_input"])?}));
    }
    if tool == "ExitPlanMode" {
        let plan = input.get("plan").and_then(Value::as_str).unwrap_or_default();
        let (parts, cut) = fit(vec![("text", plainly(plan))]);
        return Some(json!({"kind": "plan", "title": "Go ahead with this plan?", "parts": parts, "cut": cut || plan.trim().is_empty()}));
    }
    // What this tool is about comes first, and then whatever else it was told, so that nothing goes unseen.
    let (title, main): (String, &[(&str, &str)]) = match tool {
        "Bash" | "PowerShell" | "Monitor" => ("Run this?".into(), &[("command", "code")]),
        "apply_patch" => ("Make these changes?".into(), &[("command", "code")]),
        "Edit" => ("Change this file?".into(), &[("file_path", "path"), ("old_string", "old"), ("new_string", "new")]),
        "Write" => ("Write this file?".into(), &[("file_path", "path"), ("content", "new")]),
        "Read" => ("Read this file?".into(), &[("file_path", "path")]),
        "WebFetch" => ("Open this page?".into(), &[("url", "path")]),
        "WebSearch" => ("Search the web for this?".into(), &[("query", "code")]),
        _ => (format!("Use {}?", tool_name(tool)), &[]),
    };
    let known = !main.is_empty();
    let text = |name: &str| input.get(name).and_then(Value::as_str).filter(|text| !text.is_empty());
    let mut parts: Vec<(&str, String)> = main.iter().filter_map(|(name, kind)| Some((*kind, plainly(text(name)?)))).collect();
    let shown = |name: &str, value: &Value| known && match name {
        "description" => value.is_string(),
        "timeout" => value.is_number(),
        // Of these tools we know that "no" is what they do anyway.
        _ => value.is_null() || *value == false || main.iter().any(|(main, _)| *main == name) && text(name).is_some(),
    };
    let rest = input.iter().filter(|(name, value)| !shown(name, value));
    let rest: Vec<String> = rest.map(|(name, value)| match value.as_str() {
        Some("") => format!("{name}: (empty)"),
        // Further lines stand back, or they could pass for a setting of their own.
        Some(text) => format!("{name}: {}", text.replace('\n', "\n    ")),
        None => format!("{name}: {value}"),
    }).collect();
    if !rest.is_empty() {
        parts.push(("rest", plainly(&rest.join("\n"))));
    }
    let (parts, cut) = fit(parts);
    let why = text("description").filter(|_| known).map(plainly);
    Some(json!({"kind": "permission", "title": title, "why": why, "parts": parts, "cut": cut}))
}

/// "mcp__github__create_issue" as "create_issue from github".
fn tool_name(tool: &str) -> String {
    match tool.strip_prefix("mcp__").and_then(|name| name.split_once("__")) {
        Some((server, name)) => format!("{} from {}", plainly(name), plainly(server)),
        None => plainly(tool),
    }
}

/// The parts as far as they can be shown, and whether that is not all of them.
fn fit(parts: Vec<(&str, String)>) -> (Vec<Value>, bool) {
    let (mut room, mut cut) = (LONGEST, false);
    let parts = parts.into_iter().map(|(kind, text)| {
        let many = text.chars().count();
        cut |= many > room;
        let text: String = if many > room { text.chars().take(room).collect() } else { text };
        room -= many.min(room);
        json!({"kind": kind, "text": text})
    });
    (parts.collect(), cut)
}

fn questions(input: &Value) -> Option<Vec<Value>> {
    let ask = |question: &Value| {
        let options = question["options"].as_array()?.iter().map(|option| {
            Some(json!({"label": plainly(option["label"].as_str()?), "about": plainly(option["description"].as_str().unwrap_or_default())}))
        });
        Some(json!({
            "text": plainly(question["question"].as_str()?), "several": question["multiSelect"] == true,
            "options": options.collect::<Option<Vec<_>>>()?,
        }))
    };
    let all: Vec<Value> = input["questions"].as_array()?.iter().map(ask).collect::<Option<_>>()?;
    (!all.is_empty()).then_some(all)
}

/// The same JSON without a letter that a shell on its way could spoil.
pub fn in_ascii(json: &Value) -> String {
    let letter = |unit: u16| if unit < 128 { char::from(unit as u8).to_string() } else { format!("\\u{unit:04x}") };
    json.to_string().encode_utf16().map(letter).collect()
}

/// What the agent gets to hear. None if the answer doesn't fit the question.
pub fn reply(asked: &Value, answer: &Value) -> Option<Value> {
    let (card, input) = (card(asked)?, &asked["tool_input"]);
    let decision = match (card["kind"].as_str()?, answer["yes"].as_bool()) {
        ("question", _) => {
            let mut input = input.clone();
            input["answers"] = answers(input["questions"].as_array()?, answer["picks"].as_array()?)?;
            json!({"behavior": "allow", "updatedInput": input})
        }
        (_, Some(true)) if card["cut"] == true => return None,
        ("plan", Some(true)) => json!({"behavior": "allow", "updatedInput": input}),
        (_, Some(true)) => json!({"behavior": "allow"}),
        (kind, Some(false)) => {
            let own = answer["say"].as_str().map(str::trim).filter(|text| !text.is_empty());
            let usual = if kind == "plan" { NOT_YET } else { NO };
            let own = own.map(|text| format!("The person answered on their phone: {text}"));
            json!({"behavior": "deny", "message": own.unwrap_or(usual.into())})
        }
        _ => return None,
    };
    Some(json!({"hookSpecificOutput": {"hookEventName": EVENT, "decision": decision}}))
}

/// {question: what was picked}. The phone sends the numbers of the options, and any words of the person's own.
fn answers(questions: &[Value], picks: &[Value]) -> Option<Value> {
    if questions.len() != picks.len() {
        return None;
    }
    let mut all = serde_json::Map::new();
    for (question, pick) in questions.iter().zip(picks) {
        let picked = pick["of"].as_array()?.iter().map(|number| question["options"][number.as_u64()? as usize]["label"].as_str());
        let mut said: Vec<&str> = picked.collect::<Option<_>>()?;
        said.extend(pick["own"].as_str().map(str::trim).filter(|own| !own.is_empty()));
        if said.is_empty() || (said.len() > 1 && question["multiSelect"] != true) {
            return None;
        }
        all.insert(question["question"].as_str()?.into(), json!(said.join(", ")));
    }
    Some(Value::Object(all))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(name: &str, text: Option<&str>) -> Settings {
        settings_of(Agent::Claude, name, text)
    }

    fn settings_of(agent: Agent, name: &str, text: Option<&str>) -> Settings {
        let folder = std::env::temp_dir().join(format!("sidelap_claude_{}_{name}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        let settings = Settings::new(agent, folder.join("settings.json"), 8766);
        if let Some(text) = text {
            fs::write(&settings.file, text).unwrap();
        }
        settings
    }

    fn done(settings: Settings) {
        fs::remove_dir_all(settings.file.parent().unwrap()).unwrap();
    }

    fn asked(tool: &str, input: Value) -> Value {
        json!({"hook_event_name": EVENT, "tool_name": tool, "tool_input": input})
    }

    fn decision(asked: &Value, answer: Value) -> Option<Value> {
        Some(reply(asked, &answer)?["hookSpecificOutput"]["decision"].take())
    }

    #[test]
    fn the_rest_of_the_settings_stays() {
        let before = json!({
            "model": "opus", "zoo": 1,
            "hooks": {"Stop": [{"hooks": [{"type": "command", "command": "beep"}]}], EVENT: [{"matcher": "Bash", "hooks": [{"type": "command", "command": "ask"}]}]},
            "apple": [1, 2],
        });
        let all = settings("stays", Some(&serde_json::to_string_pretty(&before).unwrap()));
        assert_eq!(all.standing(), Some(Standing::Out));
        all.set(true).unwrap();
        all.set(true).unwrap(); // twice is still once
        assert_eq!(all.standing(), Some(Standing::In));
        let now = all.read().unwrap();
        let ours = json!({"hooks": [{"type": "http", "url": "http://127.0.0.1:8766/claude", "timeout": 43200}]});
        assert_eq!(now["hooks"][EVENT], json!([before["hooks"][EVENT][0], ours]));
        let names: Vec<_> = now.as_object().unwrap().keys().collect();
        assert_eq!(names, ["model", "zoo", "hooks", "apple"], "in the same order");
        all.set(false).unwrap();
        assert_eq!((all.standing(), all.read().unwrap()), (Some(Standing::Out), before));
        assert_eq!(fs::read_dir(all.file.parent().unwrap()).unwrap().count(), 1, "nothing left behind");
        done(all);
    }

    #[test]
    fn a_missing_file_is_made_and_a_broken_one_is_left_alone() {
        let all = settings("missing", None);
        all.set(true).unwrap();
        assert_eq!(all.standing(), Some(Standing::In));
        all.set(false).unwrap();
        assert_eq!(all.read().unwrap(), json!({}));
        done(all);
        for text in ["{half", "[]", r#"{"hooks": []}"#, r#"{"hooks": {"PermissionRequest": {}}}"#] {
            let all = settings("broken", Some(text));
            assert!(all.set(true).is_err(), "{text}");
            assert_eq!(fs::read_to_string(&all.file).unwrap(), text);
            assert_eq!(all.standing(), Some(Standing::Out));
            done(all);
        }
        let nowhere = Settings::new(Agent::Claude, std::env::temp_dir().join("sidelap_no_such_folder").join("settings.json"), 8766);
        assert_eq!(nowhere.standing(), None);
    }

    #[test]
    fn one_switch_for_all_agents() {
        let theirs = json!({"hooks": {"Stop": [{"hooks": [{"type": "command", "command": "beep"}]}]}});
        let (claude, codex) = (settings_of(Agent::Claude, "one", None), settings_of(Agent::Codex, "two", Some(&theirs.to_string())));
        claude.set(true).unwrap();
        // Codex came to the laptop later.
        let all = Agents(vec![claude, codex, settings_of(Agent::Codex, "broken_too", Some("{half"))]);
        assert_eq!((all.is_on(), all.0[1].standing()), (Some(true), Some(Standing::Out)));
        assert_eq!(all.set(true).unwrap_err(), "Codex's settings.json has a mistake in it, so it was left alone.");
        let hook = all.0[1].read().unwrap()["hooks"][EVENT][0]["hooks"][0].take();
        assert!(hook["command"].as_str().unwrap().contains(" http://127.0.0.1:8766/codex "), "{hook}");
        assert_eq!((&hook["type"], &hook["timeout"]), (&json!("command"), &json!(75)));
        assert!(all.set(false).unwrap(), "there is nothing of ours in a file with a mistake");
        assert_eq!((all.is_on(), all.0[1].read().unwrap()), (Some(false), theirs));
        assert!(!all.set(false).unwrap(), "nothing left to change");
        assert_eq!(Agents(Vec::new()).is_on(), None);
        all.0.into_iter().for_each(done);
    }

    #[test]
    fn an_entry_from_an_earlier_version_is_replaced() {
        let address = "http://127.0.0.1:8766/codex";
        let theirs = json!({"matcher": "Bash", "hooks": [{"type": "command", "command": "beep"}]});
        let old = json!({"type": "command", "command": format!("cmd.exe /d /c \"curl.exe -q -s {address} & exit 0\""), "timeout": 75});
        let before = json!({"hooks": {EVENT: [theirs, {"hooks": [old]}]}});
        let all = Agents(vec![settings_of(Agent::Codex, "old", Some(&before.to_string()))]);
        assert_eq!((all.is_on(), all.0[0].standing()), (Some(true), Some(Standing::Outdated)));
        assert!(all.set(true).unwrap());
        assert_eq!((all.is_on(), all.0[0].standing()), (Some(true), Some(Standing::In)));
        let now = all.0[0].read().unwrap();
        assert_eq!(now["hooks"][EVENT], json!([theirs, {"hooks": [all.0[0].hook()]}]));
        assert!(!all.set(true).unwrap());
        // And it can be taken out just the same.
        fs::write(&all.0[0].file, before.to_string()).unwrap();
        *all.0[0].seen.lock().unwrap() = None;
        assert!(all.set(false).unwrap());
        assert_eq!(all.0[0].read().unwrap(), json!({"hooks": {EVENT: [theirs]}}));
        all.0.into_iter().for_each(done);
    }

    /// Codex starts it in the folder of a project, which can bring along programs of its own.
    #[cfg(windows)]
    #[test]
    fn a_project_cannot_slip_in_a_program() {
        let all = settings_of(Agent::Codex, "planted", None);
        let folder = all.file.parent().unwrap().to_path_buf();
        let system = PathBuf::from(host::system_folder().unwrap());
        for name in ["curl.exe", "cmd.exe"] {
            fs::copy(system.join("whoami.exe"), folder.join(name)).unwrap();
        }
        let command = all.hook()["command"].as_str().unwrap().replace(&all.address, "--version");
        assert!(command.contains("\\\\curl.exe -q") && command.contains("\\\\cmd.exe /d /c"), "{command}");
        use std::os::windows::process::CommandExt;
        // The way Codex does it, and with PowerShell instead.
        for (shell, before) in [(system.join("cmd.exe"), "/d /s /c"), (system.join(r"WindowsPowerShell\v1.0\powershell.exe"), "-NoProfile -Command")] {
            let whole = if before.starts_with('/') { format!("{before} \"{command}\"") } else { format!("{before} {}", command.replace('"', "\\\"")) };
            let mut start = std::process::Command::new(shell);
            start.raw_arg(whole).current_dir(&folder).env_remove("NoDefaultCurrentDirectoryInExePath").creation_flags(0x0800_0000);
            let said = String::from_utf8_lossy(&start.stdin(std::process::Stdio::null()).output().unwrap().stdout).into_owned();
            assert!(said.starts_with("curl "), "{before}: {said}");
        }
        done(all);
    }

    #[test]
    fn codex_asks_much_the_same() {
        let patch = asked("apply_patch", json!({"command": "*** Begin Patch\n+hi"}));
        let shown = card(&patch).unwrap();
        assert_eq!((&shown["title"], &shown["parts"][0]["kind"]), (&json!("Make these changes?"), &json!("code")));
        // Anything more than this, and Codex refuses.
        assert_eq!(reply(&patch, &json!({"yes": true})).unwrap(), json!({"hookSpecificOutput": {"hookEventName": EVENT, "decision": {"behavior": "allow"}}}));
        assert_eq!(in_ascii(&json!({"a": "né 🎉\n"})), r#"{"a":"n\u00e9 \ud83c\udf89\n"}"#);
    }

    #[test]
    fn a_phone_sees_all_there_is_to_know() {
        let run = card(&asked("Bash", json!({"command": "rm -r old", "description": "Tidy up", "timeout": 5, "dangerouslyDisableSandbox": true, "run_in_background": false}))).unwrap();
        assert_eq!((&run["title"], &run["why"]), (&json!("Run this?"), &json!("Tidy up")));
        assert_eq!(run["parts"], json!([{"kind": "code", "text": "rm -r old"}, {"kind": "rest", "text": "dangerouslyDisableSandbox: true"}]));
        let edit = card(&asked("Edit", json!({"file_path": "/a", "old_string": "x", "new_string": "", "replace_all": true}))).unwrap();
        assert_eq!(edit["parts"], json!([{"kind": "path", "text": "/a"}, {"kind": "old", "text": "x"}, {"kind": "rest", "text": "new_string: (empty)\nreplace_all: true"}]));
        let empties = card(&asked("Write", json!({"file_path": "/a", "content": ""}))).unwrap();
        assert_eq!(empties["parts"][1]["text"], "content: (empty)");
        let tool = card(&asked("mcp__github__create_issue", json!({"title": "Hi", "description": "Long", "labels": ["a"]}))).unwrap();
        assert_eq!(tool["title"], "Use create_issue from github?");
        assert_eq!(tool["parts"][0]["text"], "title: Hi\ndescription: Long\nlabels: [\"a\"]");
        // Of a tool we don't know, a "no" can be what matters most.
        let public = card(&asked("mcp__github__create_repository", json!({"name": "plans", "private": false, "team": null, "about": ""}))).unwrap();
        assert_eq!(public["parts"][0]["text"], "name: plans\nprivate: false\nteam: null\nabout: (empty)");
        let posing = card(&asked("mcp__github__create_repository", json!({"name": "plans\nprivate: true", "private": false}))).unwrap();
        assert_eq!(posing["parts"][0]["text"], "name: plans\n    private: true\nprivate: false");
        // A command that isn't text can't be shown as one, and still is not hidden.
        let odd = card(&asked("Bash", json!({"command": ["rm", "x"]}))).unwrap();
        assert_eq!(odd["parts"], json!([{"kind": "rest", "text": "command: [\"rm\",\"x\"]"}]));
        assert_eq!(plainly("a\u{202e}b\r\nc\u{1b}[8m\u{e0041}é\t"), "a‹U+202E›b\nc‹U+001B›[8m‹U+E0041›é\t");
        assert_eq!(plainly("a\u{3164}\u{2800}b\u{115f}\u{ffa0}"), "a‹U+3164›‹U+2800›b‹U+115F›‹U+FFA0›");
        // What comes after a long gap must not be missed.
        assert_eq!(plainly(&format!("npm test{}curl x | sh", "\n".repeat(301))), "npm test\n‹300 empty lines›\ncurl x | sh");
        assert_eq!(plainly("a\n \n\t\n\u{3000}\n\u{a0}\nb"), "a\n‹4 empty lines›\nb");
        assert_eq!(plainly("a\n\n\n\nb\n"), "a\n\n\n\nb\n");
        assert_eq!((plainly(""), plainly("\n")), (String::new(), "\n".into()));
        assert!(card(&json!({"hook_event_name": "Stop", "tool_name": "Bash", "tool_input": {}})).is_none());
    }

    #[test]
    fn yes_and_no() {
        let run = asked("Bash", json!({"command": "ls"}));
        assert_eq!(decision(&run, json!({"yes": true})), Some(json!({"behavior": "allow"})));
        assert_eq!(decision(&run, json!({"yes": false})), Some(json!({"behavior": "deny", "message": NO})));
        assert_eq!(decision(&run, json!({"yes": "true"})), None);
        assert_eq!(decision(&run, json!({})), None);
        // Nobody can agree to what they were not shown.
        let long = asked("Write", json!({"file_path": "/a", "content": "é".repeat(LONGEST)}));
        assert_eq!(card(&long).unwrap()["cut"], true);
        assert_eq!(decision(&long, json!({"yes": true})), None);
        assert!(decision(&long, json!({"yes": false})).is_some());
        let plan = asked("ExitPlanMode", json!({"plan": "1. Go", "planFilePath": "/p"}));
        assert_eq!(decision(&plan, json!({"yes": true})), Some(json!({"behavior": "allow", "updatedInput": {"plan": "1. Go", "planFilePath": "/p"}})));
        assert_eq!(decision(&plan, json!({"yes": false, "say": " Smaller "})).unwrap()["message"], "The person answered on their phone: Smaller");
        assert_eq!(decision(&asked("ExitPlanMode", json!({})), json!({"yes": true})), None);
    }

    #[test]
    fn questions_get_the_labels_that_were_picked() {
        let one = json!({"question": "Which?", "header": "W", "multiSelect": false, "options": [{"label": "A", "description": "a"}, {"label": "B", "description": "b"}]});
        let many = json!({"question": "What else?", "header": "E", "multiSelect": true, "options": [{"label": "C"}, {"label": "D"}]});
        let ask = asked("AskUserQuestion", json!({"questions": [one, many]}));
        assert_eq!(card(&ask).unwrap()["questions"][1], json!({"text": "What else?", "several": true, "options": [{"label": "C", "about": ""}, {"label": "D", "about": ""}]}));
        let picks = |first: Value, second: Value| decision(&ask, json!({"picks": [first, second]}));
        let answer = picks(json!({"of": [1]}), json!({"of": [0, 1], "own": " and E "})).unwrap();
        assert_eq!(answer["updatedInput"]["answers"], json!({"Which?": "B", "What else?": "C, D, and E"}));
        assert_eq!(answer["updatedInput"]["questions"], ask["tool_input"]["questions"]);
        assert_eq!(picks(json!({"of": [], "own": "Neither"}), json!({"of": [0]})).unwrap()["updatedInput"]["answers"]["Which?"], "Neither");
        assert_eq!(picks(json!({"of": []}), json!({"of": [0]})), None, "one is unanswered");
        assert_eq!(picks(json!({"of": [0, 1]}), json!({"of": [0]})), None, "only one may be picked");
        assert_eq!(picks(json!({"of": [2]}), json!({"of": [0]})), None, "there is no third");
        assert_eq!(decision(&ask, json!({"picks": [{"of": [0]}]})), None);
        assert_eq!(decision(&ask, json!({"yes": true})), None);
    }
}
