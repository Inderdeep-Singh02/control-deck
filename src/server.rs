//! The deck: what phones connect to.
//!
//!   http://<laptop-name>.local:8766/<key>/
//!
//! The key is what lets a phone in. The link travels unencrypted, so phones can only connect on
//! networks the person has approved. On any other network nothing is listening.

use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard};
use std::task::{Context, Poll};
use std::time::{Duration, Instant, SystemTime};

use axum::Router;
use axum::body::Bytes;
use axum::extract::connect_info::{ConnectInfo, Connected};
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path as UrlPath, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::serve::{IncomingStream, Listener};
use serde_json::{Value, json};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Notify, mpsc, oneshot, watch};
use tokio::task::JoinHandle;
use tokio::time::{sleep, timeout};

use crate::answers::Agent;
use crate::buttons::{self, Action};
use crate::journal::log;
use crate::link::{NetworkRow, Room, Snapshot};
use crate::fault::{Done, Fault, say};
use crate::news::hex;
use crate::networks::{Approved, Network};
use crate::sessions::Places;
use crate::themes::THEMES;
use crate::usage::{self, Usage};
use crate::videos::{self, Video};
use crate::worker::Worker;
use crate::{answers, controls, firewall, here, host, listen, media, open_apps, pc, replies, sound, stats, wallpaper};

/// The page with its icons put in.
static PAGE: LazyLock<String> = LazyLock::new(|| {
    let icons = crate::symbols::FILE.trim().trim_start_matches('{').trim_end_matches('}');
    include_str!("../web/index.html").replace("/*icons*/", icons)
});
const HOME_ICON: &[u8] = include_bytes!("../web/icon.png");
/// Nothing that looks like something else.
const KEY_LETTERS: &[u8] = b"abcdefghjkmnpqrstuvwxyz23456789";
const MAX_TYPED: usize = 5000;
/// The person's own pages, from before they picked a ready-made layout.
const EARLIER: &str = "earlier-buttons.json";
/// Covers of the last few songs, for a phone that is slow to ask.
const COVERS: usize = 8;
/// Where people find the deck unless they say otherwise.
pub const USUAL_PORT: u16 = 8766;
/// A phone that has been silent for this long is gone. It is asked every 10 seconds.
const SILENCE: Duration = Duration::from_secs(16);

// ------------------------------------------------------------------ the deck

pub struct Deck {
    home: PathBuf,
    port: u16,
    name: String,
    /// Whoever knows it is let in. Changes when the person makes a new link.
    key: watch::Sender<String>,
    page_version: u32,
    /// Sound, brightness, networks and apps: Windows wants all of these used from one thread.
    laptop: Worker,
    /// Media players answer in their own time, so waiting for one must not hold up the sliders.
    players: Worker,
    /// Measures while a phone has the Stats tab open, and asks the firewall, which is slow.
    meter: Worker,
    /// Looks for the person's own videos when a phone asks, and reads what a coding session said last.
    films: Worker,
    /// Types replies into coding sessions, one after the other.
    typist: Worker,
    /// Where coding tools keep their notes.
    coding: Arc<Places>,
    /// The coding agents that can ask us.
    agents: answers::Agents,
    /// How much of their limits they have used.
    usage: Arc<Usage>,
    now: Mutex<Now>,
    /// A second tap on Call waits for the first to finish.
    call_turn: tokio::sync::Mutex<()>,
    /// Where phones can reach us: (address, network ID).
    sites: tokio::sync::Mutex<HashMap<(Ipv4Addr, String), Site>>,
    look_again: Notify,
    /// Another app came to the front.
    switched: Notify,
    count_again: Notify,
    /// Numbers for phones and questions. They start from the time, so that a phone that still shows a question
    /// from before a restart can never answer another one with it.
    next: AtomicU64,
}

struct Now {
    phones: HashMap<u64, Phone>,
    /// What coding agents asked and nobody has answered yet, the newest last.
    questions: Vec<Question>,
    /// What phones were last told.
    state: Value,
    deck: buttons::Deck,
    /// The page that belongs to the app in front.
    front: Option<usize>,
    deck_problem: Option<String>,
    deck_time: Option<Option<SystemTime>>,
    own_pages: Vec<Value>,
    rooms: [Room; 2],
    /// The newest last.
    covers: Vec<(String, &'static str, Bytes)>,
    icons: HashMap<String, Option<Bytes>>,
    /// Those phones were told about, and so may ask for.
    videos: Vec<Video>,
    /// (what it was made from, JPEG)
    wallpaper: Option<((String, Option<SystemTime>), Bytes)>,
    /// {slider: the newest value not yet applied}
    wanted: HashMap<String, i32>,
    /// What to put back when the call ends.
    call: Option<Call>,
    measuring: bool,
    /// Phones that play the laptop's sound.
    listening: usize,
    /// What phones were last told about the agents' limits.
    used: Value,
    counting: bool,
    approved: Approved,
    networks: Vec<Network>,
    /// The firewall has no rule for us yet.
    blocked: bool,
    /// When we last asked the firewall, and whether it lets phones in. Asking takes half a second.
    firewall: Option<(Instant, bool)>,
    /// Why the deck can't run at all.
    problem: Option<String>,
    /// Why the settings of an agent could not be changed.
    agents_problem: Option<String>,
}

struct Phone {
    out: mpsc::Sender<Message>,
    stats: bool,
    /// It shows how much of the agents' limits is used.
    usage: bool,
    holding: bool,
}

struct Question {
    id: u64,
    agent: Agent,
    /// As the agent asked it.
    asked: Value,
    /// As phones show it.
    card: Value,
    answer: oneshot::Sender<Value>,
}

#[derive(Clone, Default)]
struct Call {
    output: Option<String>,
    moved_to: Option<String>,
    mic_was_muted: bool,
    paused: Vec<media::Id>,
}

fn load_key(data: &Path) -> std::io::Result<String> {
    match std::fs::read_to_string(data.join("key.txt")) {
        Ok(key) if !key.trim().is_empty() => Ok(key.trim().to_string()),
        _ => new_key(data),
    }
}

fn new_key(data: &Path) -> std::io::Result<String> {
    let mut key = String::new();
    while key.len() < 14 {
        let mut byte = [0u8];
        host::fill_random(&mut byte)?;
        // Only an even share of the bytes, so every letter is equally likely.
        if (byte[0] as usize) < 256 / KEY_LETTERS.len() * KEY_LETTERS.len() {
            key.push(KEY_LETTERS[byte[0] as usize % KEY_LETTERS.len()] as char);
        }
    }
    std::fs::write(data.join("key.txt"), &key)?;
    Ok(key)
}

/// The buttons from before the last ready-made layout.
fn read_earlier(data: &Path) -> Vec<Value> {
    let text = std::fs::read_to_string(data.join(EARLIER)).unwrap_or_default();
    let kept: Vec<Value> = serde_json::from_str(&text).unwrap_or_default();
    // Before there were pages it had only buttons.
    let is_page = |one: &Value| one["buttons"].is_array();
    if kept.is_empty() || kept.iter().all(is_page) { kept } else { vec![buttons::page(buttons::FIRST_PAGE, true, kept)] }
}

fn changed_at(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|file| file.modified()).ok()
}

impl Deck {
    pub fn new(home: PathBuf, port: u16) -> std::io::Result<Arc<Self>> {
        let data = home.join("data");
        std::fs::create_dir_all(&data)?;
        listen::recover(&data);
        let mut hasher = DefaultHasher::new();
        PAGE.hash(&mut hasher);
        let deck = Self {
            port,
            name: pc::laptop_name(),
            key: watch::Sender::new(load_key(&data)?),
            page_version: hasher.finish() as u32,
            laptop: Worker::start("laptop", pc::prepare_thread),
            players: Worker::start("players", pc::prepare_players_thread),
            meter: Worker::start("meter", pc::prepare_thread),
            films: Worker::start("films", pc::prepare_thread),
            typist: Worker::start("typist", pc::prepare_thread),
            coding: Arc::new(Places::usual()),
            agents: answers::Agents::usual(port),
            usage: Default::default(),
            now: Mutex::new(Now {
                phones: HashMap::new(),
                questions: Vec::new(),
                state: Value::Null,
                deck: buttons::Deck::default(),
                deck_problem: None,
                deck_time: None,
                own_pages: read_earlier(&data),
                rooms: [Room::default(), Room::SIDEWAYS],
                covers: Vec::new(),
                icons: HashMap::new(),
                videos: Vec::new(),
                wallpaper: None,
                wanted: HashMap::new(),
                call: None,
                measuring: false,
                listening: 0,
                front: None,
                used: Value::Null,
                counting: false,
                approved: Approved::open(&data.join("networks.json")),
                networks: Vec::new(),
                blocked: false,
                firewall: None,
                problem: None,
                agents_problem: None,
            }),
            call_turn: Default::default(),
            sites: Default::default(),
            look_again: Notify::new(),
            switched: Notify::new(),
            count_again: Notify::new(),
            next: AtomicU64::new(since_1970()),
            home,
        };
        if deck.deck_file().exists() {
            deck.reload_buttons();
        }
        Ok(Arc::new(deck))
    }

