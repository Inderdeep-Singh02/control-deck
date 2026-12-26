//! Looks for a newer version now and then, and puts it in place when the person asks for it.

use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, sync_channel};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use ureq::Agent;
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};

use crate::host;
use crate::journal::log;
use crate::news::{Download, KEY, LONGEST as LONGEST_NEWS, News, hex};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
const NEWS: &str = "https://raw.githubusercontent.com/Inderdeep-Singh02/sidelap/main/update.txt";
/// Where people can download it by hand.
pub const PAGE: &str = "https://github.com/Inderdeep-Singh02/sidelap/releases";

/// It looks when the window opens, and now and then for those who never open it.
const AGAIN: Duration = Duration::from_secs(4 * 60 * 60);
/// The laptop may not be online yet right after it starts. Every further try waits twice as long.
const FIRST: Duration = Duration::from_secs(20);
const LONGEST: Duration = Duration::from_secs(30 * 60);
/// Opening the window over and over doesn't ask over and over.
const REST: Duration = Duration::from_secs(10);
/// What is new in this version.
pub const NOTES: &str = include_str!("../docs/whats-new.md");

/// A download that brings nothing for this long won't go on.
const STANDS_STILL: Duration = Duration::from_secs(60);

/// What the window says about it.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub enum Update {
    Ready(String),
    /// How much of it is here, in percent.
    Coming(u8),
    /// And why.
    Failed(String),
}

/// What came of looking for a newer version the last time.
#[derive(Serialize, Deserialize, Clone, Copy, Default, PartialEq, Debug)]
pub enum Look {
    #[default]
    NotYet,
    Now,
    Done,
    Failed,
}

/// Everything the window should know about versions.
#[derive(Serialize, Deserialize, Clone, Default, PartialEq, Debug)]
pub struct Known {
    pub look: Look,
    pub update: Option<Update>,
    /// The newer version and what is new in it.
    pub newer: Option<(String, String)>,
}

/// Who wants it to look, from the most patient to the least.
#[derive(Clone, Copy, Default, PartialEq, PartialOrd)]
enum Asked {
    #[default]
    Nobody,
    ByOpening,
    ByHand,
}

#[derive(Default)]
struct Found {
    look: Look,
    update: Option<Update>,
    news: Option<News>,
}

pub struct Updates {
    data: PathBuf,
    found: Mutex<Found>,
    asked: Mutex<Asked>,
    asking: Condvar,
}

impl Updates {
    /// `tell` shows the person a message, once per version.
    pub fn watch(home: &Path, wanted: impl Fn() -> bool + Send + 'static, tell: impl Fn(&str) + Send + 'static) -> Arc<Self> {
        let me = Arc::new(Self { data: home.join("data"), found: Default::default(), asked: Default::default(), asking: Default::default() });
        let watching = me.clone();
        std::thread::spawn(move || {
            let mut by_hand = watching.wait(FIRST, Asked::ByOpening);
            let (mut last_trouble, mut next_try) = (String::new(), FIRST);
            loop {
                let mut pause = AGAIN;
                if by_hand || wanted() {
                    watching.found.lock().unwrap().look = Look::Now;
                    match look() {
                        Ok(news) => {
                            watching.heard(news, by_hand, &tell);
                            next_try = FIRST;
                        }
                        Err(error) => {
                            watching.found.lock().unwrap().look = Look::Failed;
                            if error != last_trouble {
                                log(format!("could not look for updates: {error}"));
                                last_trouble = error;
                            }
                            pause = next_try;
                            next_try = (next_try * 2).min(LONGEST);
                        }
                    }
                }
                by_hand = watching.wait(REST, Asked::ByHand) || watching.wait(pause - REST, Asked::ByOpening);
            }
        });
        me
    }

    /// For when the window opens: it should know about a version that came out a minute ago.
    pub fn look_now(&self) {
        self.ask(Asked::ByOpening);
    }

    /// For when somebody asks for it. Looks even if it isn't supposed to do so by itself.
    pub fn check(&self) {
        let mut found = self.found.lock().unwrap();
        // If it is looking already, that answers it.
        if found.look != Look::Now {
            found.look = Look::Now;
            drop(found);
            self.ask(Asked::ByHand);
        }
    }

    fn ask(&self, who: Asked) {
        let mut asked = self.asked.lock().unwrap();
        if who > *asked {
            *asked = who;
        }
        self.asking.notify_one();
    }

    /// Ends early if somebody who can't wait asks, or already has. Returns whether that was by hand.
    fn wait(&self, pause: Duration, for_whom: Asked) -> bool {
        let asked = self.asked.lock().unwrap();
        let (mut asked, _) = self.asking.wait_timeout_while(asked, pause, |asked| *asked < for_whom).unwrap();
        let by_hand = *asked == Asked::ByHand;
        if *asked >= for_whom {
            *asked = Asked::Nobody;
        }
        by_hand
    }

