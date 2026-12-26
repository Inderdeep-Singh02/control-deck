//! The window runs as its own process (`--window`), so its graphics memory only exists while it is
//! open. The tray process starts it, and the two talk in JSON lines over the window's stdin (tray to
//! window) and stdout (window to tray).

use std::io::{BufRead, BufReader, Write};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::journal::log;
use crate::server::Deck;
use crate::update::{Known, Updates};
use crate::{autostart, host};

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct NetworkRow {
    pub id: String,
    pub name: String,
    pub connected: bool,
    pub approved: bool,
}

/// How much space a phone has for a page of the Deck, in its own pixels.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug)]
pub struct Room {
    pub wide: f32,
    pub high: f32,
    /// How much of that the sliders across the top take.
    pub sliders: f32,
    pub gap: f32,
}

impl Default for Room {
    /// An everyday iPhone, upright.
    fn default() -> Self {
        Self { wide: 362.0, high: 594.0, sliders: 114.0, gap: 10.0 }
    }
}

impl Room {
    pub const SIDEWAYS: Self = Self { wide: 640.0, high: 318.0, sliders: 58.0, gap: 8.0 };
}

/// Everything the window shows.
#[derive(Serialize, Deserialize, Clone, Default, PartialEq, Debug)]
pub struct Snapshot {
    /// What the phone opens. Whoever has it can control the laptop, so it never goes in a log.
    pub url: String,
    pub port: u16,
    pub phones: usize,
    pub networks: Vec<NetworkRow>,
    pub blocked: bool,
    pub problem: Option<String>,
    pub deck_problem: Option<String>,
    pub starts_by_itself: bool,
    /// The laptop hasn't let us press keys and move the mouse yet. Only Macs ask for that.
    pub needs_access: bool,
    /// As written in deck.json.
    pub pages: Vec<Value>,
    /// The pages the person had before they picked a ready-made layout.
    pub own_pages: Vec<Value>,
    /// The look of the phone's page, by its ID.
    pub theme: String,
    /// The room the last phone had, upright and sideways.
    pub rooms: [Room; 2],
    pub known: Known,
    /// Restarting would forget what to put back after a call, so no updates until then.
    pub in_call: bool,
    /// Why coding agents can't ask phones.
    pub agents_problem: Option<String>,
    /// How often the person asked for the window while it was open.
    pub called: u32,
}

/// What the person asked for in the window.
#[derive(Serialize, Deserialize, Debug)]
pub enum Wish {
    Approve(String),
    Remove(String),
    LookAgain,
    NewLink,
    StartByItself(bool),
    CheckForUpdates,
    Update,
    /// Have the laptop ask whether we may press keys.
    AskForAccess,
    /// All pages as they should be, and those to keep as the person's own.
    Pages(Vec<Value>, Option<Vec<Value>>),
    Theme(String),
}

pub fn write_line<T: Serialize>(to: &mut impl Write, message: &T) -> std::io::Result<()> {
    let mut line = serde_json::to_vec(message)?;
    line.push(b'\n');
    to.write_all(&line)?;
    to.flush()
}

/// Opens the window, or brings the open one to the front.
#[derive(Clone)]
pub struct WindowProcess {
    deck: Arc<Deck>,
    updates: Arc<Updates>,
    child: Arc<Mutex<Option<Child>>>,
    /// Called when the person closes the window.
    closed: Arc<dyn Fn() + Send + Sync>,
    called: Arc<AtomicU32>,
}

impl WindowProcess {
    pub fn new(deck: Arc<Deck>, updates: Arc<Updates>, closed: impl Fn() + Send + Sync + 'static) -> Self {
        Self { deck, updates, child: Default::default(), closed: Arc::new(closed), called: Default::default() }
    }

    pub fn open(&self) {
        self.updates.look_now();
        let mut slot = self.child.lock().unwrap();
        if let Some(child) = slot.as_mut()
            && matches!(child.try_wait(), Ok(None))
        {
            self.called.fetch_add(1, Ordering::Relaxed);
            host::bring_to_front(child.id());
            return;
        }
        let started = std::env::current_exe().and_then(|program| {
            let mut command = Command::new(program);
            command.arg("--window").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
            host::without_console(&mut command).spawn()
        });
        let mut child = match started {
            Ok(child) => child,
            Err(error) => return log(format!("could not open the window: {error}")),
        };
        host::allow_in_front(child.id());
        let (mut to, from) = (child.stdin.take().unwrap(), child.stdout.take().unwrap());
        *slot = Some(child);
        drop(slot);

        let (deck, updates, called) = (self.deck.clone(), self.updates.clone(), self.called.clone());
        std::thread::spawn(move || {
            let mut last = None;
            let mut quiet = 0;
            loop {
                let now = Snapshot {
                    starts_by_itself: autostart::is_on(),
                    needs_access: !host::may_press_keys(),
                    known: updates.known(),
                    called: called.load(Ordering::Relaxed),
                    ..deck.snapshot()
                };
                quiet += 1;
                // Also sent now and then without news: a failed write is how we learn it closed.
                if last.as_ref() != Some(&now) || quiet >= 8 {
                    if write_line(&mut to, &now).is_err() {
                        return;
                    }
                    (last, quiet) = (Some(now), 0);
                }
                std::thread::sleep(Duration::from_millis(250));
            }
        });

        let me = self.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(from).lines().map_while(Result::ok) {
                if let Ok(wish) = serde_json::from_str(&line) {
                    me.grant(wish);
                }
            }
            // It closed. Clean up after it, unless a newer window already took the slot.
            let mut slot = me.child.lock().unwrap();
            if slot.as_mut().is_some_and(|child| matches!(child.try_wait(), Ok(Some(_)))) {
                *slot = None;
            }
            drop(slot);
            (me.closed)();
        });
    }

    fn grant(&self, wish: Wish) {
        match wish {
            Wish::Approve(id) => self.deck.approve(&id, true),
            Wish::Remove(id) => self.deck.approve(&id, false),
            Wish::LookAgain => self.deck.look_again(),
            Wish::NewLink => self.deck.renew_link(),
            Wish::Pages(pages, earlier) => self.deck.change_pages(&pages, earlier),
            Wish::Theme(theme) => self.deck.change_theme(&theme),
            Wish::CheckForUpdates => self.updates.check(),
            Wish::Update if self.deck.is_in_call() => {}
            Wish::Update => self.updates.install(),
            Wish::AskForAccess => host::ask_for_access(),
            Wish::StartByItself(on) => {
                if let Err(error) = autostart::set(on) {
                    log(format!("could not change whether it starts by itself: {error}"));
                }
            }
        }
    }
}