    /// Only ever held for a moment, never across an await.
    fn now(&self) -> MutexGuard<'_, Now> {
        self.now.lock().unwrap_or_else(|crashed| crashed.into_inner())
    }

    #[cfg(test)]
    fn key(&self) -> String {
        self.key.borrow().clone()
    }

    fn phone_url(&self) -> String {
        format!("http://{}.local:{}/{}/", self.name.to_lowercase(), self.port, *self.key.borrow())
    }

    fn deck_file(&self) -> PathBuf {
        self.home.join("deck.json")
    }

    // ------------------------------------------------------------- deck and state

    /// True if deck.json changed. A broken file keeps the last good buttons.
    fn reload_buttons(&self) -> bool {
        let (path, mut now) = (self.deck_file(), self.now());
        let changed = Some(changed_at(&path));
        if changed == now.deck_time {
            return false;
        }
        now.deck_time = changed;
        now.deck_problem = match buttons::read(&path) {
            Ok(deck) => {
                (now.deck, now.front) = (deck, None);
                None
            }
            Err(problem) => {
                log(&problem);
                Some(problem)
            }
        };
        true
    }

    /// A new laptop, or someone threw deck.json away: start with buttons for the apps they use.
    async fn make_buttons(&self) {
        let apps = self.laptop.run(|| Ok(pc::installed_apps())).await.unwrap_or_default();
        if let Some(first) = controls::layouts(&apps).into_iter().next() {
            self.change_pages(&first.pages, None);
        }
    }

    /// From the window on the laptop.
    pub fn change_pages(&self, pages: &[Value], earlier: Option<Vec<Value>>) {
        if let Some(earlier) = earlier {
            let _ = std::fs::write(self.home.join("data").join(EARLIER), json!(earlier).to_string());
            self.now().own_pages = earlier;
        }
        if let Err(problem) = buttons::save(&self.deck_file(), pages) {
            log(&problem);
            self.now().deck_problem = Some(problem);
        }
        if self.reload_buttons() {
            self.broadcast(&self.deck_message(), false);
        }
    }

    pub fn change_theme(&self, theme: &str) {
        if let Err(problem) = buttons::save_theme(&self.deck_file(), theme) {
            log(&problem);
        }
        if self.reload_buttons() {
            self.broadcast(&self.deck_message(), false);
        }
    }

    fn deck_message(&self) -> Value {
        let now = self.now();
        let mut faces = now.deck.buttons.iter().map(|button| button.face());
        let pages = now.deck.pages.iter().map(|page| {
            let buttons: Vec<_> = faces.by_ref().take(page.many).collect();
            json!({"name": page.name, "sliders": page.sliders, "buttons": buttons})
        });
        json!({
            "t": "deck", "page": self.page_version, "version": now.deck.version, "problem": now.deck_problem,
            "name": self.name, "callOutput": now.deck.call_output, "pages": pages.collect::<Vec<_>>(), "theme": now.deck.theme,
            "listen": listen::WORKS,
        })
    }

    fn tell(&self, phone: u64, message: &Value) {
        if let Some(phone) = self.now().phones.get(&phone) {
            // Full means it stopped listening, and it will soon be found gone.
            let _ = phone.out.try_send(Message::text(message.to_string()));
        }
    }

    fn broadcast(&self, message: &Value, only_stats: bool) {
        let text = Message::text(message.to_string());
        for phone in self.now().phones.values().filter(|phone| phone.stats || !only_stats) {
            let _ = phone.out.try_send(text.clone());
        }
    }

    async fn current_state(&self) -> Value {
        let (music, covers) = self.players.run(media::read).await.unwrap_or_default();
        self.keep_covers(covers);
        let playing = music.iter().any(|player| player["playing"] == true);
        let (hide_outputs, hide_apps, buttons, in_call, page_apps, version) = {
            let now = self.now();
            let apps = now.deck.buttons.iter().map(|button| match &button.action {
                Action::App(app) => Some(app.clone()),
                _ => None,
            });
            let apps: Vec<_> = apps.collect();
            let page_apps: Vec<_> = now.deck.pages.iter().map(|page| page.apps.clone()).collect();
            let (outputs, players) = (now.deck.hide_outputs.clone(), now.deck.hide_apps.clone());
            (outputs, players, apps, now.call.is_some(), page_apps, now.deck.version.clone())
        };
        let coding = self.coding.clone();
        let read = move || {
            let mut state = pc::read_state();
            state["sessions"] = json!(coding.read());
            // Without a working sound service there is simply nothing to list.
            let (outputs, elsewhere) = sound::read_outputs(&hide_outputs).unwrap_or((json!([]), Value::Null));
            state["outputs"] = outputs;
            state["callsElsewhere"] = elsewhere;
            state["apps"] = sound::read_apps(&hide_apps).unwrap_or(json!([]));
            let on_deck: Vec<_> = buttons.iter().flatten().cloned().collect();
            let mut open = open_apps::read(&on_deck);
            // Phones know their buttons by number.
            let open_ids = open["deck"].take();
            let is_open = |app: &&Option<String>| open_ids.as_array().is_some_and(|ids| ids.iter().any(|id| id.as_str() == app.as_deref()));
            let numbers = buttons.iter().enumerate().filter(|(_, app)| app.is_some() && is_open(app));
            open["deck"] = numbers.map(|(number, _)| number).collect();
            state["open"] = open;
            let follows = page_apps.iter().any(|apps| !apps.is_empty());
            Ok((state, if follows { open_apps::in_front(&page_apps) } else { Some(None) }))
        };
        let (mut state, front) = self.laptop.run(read).await.unwrap_or((json!({}), None));
        {
            let mut now = self.now();
            if let Some(page) = front {
                now.front = page;
            }
            // The pages may have changed while we looked.
            state["page"] = json!(now.front.filter(|_| now.deck.version == version));
        }
        state["call"] = json!(in_call);
        state["playing"] = json!(playing);
        state["music"] = json!(music);
        state["t"] = json!("state");
        state
    }

    async fn refresh(&self) {
        let state = self.current_state().await;
        let changed = {
            let mut now = self.now();
            let changed = now.state != state;
            now.state = state.clone();
            changed
        };
        if changed {
            self.broadcast(&stamped(state), false);
        }
    }

    fn keep_covers(&self, new: Vec<media::Cover>) {
        let mut now = self.now();
        for cover in new {
            now.covers.retain(|(name, ..)| *name != cover.name);
            now.covers.push((cover.name, cover.kind, cover.bytes.into()));
        }
        let extra = now.covers.len().saturating_sub(COVERS);
        now.covers.drain(..extra);
    }

    async fn send_stats(&self) -> Done {
        self.meter.run(stats::start).await?;
        sleep(Duration::from_millis(700)).await;
        while self.now().phones.values().any(|phone| phone.stats) {
            let mut numbers = self.meter.run(stats::read).await?;
            numbers["t"] = json!("stats");
            self.broadcast(&numbers, true);
            sleep(Duration::from_secs(2)).await;
        }
        Ok(())
    }

    /// Runs only while a phone has the Stats tab open.
    async fn measure(&self) -> Done {
        if std::mem::replace(&mut self.now().measuring, true) {
            return Ok(());
        }
        let result = self.send_stats().await;
        self.now().measuring = false;
        let _ = self.meter.run(stats::stop).await;
        result
    }

    /// Runs only while a phone shows how much of the agents' limits is used.
    async fn count(&self) -> Done {
        if std::mem::replace(&mut self.now().counting, true) {
            return Ok(());
        }
        while self.now().phones.values().any(|phone| phone.usage) {
            let (usage, coding, folder) = (self.usage.clone(), self.coding.clone(), self.home.join("data"));
            let used = tokio::task::spawn_blocking(move || usage.read(&coding, &folder)).await.unwrap_or_default();
            if std::mem::replace(&mut self.now().used, used.clone()) != used {
                self.broadcast(&used, false);
            }
            let _ = timeout(Duration::from_secs(30), self.count_again.notified()).await;
        }
        self.now().counting = false;
        Ok(())
    }

    async fn sign_in(&self) -> Done {
        let folder = self.home.join("data");
        log("a phone asked for Claude Code's sign-in");
        let done = tokio::task::spawn_blocking(move || usage::sign_in(&folder)).await;
        self.usage.forget();
        self.count_again.notify_one();
        done.unwrap_or(Ok(()))
    }

    /// Keeps phones in step with changes made on the laptop itself.
    async fn watch(self: Arc<Self>) {
        if !self.deck_file().exists() {
            self.make_buttons().await;
        }
        loop {
            if self.reload_buttons() {
                self.get_asked();
                self.broadcast(&self.deck_message(), false);
            }
            let (nobody, follows) = {
                let now = self.now();
                (now.phones.is_empty(), now.deck.pages.iter().any(|page| !page.apps.is_empty()))
            };
            if nobody {
                let _ = self.players.run(media::is_playing).await; // so Play knows what was on last
            } else {
                self.refresh().await;
            }
            if follows && !nobody {
                // A page that belongs to an app should be there as soon as the app is.
                let deck = self.clone();
                open_apps::on_switch(move || deck.switched.notify_one());
                let _ = timeout(Duration::from_secs(1), self.switched.notified()).await;
            } else {
                sleep(Duration::from_secs(1)).await;
            }
        }
    }

    // -------------------------------------------------------------- coding agents

    /// Tells that agents asked phones when we were last open.
    fn asked_before(&self) -> PathBuf {
        self.home.join("data").join("agents-ask")
    }

    /// Lets coding agents ask us too, from the very first phone on. Unless deck.json says otherwise, which also
    /// takes us out of their settings again. A second copy on another port only does what deck.json says.
    fn get_asked(&self) {
        let (wish, nobody) = {
            let now = self.now();
            (now.deck.answers, now.phones.is_empty())
        };
        let on = wish.unwrap_or(true);
        if wish.is_none() && self.port != USUAL_PORT {
            return;
        }
        let is_known = self.agents.is_on() == Some(true) || self.asked_before().exists();
        if on && nobody && !is_known {
            return;
        }
        let done = self.agents.set(on);
        let _ = if self.agents.is_on() == Some(true) { std::fs::write(self.asked_before(), "") } else { std::fs::remove_file(self.asked_before()) };
        match &done {
            Ok(false) => {}
            Ok(true) if on => log("coding agents ask phones too from now on"),
            Ok(true) => log("coding agents no longer ask phones"),
            Err(problem) if self.now().agents_problem.as_ref() == Some(problem) => {}
            Err(problem) => log(problem),
        }
        self.now().agents_problem = done.err();
        self.broadcast(&self.questions_message(), false);
    }

    /// While we don't run, another program could take our place and say yes to everything. So they no longer
    /// ask here, until we are back.
    fn leave_agents(&self) {
        let is_ours = self.port == USUAL_PORT || self.now().deck.answers.is_some();
        if is_ours && let Err(problem) = self.agents.set(false) {
            log(problem);
        }
    }

    /// What Claude said last, for a phone that wants to reply to it.
    async fn read_out(&self, phone: u64, pid: u32) -> Done {
        let coding = self.coding.clone();
        let look = move || {
            let mut said = coding.last_words(pid);
            // It says that it is done a moment before its last message is in the log.
            for _ in 0..3 {
                if said.as_ref().is_none_or(|said| said["text"] != "") || !coding.is_free(pid) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(300));
                said = coding.last_words(pid);
            }
            Ok(said)
        };
        let mut said = self.films.run(look).await?.unwrap_or_else(|| json!({}));
        said["t"] = json!("said");
        said["id"] = json!(pid.to_string());
        self.tell(phone, &said);
        Ok(())
    }

    async fn reply(&self, phone: u64, pid: u32, text: String) -> Done {
        let coding = self.coding.clone();
        let send = move || {
            let Some(way) = coding.way(pid) else { return say("That session is closed.") };
            if !coding.is_free(pid) {
                return say("It isn't your turn in that session right now.");
            }
            let before = coding.prompted(pid);
            replies::send(&way, &text, &|| coding.is_free(pid))?;
            // Its own notes say whether it got there.
            let late = Instant::now() + Duration::from_secs(7);
            while coding.is_free(pid) && coding.prompted(pid) == before {
                if Instant::now() > late {
                    return say("That may not have arrived. Have a look on the laptop.");
                }
                std::thread::sleep(Duration::from_millis(150));
            }
            Ok(())
        };
        let sent = self.typist.run(send).await;
        self.tell(phone, &json!({"t": "replied", "id": pid.to_string(), "ok": sent.is_ok()}));
        if sent.is_ok() {
            log("a phone replied to a coding session");
            self.refresh().await;
        }
        sent
    }

    fn questions_message(&self) -> Value {
        json!({"t": "questions", "on": self.agents.is_on() == Some(true), "all": self.now().questions.iter().map(|question| &question.card).collect::<Vec<_>>()})
    }

    /// Shows a question on every phone until one of them answers. It also ends when the agent hangs up,
    /// which Claude Code does the moment someone answers on the laptop.
    async fn ask(self: Arc<Self>, agent: Agent, asked: Value) -> Option<Value> {
        let mut card = answers::card(&asked)?;
        let text = |name: &str| asked[name].as_str().unwrap_or_default().to_string();
        let (session, folder, coding) = (text("session_id"), text("cwd"), self.coding.clone());
        let who = {
            let session = session.clone();
            self.laptop.run(move || Ok(coding.who_asks(agent, &session, &folder))).await.ok()??
        };
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        card["id"] = json!(id);
        for part in ["session", "name", "folder"] {
            card[part] = who[part].clone();
        }
        card["agent"] = json!(agent.name());
        let (answer, answered) = oneshot::channel();
        self.now().questions.push(Question { id, agent, asked, card, answer });
        let _ends = Ends { deck: self.clone(), id };
        self.broadcast(&self.questions_message(), false);
        tokio::select! {
            answer = answered => answer.ok(),
            () = self.waits_in_vain(agent, session) => None,
        }
    }

    /// Comes back once there is no point in waiting for a phone.
    async fn waits_in_vain(&self, agent: Agent, session: String) {
        if agent == Agent::Codex {
            // It asks on the laptop only after us.
            let late = Instant::now() + answers::CODEX_WAITS;
            let nobody = || self.now().phones.is_empty();
            let works = || {
                let now = self.now();
                let mut sessions = now.state["sessions"].as_array().into_iter().flatten();
                sessions.any(|known| known["id"] == *session && known["status"] == "working")
            };
            let (mut gone, mut worked) = (nobody(), false);
            while !gone && Instant::now() < late {
                // Stopped on the laptop, it doesn't hang up.
                if worked && !works() {
                    return;
                }
                worked = works();
                sleep(Duration::from_secs(1)).await;
                if nobody() {
                    sleep(Duration::from_secs(3)).await; // a phone that opens the page anew is back by then
                    gone = nobody();
                }
            }
            return;
        }
        // Something that runs by itself asks nobody on the laptop. Without a phone it must not be held up.
        sleep(Duration::from_secs(2)).await; // it takes a moment to note that it waits
        loop {
            if self.now().phones.is_empty() {
                let (coding, session) = (self.coding.clone(), session.clone());
                if !self.laptop.run(move || Ok(coding.is_waiting(&session))).await.unwrap_or(false) {
                    return;
                }
            }
            sleep(Duration::from_secs(5)).await;
        }
    }

    /// None if the answer makes no sense.
    fn answer(&self, phone: u64, id: u64, answer: &Value) -> Option<()> {
        let question = {
            let mut now = self.now();
            let Some(index) = now.questions.iter().position(|question| question.id == id) else {
                drop(now);
                self.tell(phone, &json!({"t": "note", "text": "That was already answered."}));
                return Some(());
            };
            let reply = answers::reply(&now.questions[index].asked, answer)?;
            (now.questions.remove(index), reply)
        };
        let (question, reply) = question;
        if question.answer.send(reply).is_err() {
            self.tell(phone, &json!({"t": "note", "text": "That was already answered."}));
        } else {
            let said = match answer["yes"].as_bool() {
                Some(true) => "asked, and a phone said yes",
                Some(false) => "asked, and a phone said no",
                None => "had a question, and a phone answered it",
            };
            log(format!("{} {said}", question.agent.name()));
        }
        self.broadcast(&self.questions_message(), false);
        Some(())
    }

    // ------------------------------------------------------------------- networks

    /// Listens on approved networks only, and stops the moment the laptop is on a different one.
    async fn follow(self: &Arc<Self>, here: Vec<Network>) {
        let mut sites = self.sites.lock().await;
        let wanted: HashSet<(Ipv4Addr, String)> = {
            let mut now = self.now();
            for network in here.iter().filter(|network| !now.networks.contains(network)) {
                let answer = if now.approved.has(network) { "approved" } else { "not approved, staying off" };
                log(format!("on \"{}\": {answer}", network.name));
            }
            now.networks = here;
            let approved = now.networks.iter().filter(|network| now.approved.has(network));
            approved.map(|network| (network.address, network.id.clone())).collect()
        };
        let dropped: Vec<_> = sites.keys().filter(|place| !wanted.contains(place)).cloned().collect();
        for place in dropped {
            if let Some(site) = sites.remove(&place) {
                site.close().await; // and with it every phone there
            }
        }
        let mut blocked = false;
        for place in wanted {
            if sites.contains_key(&place) {
                continue;
            }
            // Listening without a rule would make Windows show its own, more confusing question.
            if !place.0.is_loopback() && !self.is_let_in().await {
                blocked = true;
                continue;
            }
            match Site::open(self.clone(), place.0).await {
                Ok(site) => {
                    sites.insert(place, site);
                }
                Err(error) => log(format!("could not listen on {} yet: {error}", place.0)), // tried again in a moment
            }
        }
        let was_blocked = std::mem::replace(&mut self.now().blocked, blocked);
        if blocked && !was_blocked {
            log("Windows Firewall has no rule for Sidelap yet, staying off");
        }
    }

    async fn is_let_in(&self) -> bool {
        let known = self.now().firewall.filter(|(asked, _)| asked.elapsed() < Duration::from_secs(20));
        if let Some((_, answer)) = known {
            return answer;
        }
        let port = self.port;
        let answer = self.meter.run(move || Ok(firewall::lets_phones_in(port)?)).await.unwrap_or(true);
        self.now().firewall = Some((Instant::now(), answer));
        answer
    }

    pub async fn serve(self: Arc<Self>) {
        tokio::spawn(self.clone().watch());
        let mut own_site = None; // for a browser on the laptop itself
        loop {
            if own_site.is_none() {
                match Site::open(self.clone(), Ipv4Addr::LOCALHOST).await {
                    Ok(site) => {
                        own_site = Some(site);
                        self.now().problem = None;
                        log(format!("started on port {}", self.port));
                        self.get_asked();
                    }
                    Err(error) => {
                        let problem = format!(
                            "Something else is using port {}, probably Control Deck, as this app was called before. Close it and this one starts by itself.",
                            self.port
                        );
                        if self.now().problem.replace(problem).is_none() {
                            log(format!("could not start: {error}"));
                            self.leave_agents();
                        }
                    }
                }
            }
            if own_site.is_some() {
                // Not knowing where we are counts as not approved.
                let here = self.laptop.run(here::connected).await.unwrap_or_default();
                self.follow(here).await;
            }
            let _ = timeout(Duration::from_secs(2), self.look_again.notified()).await;
        }
    }

    // --------------------------------------------------- for the window on the laptop

    /// Whether a phone could connect right now.
    pub fn is_usable(&self) -> bool {
        let now = self.snapshot();
        now.problem.is_none() && !now.blocked && now.networks.iter().any(|network| network.connected && network.approved)
    }

    pub fn is_in_call(&self) -> bool {
        self.now().call.is_some()
    }

    pub fn wants_updates(&self) -> bool {
        self.now().deck.updates
    }

    pub fn snapshot(&self) -> Snapshot {
        let now = self.now();
        let here: HashMap<&String, &String> = now.networks.iter().map(|network| (&network.id, &network.name)).collect();
        let mut names: std::collections::BTreeMap<&String, &String> = now.approved.names.iter().collect();
        names.extend(here.iter());
        let row = |(id, name): (&String, &String)| NetworkRow {
            id: id.clone(),
            name: name.clone(),
            connected: here.contains_key(id),
            approved: now.approved.names.contains_key(id),
        };
        Snapshot {
            url: self.phone_url(),
            port: self.port,
            phones: now.phones.len(),
            networks: names.into_iter().map(row).collect(),
            blocked: now.blocked,
            problem: now.problem.clone(),
            deck_problem: now.deck_problem.clone(),
            starts_by_itself: false, // these four are filled in by link.rs
            needs_access: false,
            known: Default::default(),
            called: 0,
            pages: now.deck.written.clone(),
            rooms: now.rooms,
            own_pages: now.own_pages.clone(),
            theme: now.deck.theme.into(),
            agents_problem: now.agents_problem.clone(),
            in_call: now.call.is_some(),
        }
    }

    /// Makes a new link. The old one stops working at once, and everyone who came with it is cut off.
    pub fn renew_link(&self) {
        match new_key(&self.home.join("data")) {
            Ok(key) => {
                self.key.send_replace(key);
                log("made a new link, and cut off every phone");
            }
            Err(error) => {
                log(format!("could not save a new link: {error}"));
                self.now().deck_problem = Some("Couldn't make a new link, because it can't be saved here.".into());
            }
        }
    }

    pub fn approve(&self, id: &str, approve: bool) {
        let mut now = self.now();
        let saved = if approve {
            // Only a network the laptop is on, which is the one the person was asked about.
            let Some(network) = now.networks.iter().find(|network| network.id == id).cloned() else { return };
            log(format!("approved \"{}\"", network.name));
            now.approved.add(&network)
        } else {
            log(format!("no longer approved: \"{}\"", now.approved.names.get(id).cloned().unwrap_or_default()));
            now.approved.remove(id)
        };
        if let Err(error) = saved {
            log(format!("could not save the networks: {error}"));
        }
        drop(now);
        self.look_again();
    }

    /// The firewall may have changed.
    pub fn look_again(&self) {
        self.now().firewall = None;
        self.look_again.notify_one();
    }

    /// Call right before the program ends.
    pub fn finish(&self) {
        if self.now().phones.values().any(|phone| phone.holding) {
            let _ = pc::hold_left(false); // never leave the mouse button down
        }
        listen::finish();
        self.leave_agents();
        log("quit");
    }

    // -------------------------------------------------------------- phone messages

    async fn press(self: Arc<Self>, phone: u64, message: Value) -> Done {
        let index = message["id"].as_u64().unwrap_or(u64::MAX) as usize;
        let action = {
            let now = self.now();
            let same = message["version"].as_str() == Some(&now.deck.version);
            now.deck.buttons.get(index).filter(|_| same).map(|button| button.action.clone())
        };
        match action {
            None => return say("The deck just changed. Try again."),
            Some(Action::Card(_)) => return Ok(()),
            Some(Action::Keys(keys)) => self.laptop.run(move || pc::press_a_moment(&keys)).await?,
            Some(Action::Text(text)) => pc::type_text(&text)?,
            Some(Action::App(app)) => self.laptop.run(move || pc::open_app(&app)).await?,
            Some(Action::Open(target)) => self.laptop.run(move || pc::open_target(&target)).await?,
            Some(Action::Do(what)) => match what.as_str() {
                "call" => self.toggle_call().await?,
                "mute" => self.then_refresh(pc::toggle_mute).await?,
                "mic" => self.then_refresh(pc::toggle_mic).await?,
                "lock" => self.then_refresh(pc::lock).await?,
                _ => self.play_skip(what).await?,
            },
        }
        self.tell(phone, &json!({"t": "done", "id": index}));
        Ok(())
    }

    async fn play_skip(&self, what: String) -> Done {
        let act: fn() -> Done<String> = match what.as_str() {
            "next" => || media::skip(true),
            "previous" => || media::skip(false),
            _ => media::play_pause,
        };
        let result = self.players.run(act).await;
        self.after_music(&what, result).await
    }

    /// Something done to one player.
    async fn music(&self, player: String, what: String, value: i64) -> Done {
        let act = what.clone();
        let result = self.players.run(move || media::act(&player, &act, value)).await;
        self.after_music(&what, result).await
    }

    /// A phone goes on with what plays here.
    async fn hand_over(&self, phone: u64, player: String) -> Done {
        let mut video = self.players.run(move || media::hand_over(&player)).await.map_err(|fault| match fault {
            Fault::Other(error) => {
                log(format!("hand over: {error}"));
                Fault::Say("Couldn't get that video. Try again.".into())
            }
            said => said,
        })?;
        video["t"] = json!("watch");
        self.tell(phone, &video);
        self.refresh().await;
        Ok(())
    }

    async fn find_videos(&self, phone: u64) -> Done {
        let found = self.films.run(|| Ok(videos::find(&pc::video_folders()))).await?;
        let about = |video: &Video| json!({"id": video.id, "name": video.name, "place": video.place, "size": video.size});
        self.tell(phone, &json!({"t": "videos", "all": found.iter().map(about).collect::<Vec<_>>()}));
        self.now().videos = found;
        Ok(())
    }

    /// Shows a coding session on the laptop: its window, and in the app the session itself.
    async fn show_session(&self, phone: u64, pid: u32) -> Done {
        let coding = self.coding.clone();
        let show = move || {
            let found = coding.is_there(pid) && open_apps::bring_process(pid);
            Ok(coding.link(pid).is_some_and(|link| pc::open_target(&link).is_ok()) || found)
        };
        if !self.laptop.run(show).await? {
            return say("Couldn't find its window on the laptop.");
        }
        self.tell(phone, &json!({"t": "note", "text": "Opened on the laptop."}));
        Ok(())
    }

    async fn after_music(&self, what: &str, result: Done<String>) -> Done {
        self.refresh().await;
        if result.is_ok() {
            // Players take a moment to say what they are on now.
            sleep(Duration::from_millis(300)).await;
            self.refresh().await;
        }
        match result {
            Ok(how) => {
                log(format!("{what} pressed: {how}"));
                Ok(())
            }
            Err(Fault::Say(text)) => {
                log(format!("{what} pressed: {text}"));
                say(text)
            }
            Err(Fault::Other(error)) => {
                log(format!("{what}: {error}"));
                say("The player didn't respond. Try again.")
            }
        }
    }

    async fn toggle_call(&self) -> Done {
        let _turn = self.call_turn.lock().await;
        let ending = self.now().call.take();
        if let Some(call) = ending {
            let paused = call.paused.clone();
            self.laptop.run(move || end_call(call)).await?;
            self.refresh().await;
            if let Err(error) = self.players.run(move || media::resume(&paused)).await {
                log(format!("resume: {error:?}"));
                return say("Couldn't resume your music. Press Play.");
            }
            return Ok(());
        }
        let name = self.now().deck.call_output.clone();
        let (call, mut note) = self.laptop.run(move || start_call(&name)).await?;
        self.now().call = Some(call);
        self.refresh().await;
        match self.players.run(media::pause).await {
            Ok((paused, stuck)) => {
                if let Some(call) = &mut self.now().call {
                    call.paused = paused;
                }
                if let Some(player) = stuck.first() {
                    note.get_or_insert(format!("{player} ignored the pause. The rest is ready for your call."));
                }
            }
            Err(error) => {
                log(format!("pause: {error:?}"));
                note.get_or_insert("Couldn't pause your music. The rest is ready for your call.".into());
            }
        }
        self.refresh().await;
        note.map_or(Ok(()), say)
    }

    async fn then_refresh(&self, job: impl FnOnce() -> Done + Send + 'static) -> Done {
        self.laptop.run(job).await?;
        self.refresh().await;
        Ok(())
    }

    /// Drags arrive faster than Windows applies them, so only the newest value counts.
    async fn slide(&self, name: String, value: i32) -> Done {
        if self.now().wanted.insert(name.clone(), value).is_some() {
            return Ok(()); // the one already sliding picks it up
        }
        let mut result = Ok(());
        let mut applied = None;
        loop {
            let value = {
                let mut now = self.now();
                let value = now.wanted.get(&name).copied();
                if value == applied || result.is_err() {
                    now.wanted.remove(&name);
                    break;
                }
                value.unwrap_or_default()
            };
            applied = Some(value);
            let slider = name.clone();
            let apply = move || match slider.strip_prefix("app:") {
                Some(app) => sound::set_app_volume(app, value),
                None if slider == "volume" => pc::set_volume(value),
                None => pc::set_brightness(value),
            };
            result = self.laptop.run(apply).await;
        }
        result?;
        self.refresh().await;
        Ok(())
    }

    /// Runs an action and tells the phone if it failed.
    fn start(self: &Arc<Self>, phone: u64, action: impl Future<Output = Done> + Send + 'static) {
        let deck = self.clone();
        tokio::spawn(async move { deck.report(phone, action.await) });
    }

    fn report(&self, phone: u64, result: Done) {
        let text = match result {
            Ok(()) => return,
            Err(Fault::Say(text)) => text,
            Err(Fault::Other(error)) => {
                log(format!("action failed: {error}"));
                "That didn't work. See log.txt on the laptop.".into()
            }
        };
        self.tell(phone, &json!({"t": "error", "text": text}));
    }

    /// None if the message makes no sense.
    fn handle(self: &Arc<Self>, phone: u64, message: Value) -> Option<()> {
        let deck = self.clone();
        let number = |key: &str| message[key].as_f64().map(|n| n.clamp(-1e6, 1e6) as i32);
        let text = |key: &str| message[key].as_str().map(str::to_string);
        match message["t"].as_str()? {
            "ping" => self.tell(phone, &json!({"t": "pong"})),
            "press" => self.start(phone, deck.press(phone, message)),
            "set" => {
                let (name, value) = (text("k")?, number("v")?.clamp(0, 100));
                if !matches!(name.as_str(), "volume" | "brightness") && !name.starts_with("app:") {
                    return None;
                }
                self.start(phone, async move { deck.slide(name, value).await });
            }
            "output" => {
                let id = text("id")?;
                self.start(phone, async move { deck.then_refresh(move || sound::set_output(&id)).await });
            }
            "appmute" => {
                let id = text("id")?;
                self.start(phone, async move { deck.then_refresh(move || sound::toggle_app_mute(&id)).await });
            }
            "route" => {
                let (id, output) = (text("id")?, message["output"].as_str().map(str::to_string));
                self.start(phone, async move { deck.then_refresh(move || sound::set_app_output(&id, output.as_deref())).await });
            }
            "music" => {
                let (player, what, value) = (text("id")?, text("do")?, message["v"].as_f64().unwrap_or(0.0) as i64);
                if !["play", "next", "previous", "seek", "shuffle", "repeat"].contains(&what.as_str()) {
                    return None;
                }
                self.start(phone, async move { deck.music(player, what, value).await });
            }
            what @ ("session" | "read" | "reply") => {
                // Each of these looks first whether it is a session, and not just any program.
                let pid = text("id")?.parse().ok()?;
                match what {
                    "session" => self.start(phone, async move { deck.show_session(phone, pid).await }),
                    "read" => self.start(phone, async move { deck.read_out(phone, pid).await }),
                    _ => {
                        let words = one_line(&text("text")?)?;
                        self.start(phone, async move { deck.reply(phone, pid, words).await });
                    }
                }
            }
            "answer" => return self.answer(phone, message["id"].as_u64()?, &message),
            "watch" => {
                let player = text("id")?;
                self.start(phone, async move { deck.hand_over(phone, player).await });
            }
            "back" => {
                let (player, at) = (text("id")?, message["at"].as_f64()? as i64);
                self.start(phone, async move {
                    let result = deck.players.run(move || media::take_back(&player, at)).await;
                    deck.after_music("back", result).await
                });
            }
            "videos" => self.start(phone, async move { deck.find_videos(phone).await }),
            "room" => {
                let length = |key: &str| message[key].as_f64().map(|n| n as f32).filter(|n| (0.0..5000.0).contains(n));
                let room = Room { wide: length("w")?, high: length("h")?, sliders: length("sliders")?, gap: length("gap")? };
                if room.wide < 100.0 || room.high - room.sliders < 60.0 {
                    return None;
                }
                self.now().rooms[(room.wide > room.high) as usize] = room;
            }
            "front" => {
                let id = text("id")?;
                self.start(phone, async move { deck.laptop.run(move || open_apps::to_front(&id)).await });
            }
            "mute" => self.start(phone, async move { deck.then_refresh(pc::toggle_mute).await }),
            "call" => self.start(phone, async move { deck.toggle_call().await }),
            "stats" => {
                let on = message["on"].as_bool()?;
                self.now().phones.get_mut(&phone)?.stats = on;
                if on {
                    self.start(phone, async move { deck.measure().await });
                }
            }
            "usage" => {
                let on = message["on"].as_bool()?;
                self.now().phones.get_mut(&phone)?.usage = on;
                if on {
                    let known = self.now().used.clone();
                    if !known.is_null() {
                        self.tell(phone, &known);
                    }
                    self.start(phone, async move { deck.count().await });
                }
            }
            "signin" => {
                self.tell(phone, &json!({"t": "note", "text": "Sign in on the laptop."}));
                self.start(phone, async move { deck.sign_in().await });
            }
            "move" => self.report(phone, pc::move_mouse(number("x")?, number("y")?)),
            "scroll" => self.report(phone, pc::scroll(number("x")?, number("y")?)),
            "click" => match message["b"].as_str()? {
                "left" => self.report(phone, pc::click(false)),
                "right" => self.report(phone, pc::click(true)),
                _ => return None,
            },
            "hold" => {
                let on = message["on"].as_bool()?;
                self.now().phones.get_mut(&phone)?.holding = on;
                self.report(phone, pc::hold_left(on));
            }
            "type" => {
                let typed: String = text("text")?.chars().take(MAX_TYPED).collect();
                let back = number("back")?.clamp(0, MAX_TYPED as i32) as usize;
                self.report(phone, pc::backspace(back).and_then(|()| pc::type_text(&typed)));
            }
            "key" => {
                let combo = text("k")?;
                pc::parse_keys(&combo).ok()?;
                self.report(phone, pc::press(&combo));
            }
            _ => return None,
        }
        Some(())
    }

    // --------------------------------------------------------------- one phone

    async fn talk(self: Arc<Self>, mut socket: WebSocket, from: IpAddr, mut link: Link) {
        let first = [self.deck_message(), stamped(self.current_state().await)];
        for message in first {
            if socket.send(Message::text(message.to_string())).await.is_err() {
                return;
            }
        }
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let (out, mut outgoing) = mpsc::channel(64);
        self.now().phones.insert(id, Phone { out, stats: false, usage: false, holding: false });
        self.get_asked();
        self.tell(id, &self.questions_message());
        log(format!("phone connected from {from}"));
        let mut asking = tokio::time::interval(Duration::from_secs(10));
        let mut heard = Instant::now();
        loop {
            let sending = tokio::select! {
                message = socket.recv() => {
                    let Some(Ok(message)) = message else { break };
                    heard = Instant::now();
                    match message {
                        Message::Text(text) => {
                            let understood = serde_json::from_str(&text).ok().and_then(|text| self.handle(id, text));
                            if understood.is_none() {
                                log("ignored a malformed message");
                            }
                        }
                        Message::Close(_) => break,
                        _ => {}
                    }
                    continue;
                }
                Some(message) = outgoing.recv() => message,
                _ = link.changed() => {
                    let news = Message::text(json!({"t": "renewed"}).to_string());
                    let _ = timeout(Duration::from_secs(1), socket.send(news)).await;
                    break;
                }
                _ = asking.tick() => {
                    if heard.elapsed() > SILENCE {
                        break;
                    }
                    Message::Ping(Bytes::new())
                }
            };
            if !matches!(timeout(Duration::from_secs(5), socket.send(sending)).await, Ok(Ok(()))) {
                break;
            }
        }
        let phone = self.now().phones.remove(&id);
        if phone.is_some_and(|phone| phone.holding) {
            let _ = pc::hold_left(false); // never leave the mouse button down
        }
        log("phone disconnected");
    }
}

