//! update.txt: which version is the newest, signed by the person who publishes Sidelap.
//!
//! The first line is a signature of the second. Only the publisher's own computer has the key to make
//! one, so nobody else can send out an update, not even from the page the updates are on.
//! Also used by examples/publish.rs.

use ed25519_compact::{KeyPair, PublicKey, Signature};
use serde::{Deserialize, Serialize};

/// Fits the signatures of the publisher and of nobody else.
pub const KEY: &str = "d6d37f87557ce613735f199a1ed2b1159404102dc8d837fba71c6157bff70d15";

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct News {
    pub version: String,
    pub windows: Download,
    pub mac: Download,
    /// What is new in it, as written in docs/whats-new.md. Versions up to 0.4.0 were announced without.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub notes: String,
}

/// Every Sidelap up to 0.4.0 stops reading here, and would never hear of a version again.
pub const LONGEST: u64 = 10_000;

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct Download {
    /// 0 if there is none for this kind of computer.
    pub size: u64,
    pub sha256: String,
}

impl News {
    /// None unless the owner of `key` wrote it.
    pub fn read(text: &str, key: &str) -> Option<Self> {
        let (signature, news) = text.split_once('\n')?;
        let news = news.trim();
        let signature = Signature::from_slice(&from_hex(signature.trim())?).ok()?;
        PublicKey::from_slice(&from_hex(key)?).ok()?.verify(news, &signature).ok()?;
        let news: Self = serde_json::from_str(news).ok()?;
        numbers(&news.version).map(|_| news)
    }

    #[allow(dead_code)] // the app itself only reads
    pub fn sign(&self, keys: &KeyPair) -> String {
        let news = serde_json::to_string(self).expect("plain text");
        format!("{}\n{news}\n", hex(keys.sk.sign(&news, None).as_ref()))
    }

    pub fn is_newer_than(&self, version: &str) -> bool {
        numbers(&self.version) > numbers(version)
    }

    /// The file for this kind of computer, if this version has one.
    #[allow(dead_code)] // publishing needs both
    pub fn file(&self) -> Option<&Download> {
        let file = if cfg!(target_os = "macos") { &self.mac } else { &self.windows };
        (file.size > 0).then_some(file)
    }
}

/// "1.10.0" is newer than "1.9.0", which plain text would get wrong.
fn numbers(version: &str) -> Option<[u32; 3]> {
    let parts: Result<Vec<u32>, _> = version.split('.').map(str::parse).collect();
    parts.ok()?.try_into().ok()
}

/// The points of a list like docs/whats-new.md, each with its title apart. Leaves out everything else.
pub fn points(notes: &str) -> Vec<(String, String)> {
    let mut points: Vec<String> = Vec::new();
    let mut inside = false;
    for line in notes.lines() {
        if let Some(first) = line.strip_prefix("- ") {
            points.push(first.trim().into());
            inside = true;
        } else if line.starts_with("  ") && inside {
            points.last_mut().unwrap().extend([" ", line.trim()]);
        } else {
            inside = false;
        }
    }
    let plain = |text: &str| text.replace("**", "").replace('`', "").trim().to_string();
    let apart = |point: String| match point.strip_prefix("**").and_then(|rest| rest.split_once("**")) {
        Some((title, rest)) => (plain(title.trim_end_matches(':')), sentence(&plain(rest.trim_start_matches(':')))),
        None => (String::new(), plain(&point)),
    };
    points.into_iter().map(apart).collect()
}

