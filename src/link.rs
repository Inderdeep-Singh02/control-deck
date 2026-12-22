//! The window runs as its own process (`--window`), so its graphics memory only exists while it is
//! open. The tray process starts it, and the two talk in JSON lines over the window's stdin (tray to
//! window) and stdout (window to tray).

use std::io::{BufRead, BufReader, Write};
use std::os::windows::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::journal::log;
use crate::server::Deck;
use crate::{autostart, pc};

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct NetworkRow {
    pub id: String,
    pub name: String,
    pub connected: bool,
    pub approved: bool,
}

/// Everything the window shows.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct Snapshot {
    /// What the phone opens. Whoever has it can control the laptop, so it never goes in a log.
    pub url: String,
    pub port: u16,
    pub phones: usize,
    pub networks: Vec<NetworkRow>,
    pub blocked: bool,
    pub problem: Option<String>,
    pub deck_problem: Option<String>,
    pub start_with_windows: bool,
}

/// What the person asked for in the window.
#[derive(Serialize, Deserialize, Debug)]
pub enum Wish {
    Approve(String),
    Remove(String),
    LookAgain,
    EditButtons,
    StartWithWindows(bool),
    Quit,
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
    child: Arc<Mutex<Option<Child>>>,
    quit: Arc<dyn Fn() + Send + Sync>,
}

impl WindowProcess {
    pub fn new(deck: Arc<Deck>, quit: impl Fn() + Send + Sync + 'static) -> Self {
        Self { deck, child: Default::default(), quit: Arc::new(quit) }
    }

    pub fn open(&self) {
        let mut slot = self.child.lock().unwrap();
        if let Some(child) = slot.as_mut()
            && matches!(child.try_wait(), Ok(None))
        {
            crate::bring_to_front(child.id());
            return;
        }
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let started = std::env::current_exe().and_then(|program| {
            Command::new(program)
                .arg("--window")
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .creation_flags(CREATE_NO_WINDOW)
                .spawn()
        });
        let mut child = match started {
            Ok(child) => child,
            Err(error) => return log(format!("could not open the window: {error}")),
        };
        crate::allow_in_front(child.id());
        let (mut to, from) = (child.stdin.take().unwrap(), child.stdout.take().unwrap());
        *slot = Some(child);
        drop(slot);

        let deck = self.deck.clone();
        std::thread::spawn(move || {
            let mut last = None;
            let mut quiet = 0;
            loop {
                let now = Snapshot { start_with_windows: autostart::is_on(), ..deck.snapshot() };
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
        });
    }

    fn grant(&self, wish: Wish) {
        match wish {
            Wish::Approve(id) => self.deck.approve(&id, true),
            Wish::Remove(id) => self.deck.approve(&id, false),
            Wish::LookAgain => self.deck.look_again(),
            Wish::EditButtons => {
                let file = self.deck.deck_file();
                pc::let_next_window_in_front();
                if !pc::shell_open(&file.to_string_lossy()) {
                    let _ = Command::new("notepad.exe").arg(file).spawn();
                }
            }
            Wish::StartWithWindows(on) => {
                if let Err(error) = autostart::set(on) {
                    log(format!("could not change Start with Windows: {}", error.message()));
                }
            }
            Wish::Quit => (self.quit)(),
        }
    }
}