impl Deck {
    /// A phone plays the laptop's sound for as long as it says something every second.
    async fn play_for(self: Arc<Self>, mut socket: WebSocket, mut link: Link) {
        log("a phone plays the laptop's sound");
        let (to, mut pieces) = mpsc::channel(25); // half a second
        listen::start(to);
        self.now().listening += 1;
        let (mut heard, mut chose_to_stop) = (Instant::now(), false);
        let mut watching = tokio::time::interval(Duration::from_secs(1));
        loop {
            let piece = tokio::select! {
                message = socket.recv() => match message {
                    Some(Ok(Message::Text(text))) if text.as_str() == "stop" => {
                        chose_to_stop = true;
                        break;
                    }
                    Some(Ok(Message::Close(_)) | Err(_)) | None => break,
                    Some(Ok(_)) => {
                        heard = Instant::now();
                        continue;
                    }
                },
                Some(piece) = pieces.recv() => piece,
                _ = link.changed() => break,
                _ = watching.tick() => {
                    if heard.elapsed() > Duration::from_secs(6) {
                        break;
                    }
                    continue;
                }
            };
            if !matches!(timeout(Duration::from_secs(5), socket.send(Message::Binary(piece.into()))).await, Ok(Ok(()))) {
                break;
            }
        }
        // Like pulled headphones: it must not go on out loud where someone wanted it quiet.
        let is_last = {
            let mut now = self.now();
            now.listening -= 1;
            now.listening == 0
        };
        if !chose_to_stop && is_last && self.players.run(media::pause).await.is_err() {
            log("couldn't pause what a phone listened to");
        }
        drop(pieces); // now the laptop gets its sound back
        log("the laptop plays its sound itself again");
        sleep(Duration::from_millis(300)).await;
        self.refresh().await;
    }
}

