//! Looks for a newer version now and then, and puts it in place when the person asks for it.

use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use ureq::Agent;
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};

use crate::host;
use crate::journal::log;
use crate::news::{Download, KEY, News, hex};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
const NEWS: &str = "https://raw.githubusercontent.com/Inderdeep-Singh02/control-deck/main/update.txt";
/// Where people can download it by hand.
pub const PAGE: &str = "https://github.com/Inderdeep-Singh02/control-deck/releases";

/// The laptop may not be online yet right after it starts.
const FIRST: Duration = Duration::from_secs(20);
const AGAIN: Duration = Duration::from_secs(12 * 60 * 60);
const AFTER_TROUBLE: Duration = Duration::from_secs(30 * 60);

/// What the window says about it.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub enum Update {
    Ready(String),
    /// How much of it is here, in percent.
    Coming(u8),
    /// And why.
    Failed(String),
}

pub struct Updates {
    data: PathBuf,
    found: Mutex<(Option<Update>, Option<News>)>,
}

impl Updates {
    /// `tell` shows the person a message, once per version.
    pub fn watch(home: &Path, wanted: impl Fn() -> bool + Send + 'static, tell: impl Fn(&str) + Send + 'static) -> Arc<Self> {
        let me = Arc::new(Self { data: home.join("data"), found: Default::default() });
        let watching = me.clone();
        std::thread::spawn(move || {
            std::thread::sleep(FIRST);
            let mut last_trouble = String::new();
            loop {
                let mut pause = AGAIN;
                if wanted() {
                    match look() {
                        Ok(news) => watching.heard(news, &tell),
                        Err(error) => {
                            if error != last_trouble {
                                log(format!("could not look for updates: {error}"));
                                last_trouble = error;
                            }
                            pause = AFTER_TROUBLE;
                        }
                    }
                }
                std::thread::sleep(pause);
            }
        });
        me
    }

    fn heard(&self, news: News, tell: impl Fn(&str)) {
        let mut found = self.found.lock().unwrap();
        if !news.is_newer_than(VERSION) || news.file().is_none() || matches!(found.0, Some(Update::Coming(_))) {
            return;
        }
        let version = news.version.clone();
        *found = (Some(Update::Ready(version.clone())), Some(news));
        drop(found);
        let told = self.data.join("told-about-update");
        if std::fs::read_to_string(&told).unwrap_or_default() != version {
            log(format!("version {version} is out"));
            tell(&format!("Version {version} is out"));
            let _ = std::fs::write(told, version);
        }
    }

    pub fn state(&self) -> Option<Update> {
        self.found.lock().unwrap().0.clone()
    }

    fn say(&self, update: Update) {
        self.found.lock().unwrap().0 = Some(update);
    }

    /// Downloads and installs it, then starts the new version and quits.
    pub fn install(self: &Arc<Self>) {
        let mut found = self.found.lock().unwrap();
        let (Some(Update::Ready(_)), Some(news)) = &*found else { return };
        let news = news.clone();
        found.0 = Some(Update::Coming(0));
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
        .user_agent("Control Deck");
    config.build().into()
}

fn look() -> Result<News, String> {
    let mut answer = agent(Duration::from_secs(40)).get(NEWS).call().map_err(|error| error.to_string())?;
    let text = answer.body_mut().with_config().limit(10_000).read_to_string().map_err(|error| error.to_string())?;
    News::read(&text, KEY).ok_or_else(|| "the answer isn't from the publisher".into())
}

/// Only succeeds if it is exactly the file that was announced.
fn fetch(address: &str, what: &Download, to: &Path, progress: impl Fn(u8)) -> Result<(), String> {
    let trouble = |error: &dyn std::fmt::Display| format!("The download stopped: {error}");
    let mut answer = agent(Duration::from_secs(20 * 60)).get(address).call().map_err(|error| trouble(&error))?;
    let mut from = answer.body_mut().with_config().limit(what.size + 1).reader();
    let mut file = File::create(to).map_err(|error| format!("It can't be saved here: {error}"))?;
    let (mut hasher, mut size, mut part) = (Sha256::new(), 0, vec![0; 1 << 16]);
    loop {
        let length = from.read(&mut part).map_err(|error| trouble(&error))?;
        if length == 0 {
            break;
        }
        file.write_all(&part[..length]).map_err(|error| format!("It can't be saved here: {error}"))?;
        hasher.update(&part[..length]);
        size += length as u64;
        progress((size * 100 / what.size.max(1)).min(100) as u8);
    }
    if size != what.size || hex(&hasher.finalize()) != what.sha256 {
        return Err("The download isn't what was announced, so it wasn't used.".into());
    }
    file.sync_all().map_err(|error| format!("It can't be saved here: {error}"))
}