    /// Whoever asked by hand is looking at the answer, so a message would be too much.
    fn heard(&self, news: News, by_hand: bool, tell: impl Fn(&str)) {
        let mut found = self.found.lock().unwrap();
        found.look = Look::Done;
        if !news.is_newer_than(VERSION) || news.file().is_none() || matches!(found.update, Some(Update::Coming(_))) {
            return;
        }
        let version = news.version.clone();
        (found.update, found.news) = (Some(Update::Ready(version.clone())), Some(news));
        drop(found);
        let told = self.data.join("told-about-update");
        if std::fs::read_to_string(&told).unwrap_or_default() != version {
            log(format!("version {version} is out"));
            if !by_hand {
                tell(&format!("Version {version} is out"));
            }
            let _ = std::fs::write(told, version);
        }
    }

    pub fn known(&self) -> Known {
        let found = self.found.lock().unwrap();
        let newer = found.news.as_ref().map(|news| (news.version.clone(), news.notes.clone()));
        Known { look: found.look, update: found.update.clone(), newer }
    }

    fn say(&self, update: Update) {
        self.found.lock().unwrap().update = Some(update);
    }

    /// Downloads and installs it, also after a try that failed, then starts the new version and quits.
    pub fn install(self: &Arc<Self>) {
        let mut found = self.found.lock().unwrap();
        let (Some(Update::Ready(_) | Update::Failed(_)), Some(news)) = (&found.update, found.news.clone()) else { return };
        found.update = Some(Update::Coming(0));
        drop(found);
        let me = self.clone();
        std::thread::spawn(move || {
            log(format!("updating to {}", news.version));
            let spot = host::download_spot();
            let address = format!("{PAGE}/download/v{}/{}", news.version, host::DOWNLOAD);
            let done = news
                .file()
                .ok_or_else(|| "There is none for this computer yet.".to_string())
                .and_then(|what| fetch(&address, what, &spot, |percent| me.say(Update::Coming(percent))))
                .and_then(|()| host::change_to(&spot, &arguments()).map_err(|error| error.to_string()));
            let _ = std::fs::remove_file(&spot);
            match done {
                Ok(()) => host::quit(),
                Err(error) => {
                    log(format!("could not update: {error}"));
                    me.say(Update::Failed(error));
                }
            }
        });
    }
}

/// What the new version is started with: the same as this one, but with its window open.
fn arguments() -> Vec<String> {
    let mut given = std::env::args().skip(1);
    let mut kept = vec!["--after".to_string(), std::process::id().to_string()];
    while let Some(argument) = given.next() {
        match argument.as_str() {
            "--tray" => {}
            "--after" => drop(given.next()),
            _ => kept.push(argument),
        }
    }
    kept
}

fn agent(patience: Duration) -> Agent {
    let secure = TlsConfig::builder().provider(TlsProvider::NativeTls).root_certs(RootCerts::PlatformVerifier).build();
    let config = Agent::config_builder()
        .tls_config(secure)
        .https_only(NEWS.starts_with("https:"))
        .timeout_connect(Some(Duration::from_secs(20)))
        .timeout_global(Some(patience))
        .user_agent("Sidelap");
    config.build().into()
}

/// Something small from elsewhere.
#[cfg(windows)]
pub fn small_file(address: &str, most: u64) -> Result<Vec<u8>, String> {
    let mut answer = agent(Duration::from_secs(10)).get(address).call().map_err(|error| error.to_string())?;
    answer.body_mut().with_config().limit(most).read_to_vec().map_err(|error| error.to_string())
}

fn look() -> Result<News, String> {
    let mut answer = agent(Duration::from_secs(40)).get(NEWS).call().map_err(|error| error.to_string())?;
    let text = answer.body_mut().with_config().limit(LONGEST_NEWS).read_to_string().map_err(|error| error.to_string())?;
    News::read(&text, KEY).ok_or_else(|| "the answer isn't from the publisher".into())
}

/// Reads on a thread of its own, so that whoever waits can give up: a connection that was lost while
/// the laptop slept says nothing. The last part is empty.
fn in_parts(mut from: impl Read + Send + 'static) -> Receiver<std::io::Result<Vec<u8>>> {
    let (give, parts) = sync_channel(4);
    std::thread::spawn(move || {
        loop {
            let mut part = vec![0; 1 << 16];
            let read = from.read(&mut part).map(|length| {
                part.truncate(length);
                part
            });
            let last = read.as_ref().map_or(true, Vec::is_empty);
            if give.send(read).is_err() || last {
                break;
            }
        }
    });
    parts
}