/// Takes a question off every phone, however it ended.
struct Ends {
    deck: Arc<Deck>,
    id: u64,
}

impl Drop for Ends {
    fn drop(&mut self) {
        let before = {
            let mut now = self.deck.now();
            let before = now.questions.len();
            now.questions.retain(|question| question.id != self.id);
            before != now.questions.len()
        };
        if before {
            self.deck.broadcast(&self.deck.questions_message(), false);
        }
    }
}

/// With the laptop's own time, so a phone whose clock is off still knows how far a song is.
fn stamped(mut state: Value) -> Value {
    state["now"] = json!(since_1970());
    state
}

/// A message without anything that a terminal could take for a key. None if nothing is left of it.
fn one_line(text: &str) -> Option<String> {
    let plain = text.chars().take(4000).map(|letter| if letter.is_control() { ' ' } else { letter });
    let plain = plain.collect::<String>().trim().to_string();
    (!plain.is_empty()).then_some(plain)
}

/// In milliseconds.
fn since_1970() -> u64 {
    SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default().as_millis() as u64
}

/// Calls and sound to the headphones, mic on. Returns what to put back, and anything worth saying.
fn start_call(name: &str) -> Done<(Call, Option<String>)> {
    let (before, target) = (sound::current_output(), sound::find_output(name));
    if let Some(output) = target.as_ref().or(before.as_ref()) {
        sound::set_output(output)?; // even without headphones, calls should follow the sound
    }
    let mic_was_muted = pc::is_mic_muted();
    if mic_was_muted {
        pc::toggle_mic()?;
    }
    let note = target.is_none().then(|| format!("{name} isn't connected, so the call stays on the current output."));
    Ok((Call { output: before, moved_to: target, mic_was_muted, paused: Vec::new() }, note))
}