/// What follows a title and a colon, on a line of its own.
fn sentence(text: &str) -> String {
    let mut letters = text.chars();
    letters.next().map_or_else(String::new, |first| first.to_uppercase().chain(letters).collect())
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

pub fn from_hex(text: &str) -> Option<Vec<u8>> {
    let byte = |at| u8::from_str_radix(text.get(at..at + 2)?, 16).ok();
    (0..text.len()).step_by(2).map(byte).collect()
}

#[cfg(test)]
mod tests {
    use ed25519_compact::Seed;

    use super::*;

    #[test]
    fn only_the_publishers_news_counts() {
        let (mine, theirs) = (KeyPair::from_seed(Seed::new([1; 32])), KeyPair::from_seed(Seed::new([2; 32])));
        let key = hex(mine.pk.as_ref());
        let file = |size| Download { size, sha256: "ab".into() };
        let notes = "- **A \"new\" thing:** works.\n- Another\n".to_string();
        let news = News { version: "1.10.0".into(), windows: file(1), mac: file(2), notes };
        let text = news.sign(&mine);
        assert_eq!(News::read(&text, &key), Some(news.clone()));
        assert_eq!(News::read(&text.replace('\n', "\r\n"), &key), Some(news.clone()));

        assert_eq!(News::read(&news.sign(&theirs), &key), None);
        assert_eq!(News::read(&text.replace("1.10.0", "1.11.0"), &key), None);
        assert_eq!(News::read(&text.replace("Another", "Other"), &key), None);
        for broken in ["", "\n", "zz\n{}", "é\né", text.lines().next().unwrap(), text.lines().last().unwrap()] {
            assert_eq!(News::read(broken, &key), None);
        }
        // Signed, but no version. It becomes part of an address, so nothing else may pass.
        assert_eq!(News::read(&News { version: "../1.0".into(), ..news }.sign(&mine), &key), None);
    }

    #[test]
    fn a_version_can_be_for_one_kind_of_computer() {
        let file = |size| Download { size, sha256: "ab".into() };
        let (here, elsewhere) = if cfg!(target_os = "macos") { (0, 5) } else { (5, 0) };
        let news = |windows, mac| News { version: "1.0.0".into(), windows: file(windows), mac: file(mac), notes: String::new() };
        assert_eq!(news(5, 0).file().is_some(), here == 5);
        assert_eq!(news(0, 5).file().is_some(), elsewhere == 5);
        assert_eq!(news(7, 7).file(), Some(&file(7)));
    }

    #[test]
    fn copies_and_news_from_before_the_notes_still_fit() {
        #[derive(Deserialize)]
        struct Before {
            version: String,
            windows: Download,
        }
        let keys = KeyPair::from_seed(Seed::new([1; 32]));
        let file = Download { size: 5, sha256: "ab".into() };
        let with = News { version: "0.5.0".into(), windows: file.clone(), mac: file.clone(), notes: "- One\n".into() };
        let read: Before = serde_json::from_str(with.sign(&keys).lines().last().unwrap()).unwrap();
        assert_eq!((read.version.as_str(), read.windows), ("0.5.0", file));

        let without = News { notes: String::new(), ..with };
        let text = without.sign(&keys);
        assert!(!text.contains("notes"));
        assert_eq!(News::read(&text, &hex(keys.pk.as_ref())), Some(without));
    }

    #[test]
    fn notes_are_read_as_points() {
        let notes = "Hello\n\n- **Sound on your phone:** tap **This phone**, and\r\n  listen.\n- Opens `Sidelap.exe`\n\n  Not this.\nFor Windows.\n";
        let point = |title: &str, text: &str| (title.to_string(), text.to_string());
        let read = [point("Sound on your phone", "Tap This phone, and listen."), point("", "Opens Sidelap.exe")];
        assert_eq!(points(notes), read);
        assert_eq!(points(""), []);
        // Those of this version, which the window shows and publishing sends along.
        let ours = points(include_str!("../docs/whats-new.md"));
        assert!(!ours.is_empty() && ours.iter().all(|(title, text)| !title.is_empty() && !text.is_empty()), "{ours:?}");
        assert!(!ours.iter().any(|(title, text)| (title.clone() + text).contains(['*', '`', '['])), "{ours:?}");
    }

    #[test]
    fn newer_versions_are_recognised() {
        let is_newer = |new: &str, old| {
            let file = Download { size: 0, sha256: String::new() };
            News { version: new.into(), windows: file.clone(), mac: file, notes: String::new() }.is_newer_than(old)
        };
        assert!(is_newer("0.2.0", "0.1.0") && is_newer("0.10.0", "0.9.9") && is_newer("1.0.0", "0.99.99"));
        assert!(!is_newer("0.2.0", "0.2.0") && !is_newer("0.1.9", "0.2.0"));
        assert!(numbers(env!("CARGO_PKG_VERSION")).is_some());
    }
}