/// Only succeeds if it is exactly the file that was announced.
fn fetch(address: &str, what: &Download, to: &Path, progress: impl Fn(u8)) -> Result<(), String> {
    let trouble = |error: &dyn std::fmt::Display| format!("The download stopped: {error}");
    let answer = agent(Duration::from_secs(20 * 60)).get(address).call().map_err(|error| trouble(&error))?;
    let parts = in_parts(answer.into_body().into_with_config().limit(what.size + 1).reader());
    let mut file = File::create(to).map_err(|error| format!("It can't be saved here: {error}"))?;
    let (mut hasher, mut size) = (Sha256::new(), 0);
    loop {
        let part = parts.recv_timeout(STANDS_STILL).map_err(|_| trouble(&"nothing came for a while"))?;
        let part = part.map_err(|error| trouble(&error))?;
        if part.is_empty() {
            break;
        }
        file.write_all(&part).map_err(|error| format!("It can't be saved here: {error}"))?;
        hasher.update(&part);
        size += part.len() as u64;
        progress((size * 100 / what.size.max(1)).min(100) as u8);
    }
    if size != what.size || hex(&hasher.finalize()) != what.sha256 {
        return Err("The download isn't what was announced, so it wasn't used.".into());
    }
    file.sync_all().map_err(|error| format!("It can't be saved here: {error}"))
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::*;

    fn updates() -> Arc<Updates> {
        Arc::new(Updates { data: PathBuf::new(), found: Default::default(), asked: Default::default(), asking: Default::default() })
    }

    #[test]
    fn a_download_comes_whole_and_never_hangs() {
        let all: Vec<u8> = (0..200_000u32).map(|number| number as u8).collect();
        let parts = in_parts(std::io::Cursor::new(all.clone()));
        let mut got = Vec::new();
        while let Some(part) = Some(parts.recv().unwrap().unwrap()).filter(|part| !part.is_empty()) {
            got.extend(part);
        }
        assert_eq!(got, all);

        struct Silent;
        impl Read for Silent {
            fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
                std::thread::sleep(Duration::from_secs(3));
                Ok(0)
            }
        }
        assert!(in_parts(Silent).recv_timeout(Duration::from_millis(50)).is_err());
    }

    #[test]
    fn asking_ends_the_wait_once() {
        let updates = updates();
        let (asker, start) = (updates.clone(), Instant::now());
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(50));
            asker.look_now();
        });
        assert!(!updates.wait(Duration::from_secs(20), Asked::ByOpening));
        assert!(start.elapsed() < Duration::from_secs(10));

        // Asked while it wasn't waiting.
        updates.look_now();
        assert!(!updates.wait(Duration::from_secs(20), Asked::ByOpening));
        assert!(start.elapsed() < Duration::from_secs(10));

        let start = Instant::now();
        assert!(!updates.wait(Duration::from_millis(80), Asked::ByOpening));
        assert!(start.elapsed() >= Duration::from_millis(80));
    }

    #[test]
    fn asking_by_hand_does_not_have_to_rest() {
        let (updates, long, start) = (updates(), Duration::from_secs(20), Instant::now());
        // Opening the window does, but isn't forgotten.
        updates.look_now();
        assert!(!updates.wait(Duration::from_millis(80), Asked::ByHand));
        assert!(start.elapsed() >= Duration::from_millis(80));
        assert!(!updates.wait(long, Asked::ByOpening));

        updates.check();
        updates.look_now();
        assert!(updates.wait(long, Asked::ByHand));
        assert!(start.elapsed() < Duration::from_secs(10));
        // Clicking again while it looks changes nothing.
        updates.check();
        assert!(!updates.wait(Duration::from_millis(20), Asked::ByHand));
    }

    #[test]
    fn a_newer_version_is_kept_with_what_is_new() {
        let home = std::env::temp_dir().join(format!("sidelap-versions-{}", std::process::id()));
        std::fs::create_dir_all(home.join("data")).unwrap();
        let updates = Updates { data: home.join("data"), found: Default::default(), asked: Default::default(), asking: Default::default() };
        let news = |version: &str| {
            let file = Download { size: 5, sha256: "ab".into() };
            News { version: version.into(), windows: file.clone(), mac: file, notes: "- One".into() }
        };
        updates.check();
        assert_eq!(updates.known().look, Look::Now);
        updates.heard(news(VERSION), true, |_| panic!("nothing to tell"));
        assert_eq!(updates.known(), Known { look: Look::Done, update: None, newer: None });
        updates.heard(news("999.0.0"), true, |_| panic!("they are looking at it"));
        let newer = Some(("999.0.0".to_string(), "- One".to_string()));
        assert_eq!(updates.known(), Known { look: Look::Done, update: Some(Update::Ready("999.0.0".into())), newer });
        let _ = std::fs::remove_dir_all(home);
    }
}