/// Puts things back, unless they were changed by hand during the call.
fn end_call(call: Call) -> Done {
    if let (Some(before), Some(moved_to)) = (&call.output, &call.moved_to)
        && before != moved_to
        && sound::current_output().as_ref() == Some(moved_to)
    {
        match sound::set_output(before) {
            Err(Fault::Say(_)) => {} // the earlier output was unplugged
            other => other?,
        }
    }
    if call.mic_was_muted && !pc::is_mic_muted() {
        pc::toggle_mic()?;
    }
    Ok(())
}

// ------------------------------------------------------------------------ http

type Shared = State<Arc<Deck>>;
/// The link someone came with. Changes when it stops working.
type Link = watch::Receiver<String>;
type Answer = Result<Response, Response>;

fn not_found() -> Response {
    StatusCode::NOT_FOUND.into_response()
}

impl Deck {
    /// Compares without giving away how much of a guess was right.
    fn from_phone(&self, key: &str) -> Result<Link, Response> {
        let link = self.key.subscribe();
        let (guess, right) = (key.as_bytes(), link.borrow().clone().into_bytes());
        let mut wrong = guess.len() ^ right.len();
        for (index, letter) in right.iter().enumerate() {
            wrong |= (guess.get(index).copied().unwrap_or(0) ^ letter) as usize;
        }
        if std::hint::black_box(wrong) == 0 {
            return Ok(link);
        }
        let text = "This link is out of date. Open Sidelap on the laptop and scan the code again.";
        Err((StatusCode::NOT_FOUND, text).into_response())
    }

    fn router(self: Arc<Self>) -> Router {
        Router::new()
            .route("/", get(front_page))
            .route(Agent::Claude.path(), post(claude_asks))
            .route(Agent::Codex.path(), post(codex_asks))
            .route("/{key}/", get(deck_page))
            .route("/{key}/ws", get(connect))
            .route("/{key}/listen", get(listen_along))
            .route("/{key}/icon.png", get(home_icon))
            .route("/{key}/app/{icon}", get(app_icon))
            .route("/{key}/mixer/{icon}", get(mixer_icon))
            .route("/{key}/cover/{name}", get(cover_image))
            .route("/{key}/video/{name}", get(video_file))
            .route("/{key}/wallpaper.jpg", get(wallpaper_image))
            .with_state(self)
    }
}

const PAGE_HEADERS: [(header::HeaderName, &str); 3] =
    [(header::CACHE_CONTROL, "no-store"), (header::REFERRER_POLICY, "no-referrer"), (header::X_FRAME_OPTIONS, "DENY")];

async fn front_page(State(deck): Shared) -> Response {
    let text = format!(
        "Sidelap is running on {}.\n\nTo use it on a phone, open Sidelap on the laptop and scan the code.",
        deck.name
    );
    (PAGE_HEADERS, text).into_response()
}

async fn claude_asks(deck: Shared, peer: ConnectInfo<Peer>, asked: HeaderMap, body: Bytes) -> Answer {
    agent_asks(Agent::Claude, deck, peer, asked, body).await
}

async fn codex_asks(deck: Shared, peer: ConnectInfo<Peer>, asked: HeaderMap, body: Bytes) -> Answer {
    agent_asks(Agent::Codex, deck, peer, asked, body).await
}

/// An agent on this laptop, before it does something it needs a yes for. Nothing back means that we have no answer.
async fn agent_asks(agent: Agent, State(deck): Shared, ConnectInfo(peer): ConnectInfo<Peer>, asked: HeaderMap, body: Bytes) -> Answer {
    let is_json = asked.get(header::CONTENT_TYPE).is_some_and(|kind| kind.as_bytes().starts_with(b"application/json"));
    // Nobody else on the network, and no website that is open on the laptop.
    if !peer.0.is_loopback() || asked.contains_key(header::ORIGIN) || !is_json {
        return Err(not_found());
    }
    let question = serde_json::from_slice(&body).map_err(|_| StatusCode::BAD_REQUEST.into_response())?;
    let answer = deck.ask(agent, question).await.map(|answer| answers::in_ascii(&answer)).unwrap_or_default();
    Ok(([(header::CONTENT_TYPE, "application/json")], answer).into_response())
}

async fn deck_page(State(deck): Shared, UrlPath(key): UrlPath<String>) -> Answer {
    deck.from_phone(&key)?;
    // With its theme from the start, so it never shows another one first.
    let theme = |id: &str| format!("data-theme=\"{id}\"");
    let page = PAGE.replacen(&theme(THEMES[0].id), &theme(deck.now().deck.theme), 1);
    // Should text ever end up in the page as a script, it still doesn't run: only those with this number do.
    let mut number = [0; 16];
    host::fill_random(&mut number).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())?;
    let number = hex(&number);
    let page = page.replace("<script>", &format!("<script nonce=\"{number}\">"));
    let rules = format!("script-src 'nonce-{number}'; object-src 'none'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'");
    Ok((PAGE_HEADERS, [(header::CONTENT_SECURITY_POLICY, rules)], axum::response::Html(page)).into_response())
}

async fn home_icon(State(deck): Shared, UrlPath(key): UrlPath<String>) -> Answer {
    deck.from_phone(&key)?;
    Ok(([(header::CONTENT_TYPE, "image/png")], HOME_ICON).into_response())
}

/// Browsers say which page a socket belongs to. Only our own may have one.
fn is_own_page(asked: &HeaderMap) -> bool {
    let Some(page) = asked.get(header::ORIGIN) else { return true };
    let own = asked.get(header::HOST).and_then(|host| host.to_str().ok()).map(|host| format!("http://{host}"));
    own.is_some_and(|own| page.as_bytes().eq_ignore_ascii_case(own.as_bytes()))
}

async fn connect(
    State(deck): Shared,
    UrlPath(key): UrlPath<String>,
    ConnectInfo(peer): ConnectInfo<Peer>,
    asked: HeaderMap,
    upgrade: WebSocketUpgrade,
) -> Answer {
    let link = deck.from_phone(&key)?;
    if !is_own_page(&asked) {
        return Err(StatusCode::FORBIDDEN.into_response());
    }
    Ok(upgrade.max_message_size(64 << 10).on_upgrade(move |socket| deck.talk(socket, peer.0, link)))
}

async fn listen_along(State(deck): Shared, UrlPath(key): UrlPath<String>, asked: HeaderMap, upgrade: WebSocketUpgrade) -> Answer {
    let link = deck.from_phone(&key)?;
    if !listen::WORKS {
        return Err(not_found());
    }
    if !is_own_page(&asked) {
        return Err(StatusCode::FORBIDDEN.into_response());
    }
    Ok(upgrade.max_message_size(1 << 10).on_upgrade(move |socket| deck.play_for(socket, link)))
}

async fn icon(deck: &Deck, id: String, draw: impl FnOnce() -> Option<Vec<u8>> + Send + 'static) -> Answer {
    let kept = deck.now().icons.get(&id).cloned();
    let png = match kept {
        Some(Some(png)) => Some(png),
        _ => {
            let png = deck.laptop.run(move || Ok(draw())).await.unwrap_or(None).map(Bytes::from);
            deck.now().icons.insert(id, png.clone());
            png
        }
    };
    let headers = [(header::CONTENT_TYPE, "image/png"), (header::CACHE_CONTROL, "private, max-age=86400")];
    Ok((headers, png.ok_or_else(not_found)?).into_response())
}

async fn app_icon(State(deck): Shared, UrlPath((key, name)): UrlPath<(String, String)>) -> Answer {
    deck.from_phone(&key)?;
    let index: usize = name.strip_suffix(".png").and_then(|index| index.parse().ok()).ok_or_else(not_found)?;
    let action = deck.now().deck.buttons.get(index).map(|button| button.action.clone());
    let Some(Action::App(app)) = action else { return Err(not_found()) };
    icon(&deck, format!("app {app}"), move || pc::app_icon(&app)).await
}

async fn mixer_icon(State(deck): Shared, UrlPath((key, name)): UrlPath<(String, String)>) -> Answer {
    deck.from_phone(&key)?;
    let app = name.strip_suffix(".png").ok_or_else(not_found)?.to_string();
    if !sound::has_icon(&app) {
        return Err(not_found()); // before keeping anything for a made-up name
    }
    icon(&deck, app.clone(), move || sound::app_icon(&app)).await
}

async fn cover_image(State(deck): Shared, UrlPath((key, name)): UrlPath<(String, String)>) -> Answer {
    deck.from_phone(&key)?;
    let kept = deck.now().covers.iter().find(|(known, ..)| *known == name).cloned();
    let (_, kind, bytes) = kept.ok_or_else(not_found)?;
    let headers = [
        (header::CONTENT_TYPE, kind),
        (header::CACHE_CONTROL, "private, max-age=86400"),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
    ];
    Ok((headers, bytes).into_response())
}

/// One of the person's own videos, or with .jpg a still from it.
async fn video_file(State(deck): Shared, UrlPath((key, name)): UrlPath<(String, String)>, asked: HeaderMap) -> Answer {
    let link = deck.from_phone(&key)?;
    let id = name.strip_suffix(".jpg");
    let known = deck.now().videos.iter().find(|video| video.id == id.unwrap_or(&name)).cloned();
    let video = known.ok_or_else(not_found)?;
    if id.is_none() {
        let part = asked.get(header::RANGE).and_then(|range| range.to_str().ok());
        return Ok(videos::serve(video, part, link).await);
    }
    let still = deck.films.run(move || Ok(pc::video_picture(&video.path))).await.unwrap_or(None);
    let headers = [(header::CONTENT_TYPE, "image/jpeg"), (header::CACHE_CONTROL, "private, max-age=86400")];
    Ok((headers, still.ok_or_else(not_found)?).into_response())
}

/// The laptop's own wallpaper, so the glass has something to sit on.
async fn wallpaper_image(State(deck): Shared, UrlPath(key): UrlPath<String>) -> Answer {
    deck.from_phone(&key)?;
    let path = pc::wallpaper_path().ok_or_else(not_found)?;
    let made_from = (path.clone(), changed_at(Path::new(&path)));
    let kept = deck.now().wallpaper.clone().filter(|(from, _)| *from == made_from);
    let jpeg = match kept {
        Some((_, jpeg)) => jpeg,
        None => {
            let made = tokio::task::spawn_blocking(move || wallpaper::dimmed(&path)).await.unwrap_or(None);
            let jpeg = Bytes::from(made.ok_or_else(not_found)?);
            deck.now().wallpaper = Some((made_from, jpeg.clone()));
            jpeg
        }
    };
    Ok(([(header::CONTENT_TYPE, "image/jpeg"), (header::CACHE_CONTROL, "no-cache")], jpeg).into_response())
}

// ------------------------------------------------------------------- listening

/// One address phones can reach us on. Dropping it cuts off everyone who came in that way.
struct Site {
    task: JoinHandle<()>,
    _open: watch::Sender<()>,
}

impl Site {
    async fn open(deck: Arc<Deck>, address: Ipv4Addr) -> std::io::Result<Self> {
        let listener = TcpListener::bind((address, deck.port)).await?;
        let (open, watching) = watch::channel(());
        let door = Door { listener, watching, guests: Default::default() };
        let service = deck.router().into_make_service_with_connect_info::<Peer>();
        let task = tokio::spawn(async move {
            let _ = axum::serve(door, service).await;
        });
        Ok(Self { task, _open: open })
    }

    async fn close(self) {
        self.task.abort();
        let _ = self.task.await;
    }
}

struct Door {
    listener: TcpListener,
    watching: watch::Receiver<()>,
    guests: Arc<Guests>,
}

/// A phone needs about ten. More than this only helps someone who wants to be in the way.
const MOST: usize = 100;
const MOST_FROM_ONE: usize = 30;
/// How long someone may take to ask for something, and how long a connection may be silent after that.
const TO_ASK: Duration = if cfg!(test) { Duration::from_millis(400) } else { Duration::from_secs(20) };
const TO_GO_ON: Duration = if cfg!(test) { Duration::from_millis(800) } else { Duration::from_secs(90) };

/// How many connections there are from each device.
#[derive(Default)]
struct Guests(Mutex<HashMap<IpAddr, usize>>);

impl Guests {
    /// None if there are too many already.
    fn let_in(self: &Arc<Self>, from: IpAddr) -> Option<Guest> {
        let mut all = self.0.lock().unwrap();
        if all.values().sum::<usize>() >= MOST || all.get(&from).is_some_and(|many| *many >= MOST_FROM_ONE) {
            return None;
        }
        *all.entry(from).or_default() += 1;
        Some(Guest { all: self.clone(), from, came: Instant::now(), was_active: None, still_takes: false, wake: Box::pin(sleep(TO_ASK)) })
    }
}

/// One connection of another device.
struct Guest {
    all: Arc<Guests>,
    from: IpAddr,
    came: Instant,
    /// Since the first answer.
    was_active: Option<Instant>,
    /// It hasn't taken all of the answer yet, as with a paused video.
    still_takes: bool,
    wake: Pin<Box<tokio::time::Sleep>>,
}

impl Guest {
    fn has_overstayed(&mut self, context: &mut Context) -> bool {
        while self.wake.as_mut().poll(context).is_ready() {
            let since = if self.still_takes { Some(Instant::now()) } else { self.was_active };
            let end = since.map_or(self.came + TO_ASK, |at| at + TO_GO_ON);
            if end <= Instant::now() {
                return true;
            }
            self.wake.as_mut().reset(end.into());
        }
        false
    }
}

impl Drop for Guest {
    fn drop(&mut self) {
        let mut all = self.all.0.lock().unwrap();
        if let Some(many) = all.get_mut(&self.from) {
            *many -= 1;
            if *many == 0 {
                all.remove(&self.from);
            }
        }
    }
}

/// Only home networks and hotspots use these, so nobody from the internet gets in.
fn is_nearby(address: IpAddr) -> bool {
    matches!(address, IpAddr::V4(v4) if v4.is_private() || v4.is_loopback() || v4.is_link_local())
}

impl Listener for Door {
    type Io = Line;
    type Addr = SocketAddr;

    async fn accept(&mut self) -> (Line, SocketAddr) {
        loop {
            match self.listener.accept().await {
                Ok((stream, from)) if is_nearby(from.ip()) => {
                    // Programs on the laptop itself may take all the time they need.
                    let guest = match from.ip() {
                        IpAddr::V4(Ipv4Addr::LOCALHOST) => None,
                        other => match self.guests.let_in(other) {
                            None => continue,
                            guest => guest,
                        },
                    };
                    let _ = stream.set_nodelay(true);
                    let mut watching = self.watching.clone();
                    let cut = Box::pin(async move { while watching.changed().await.is_ok() {} });
                    return (Line { stream, cut: Some(cut), guest }, from);
                }
                Ok(_) => {}
                Err(_) => sleep(Duration::from_millis(500)).await,
            }
        }
    }

    fn local_addr(&self) -> std::io::Result<SocketAddr> {
        self.listener.local_addr()
    }
}

/// A connection that ends when its site closes.
struct Line {
    stream: TcpStream,
    /// Finishes when the site closes. None once it has.
    cut: Option<Pin<Box<dyn Future<Output = ()> + Send>>>,
    /// None for the laptop itself.
    guest: Option<Guest>,
}

impl Line {
    fn check(&mut self, context: &mut Context) -> std::io::Result<()> {
        if let Some(cut) = &mut self.cut
            && cut.as_mut().poll(context).is_pending()
            && !self.guest.as_mut().is_some_and(|guest| guest.has_overstayed(context))
        {
            return Ok(());
        }
        self.cut = None;
        Err(std::io::ErrorKind::ConnectionAborted.into())
    }

    /// Something went through. Before the first answer, only asking for something counts.
    fn goes_on(&mut self, is_answer: bool) {
        if let Some(guest) = &mut self.guest
            && (is_answer || guest.was_active.is_some())
        {
            guest.was_active = Some(Instant::now());
        }
    }
}

impl AsyncRead for Line {
    fn poll_read(mut self: Pin<&mut Self>, context: &mut Context, buffer: &mut ReadBuf) -> Poll<std::io::Result<()>> {
        self.check(context)?;
        let read = Pin::new(&mut self.stream).poll_read(context, buffer);
        if read.is_ready() {
            self.goes_on(false);
        }
        read
    }
}

impl AsyncWrite for Line {
    fn poll_write(mut self: Pin<&mut Self>, context: &mut Context, data: &[u8]) -> Poll<std::io::Result<usize>> {
        self.check(context)?;
        let written = Pin::new(&mut self.stream).poll_write(context, data);
        if let Some(guest) = &mut self.guest {
            guest.still_takes = written.is_pending();
        }
        if written.is_ready() {
            self.goes_on(true);
        }
        written
    }

    fn poll_flush(mut self: Pin<&mut Self>, context: &mut Context) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.stream).poll_flush(context)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, context: &mut Context) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.stream).poll_shutdown(context)
    }
}

/// Who is calling.
#[derive(Clone)]
struct Peer(IpAddr);

impl Connected<IncomingStream<'_, Door>> for Peer {
    fn connect_info(stream: IncomingStream<'_, Door>) -> Self {
        Peer(stream.remote_addr().ip())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    const HOME: Ipv4Addr = Ipv4Addr::new(127, 0, 0, 2);
    const CAFE: Ipv4Addr = Ipv4Addr::new(127, 0, 0, 3);

    fn network(id: &str, address: Ipv4Addr) -> Network {
        Network { id: id.into(), name: format!("{id} Wi-Fi"), address }
    }

    fn deck(port: u16) -> Arc<Deck> {
        let home = std::env::temp_dir().join(format!("sidelap_test_{}_{port}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        Deck::new(home, port).unwrap()
    }

    fn done(deck: Arc<Deck>) {
        std::fs::remove_dir_all(&deck.home).unwrap();
    }

    async fn ask(address: Ipv4Addr, deck: &Deck, path: &str, more: &str) -> Option<(TcpStream, String)> {
        let connecting = timeout(Duration::from_millis(400), TcpStream::connect((address, deck.port)));
        let mut stream = connecting.await.ok()?.ok()?;
        let request = format!("GET {path} HTTP/1.1\r\nHost: deck\r\n{more}\r\n");
        stream.write_all(request.as_bytes()).await.ok()?;
        let (mut answer, mut part) = (String::new(), vec![0; 4096]);
        loop {
            let length = timeout(Duration::from_secs(5), stream.read(&mut part)).await.ok()?.ok()?;
            answer.push_str(&String::from_utf8_lossy(&part[..length]));
            // What it sends may come in several parts.
            let missing = answer.split_once("\r\n\r\n").is_none_or(|(head, body)| {
                let head = head.to_lowercase();
                let size = head.lines().find_map(|line| line.strip_prefix("content-length: ")?.parse().ok());
                body.len() < size.unwrap_or(0)
            });
            if length == 0 || !missing {
                return Some((stream, answer));
            }
        }
    }

    const SOCKET: &str = "Connection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Version: 13\r\n\
                          Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n";

    /// Connects as a phone, and waits until it has been told how things are. That can take a while on a busy computer.
    async fn phone(deck: &Deck) -> TcpStream {
        let (mut stream, mut heard) = ask(HOME, deck, &format!("/{}/ws", deck.key()), SOCKET).await.unwrap();
        assert!(heard.starts_with("HTTP/1.1 101"), "{heard}");
        let mut part = vec![0; 65536];
        while !heard.contains(r#""t":"state""#) {
            let length = timeout(Duration::from_secs(20), stream.read(&mut part)).await.unwrap().unwrap();
            assert!(length > 0, "cut off too early");
            heard.push_str(&String::from_utf8_lossy(&part[..length]));
        }
        stream
    }

    /// Waits for the other side to end the connection.
    async fn is_cut(stream: &mut TcpStream) -> bool {
        let mut rest = vec![0; 65536];
        let end = async { while matches!(stream.read(&mut rest).await, Ok(length) if length > 0) {} };
        timeout(Duration::from_secs(2), end).await.is_ok()
    }

    #[tokio::test]
    async fn phones_get_only_videos_they_were_told_about() {
        let deck = deck(18775);
        std::fs::write(deck.home.join("Trip.mp4"), (0..=255).collect::<Vec<u8>>()).unwrap();
        deck.follow(vec![network("home", HOME)]).await;
        deck.approve("home", true);
        deck.follow(vec![network("home", HOME)]).await;
        let found = videos::find(std::slice::from_ref(&deck.home));
        let film = format!("/{}/video/{}", deck.key(), found[0].id);
        let get = async |path: &str, more: &str| ask(HOME, &deck, path, more).await.unwrap().1;
        assert!(get(&film, "").await.starts_with("HTTP/1.1 404"), "nobody was told about it yet");
        deck.now().videos = found;
        let part = get(&film, "Range: bytes=65-67\r\n").await.to_lowercase();
        assert!(part.starts_with("http/1.1 206") && part.contains("content-range: bytes 65-67/256") && part.ends_with("abc"), "{part}");
        assert!(part.contains("content-length: 3") && part.contains("video/mp4"), "{part}");
        assert!(get(&film, "Range: bytes=256-\r\n").await.starts_with("HTTP/1.1 416"));
        assert!(get(&film, "").await.contains("content-length: 256"));
        let wrong = format!("/{}/video/{}", "x".repeat(deck.key().len()), deck.now().videos[0].id);
        assert!(get(&wrong, "").await.starts_with("HTTP/1.1 404"));
        deck.follow(vec![]).await;
        done(deck);
    }

    #[tokio::test]
    async fn a_new_link_cuts_off_everyone_with_the_old_one() {
        let deck = deck(18779);
        std::fs::write(deck.home.join("Trip.mp4"), vec![7; 30 << 20]).unwrap();
        deck.follow(vec![network("home", HOME)]).await;
        deck.approve("home", true);
        deck.follow(vec![network("home", HOME)]).await;
        let old = deck.key();
        deck.now().videos = videos::find(std::slice::from_ref(&deck.home));
        let film = format!("/{old}/video/{}", deck.now().videos[0].id);
        let mut watching = TcpStream::connect((HOME, deck.port)).await.unwrap();
        watching.write_all(format!("GET {film} HTTP/1.1\r\nHost: deck\r\n\r\n").as_bytes()).await.unwrap();
        let mut connected = phone(&deck).await;
        deck.renew_link();
        assert!(deck.key() != old && deck.key().len() == 14 && deck.phone_url().contains(&deck.key()));
        assert_eq!(load_key(&deck.home.join("data")).unwrap(), deck.key());
        assert!(is_cut(&mut connected).await && is_cut(&mut watching).await);
        for path in [format!("/{old}/"), film] {
            assert!(ask(HOME, &deck, &path, "").await.unwrap().1.starts_with("HTTP/1.1 404"));
        }
        assert!(ask(HOME, &deck, &format!("/{old}/ws"), SOCKET).await.unwrap().1.starts_with("HTTP/1.1 404"));
        phone(&deck).await;
        deck.follow(vec![]).await;
        done(deck);
    }

    #[tokio::test]
    async fn only_our_own_page_gets_a_socket() {
        let deck = deck(18777);
        let site = Site::open(deck.clone(), HOME).await.unwrap();
        let path = format!("/{}/ws", deck.key());
        let try_as = async |origin: &str| ask(HOME, &deck, &path, &format!("{SOCKET}Origin: {origin}\r\n")).await.unwrap().1[9..12].to_string();
        assert_eq!(try_as("http://deck").await, "101");
        for other in ["http://evil.example", "https://deck", "http://deck:1", "null"] {
            assert_eq!(try_as(other).await, "403", "{other}");
        }
        // The page's own scripts run, and no others. Each time with another number.
        let page = async || ask(HOME, &deck, &format!("/{}/", deck.key()), "").await.unwrap().1;
        let number = |page: &str| page.split_once("script-src 'nonce-").unwrap().1.split_once('\'').unwrap().0.to_string();
        let (one, other) = (page().await, page().await);
        assert!(one.matches("<script").count() == 2 && one.matches(&format!("<script nonce=\"{}\">", number(&one))).count() == 2);
        assert_ne!(number(&one), number(&other));
        site.close().await;
        done(deck);
    }

    #[tokio::test]
    async fn nobody_can_keep_others_out() {
        let deck = deck(18778);
        let site = Site::open(deck.clone(), HOME).await.unwrap();
        let come = async |last: u8| {
            let socket = tokio::net::TcpSocket::new_v4().unwrap();
            socket.bind((Ipv4Addr::new(127, 0, 0, last), 0).into()).unwrap();
            socket.connect((HOME, deck.port).into()).await.unwrap()
        };
        // From one device, only so many at once.
        let mut many = Vec::new();
        for _ in 0..MOST_FROM_ONE + 1 {
            many.push(come(50).await);
        }
        assert!(is_cut(&mut many.pop().unwrap()).await, "one too many");
        // Someone else still gets in, and is answered.
        let mut other = come(51).await;
        other.write_all(b"GET / HTTP/1.1\r\nHost: deck\r\n\r\n").await.unwrap();
        let mut part = vec![0; 4096];
        assert!(timeout(Duration::from_secs(2), other.read(&mut part)).await.unwrap().unwrap() > 0);
        // Who asks for nothing has to go, and so does who stays without a word. That makes room again.
        assert!(is_cut(&mut many[0]).await && is_cut(&mut many[MOST_FROM_ONE - 1]).await);
        assert!(is_cut(&mut other).await);
        drop(many);
        let mut again = come(50).await;
        again.write_all(b"GET / HTTP/1.1\r\nHost: deck\r\n\r\n").await.unwrap();
        assert!(timeout(Duration::from_secs(2), again.read(&mut part)).await.unwrap().unwrap() > 0);
        // Programs on the laptop may take their time, as coding agents do.
        let mut own = TcpStream::connect((HOME, deck.port)).await.unwrap();
        assert!(!is_cut(&mut own).await);
        site.close().await;
        done(deck);
    }

    #[tokio::test]
    async fn only_approved_networks_can_reach_it() {
        let deck = deck(18766);
        let page = format!("/{}/", deck.key());
        // Not approved: nothing is listening at all.
        deck.follow(vec![network("home", HOME)]).await;
        assert!(ask(HOME, &deck, &page, "").await.is_none());
        // Approving a network the laptop isn't on does nothing.
        deck.approve("cafe", true);
        assert!(deck.now().approved.names.is_empty());
        // Approved: the page opens.
        deck.approve("home", true);
        deck.follow(vec![network("home", HOME)]).await;
        let (mut idle, answer) = ask(HOME, &deck, &page, "").await.unwrap();
        assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
        assert!(answer.contains("no-store") && answer.contains("DENY") && answer.contains("no-referrer"));
        // A phone is connected when the laptop moves to a café: it is cut off, and so are idle connections.
        let mut connected = phone(&deck).await;
        deck.follow(vec![network("cafe", CAFE)]).await;
        assert!(is_cut(&mut connected).await && is_cut(&mut idle).await);
        assert!(ask(HOME, &deck, &page, "").await.is_none());
        assert!(ask(CAFE, &deck, &page, "").await.is_none());
        // A café that hands out the same address as home is still a different network.
        deck.follow(vec![network("home", HOME)]).await;
        let mut connected = phone(&deck).await;
        deck.follow(vec![network("cafe", HOME)]).await;
        assert!(is_cut(&mut connected).await);
        assert!(ask(HOME, &deck, &page, "").await.is_none());
        // Not knowing where we are counts as not approved.
        deck.follow(vec![network("home", HOME)]).await;
        assert!(ask(HOME, &deck, &page, "").await.is_some());
        deck.follow(vec![]).await;
        assert!(ask(HOME, &deck, &page, "").await.is_none());
        // Taking approval back cuts phones off too, and both choices are remembered.
        deck.follow(vec![network("home", HOME)]).await;
        let mut connected = phone(&deck).await;
        let file = deck.home.join("data").join("networks.json");
        assert!(Approved::open(&file).has(&network("home", HOME)));
        deck.approve("home", false);
        deck.follow(vec![network("home", HOME)]).await;
        assert!(is_cut(&mut connected).await);
        assert!(ask(HOME, &deck, &page, "").await.is_none());
        assert!(!Approved::open(&file).has(&network("home", HOME)));
        done(deck);
    }

    #[test]
    fn a_reply_is_only_words() {
        assert_eq!(one_line(" Yes,\r\n\u{1b}[A go on\u{3} 🎉 ").unwrap(), "Yes,   [A go on  🎉");
        assert_eq!(one_line("\r\n\t"), None);
        assert_eq!(one_line(&"a".repeat(9000)).unwrap().len(), 4000);
    }

    #[tokio::test]
    async fn coding_agents_wait_for_a_phone() {
        let deck = deck(18776);
        let site = Site::open(deck.clone(), Ipv4Addr::LOCALHOST).await.unwrap();
        let question = json!({
            "hook_event_name": "PermissionRequest", "session_id": "none", "cwd": "/home/me/shop",
            "tool_name": "Bash", "tool_input": {"command": "ls"},
        });
        let ask = async |path: &str, more: &str| {
            let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, deck.port)).await.unwrap();
            let text = question.to_string();
            let request = format!("POST {path} HTTP/1.1\r\nHost: deck\r\nContent-Length: {}\r\n{more}\r\n{text}", text.len());
            stream.write_all(request.as_bytes()).await.unwrap();
            stream
        };
        let send = async |more: &str| ask("/claude", more).await;
        let heard = async |mut stream: TcpStream| {
            let mut answer = vec![0; 4096];
            let length = timeout(Duration::from_secs(9), stream.read(&mut answer)).await.unwrap().unwrap();
            String::from_utf8_lossy(&answer[..length]).into_owned()
        };
        let until = async |many: usize| {
            for _ in 0..100 {
                if deck.now().questions.len() == many {
                    return;
                }
                sleep(Duration::from_millis(50)).await;
            }
            panic!("still not {many} questions");
        };
        // Websites that are open on the laptop can't ask anything.
        let json = "Content-Type: application/json\r\n";
        for wrong in ["Content-Type: text/plain\r\n", &format!("{json}Origin: https://example.com\r\n")] {
            assert!(heard(send(wrong).await).await.starts_with("HTTP/1.1 404"));
        }
        let (out, mut told) = mpsc::channel(64);
        deck.now().phones.insert(7, Phone { out, stats: false, usage: false, holding: false });
        let asking = send(json).await;
        until(1).await;
        let Some(Message::Text(news)) = told.recv().await else { panic!("the phone was not told") };
        let news: Value = serde_json::from_str(&news).unwrap();
        assert_eq!((&news["all"][0]["name"], &news["all"][0]["title"]), (&json!("shop"), &json!("Run this?")));
        let id = news["all"][0]["id"].as_u64().unwrap();
        assert!(deck.answer(7, id, &json!({"yes": "maybe"})).is_none() && deck.now().questions.len() == 1);
        deck.answer(7, id, &json!({"yes": false})).unwrap();
        let answer = heard(asking).await;
        assert!(answer.starts_with("HTTP/1.1 200") && answer.contains(r#""behavior":"deny""#), "{answer}");
        until(0).await;
        // Answered on the laptop: Claude Code hangs up, and the question leaves the phone.
        let asking = send(json).await;
        until(1).await;
        drop(asking);
        until(0).await;
        deck.answer(7, id, &json!({"yes": true})).unwrap(); // too late, which is no mistake
        // Something that runs by itself is not held up while there is no phone.
        deck.now().phones.clear();
        let answer = heard(send(json).await).await;
        assert!(answer.starts_with("HTTP/1.1 200") && answer.contains("content-length: 0"), "{answer}");
        // Codex asks on the laptop only after us, so without a phone it goes on at once.
        assert!(heard(ask("/codex", "").await).await.starts_with("HTTP/1.1 404"));
        let before = Instant::now();
        assert!(heard(ask("/codex", json).await).await.contains("content-length: 0"));
        assert!(before.elapsed() < Duration::from_secs(1));
        let (out, _told) = mpsc::channel(64);
        deck.now().phones.insert(8, Phone { out, stats: false, usage: false, holding: false });
        let asking = ask("/codex", json).await;
        until(1).await;
        let card = deck.now().questions[0].card.clone();
        assert_eq!(card["agent"], "Codex");
        let id = card["id"].as_u64().unwrap();
        deck.answer(8, id, &json!({"yes": false, "say": "né"})).unwrap();
        let answer = heard(asking).await;
        assert!(answer.contains(r"on their phone: n\u00e9"), "{answer}");
        site.close().await;
        done(deck);
    }

    #[tokio::test]
    async fn the_link_is_the_only_way_in() {
        let deck = deck(18767);
        let site = Site::open(deck.clone(), Ipv4Addr::LOCALHOST).await.unwrap();
        let key = deck.key();
        let nearly = format!("{}{}", &key[..13], if key.ends_with('a') { 'b' } else { 'a' });
        let longer = format!("{key}a");
        for wrong in [nearly.as_str(), longer.as_str(), &key[..13], "x", &key.to_uppercase()] {
            for file in ["", "ws", "icon.png", "app/0.png", "mixer/system.png", "cover/0", "wallpaper.jpg"] {
                let (_, answer) = ask(Ipv4Addr::LOCALHOST, &deck, &format!("/{wrong}/{file}"), SOCKET).await.unwrap();
                assert!(answer.starts_with("HTTP/1.1 404"), "{file}: {answer}");
            }
        }
        for missing in ["app/0.png", "app/x.png", "mixer/nothing.png", "cover/nothing", "../data/key.txt", "%2e%2e/data/key.txt"] {
            let (_, answer) = ask(Ipv4Addr::LOCALHOST, &deck, &format!("/{key}/{missing}"), "").await.unwrap();
            assert!(answer.starts_with("HTTP/1.1 404"), "{missing}: {answer}");
        }
        // The front page must not give the key away.
        let (_, answer) = ask(Ipv4Addr::LOCALHOST, &deck, "/", "").await.unwrap();
        assert!(answer.starts_with("HTTP/1.1 200") && !answer.contains(&key));
        site.close().await;
        done(deck);
    }

    #[test]
    fn only_nearby_devices_are_let_in() {
        for (address, nearby) in [
            ("172.20.10.1", true), ("192.168.1.5", true), ("10.0.0.7", true), ("127.0.0.1", true), ("169.254.3.4", true),
            ("8.8.8.8", false), ("172.32.0.1", false), ("100.64.0.1", false), ("::1", false),
        ] {
            assert_eq!(is_nearby(address.parse().unwrap()), nearby, "{address}");
        }
    }

    #[test]
    fn a_key_is_made_once_and_kept() {
        let deck = deck(18768);
        assert!(deck.key().len() == 14 && deck.key().bytes().all(|letter| KEY_LETTERS.contains(&letter)));
        assert_eq!(load_key(&deck.home.join("data")).unwrap(), deck.key());
        done(deck);
    }
}
