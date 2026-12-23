//! update.txt: which version is the newest, signed by the person who publishes Control Deck.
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
}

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
        let news = News { version: "1.10.0".into(), windows: file(1), mac: file(2) };
        let text = news.sign(&mine);
        assert_eq!(News::read(&text, &key), Some(news.clone()));
        assert_eq!(News::read(&text.replace('\n', "\r\n"), &key), Some(news.clone()));

        assert_eq!(News::read(&news.sign(&theirs), &key), None);
        assert_eq!(News::read(&text.replace("1.10.0", "1.11.0"), &key), None);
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
        let news = |windows, mac| News { version: "1.0.0".into(), windows: file(windows), mac: file(mac) };
        assert_eq!(news(5, 0).file().is_some(), here == 5);
        assert_eq!(news(0, 5).file().is_some(), elsewhere == 5);
        assert_eq!(news(7, 7).file(), Some(&file(7)));
    }

    #[test]
    fn newer_versions_are_recognised() {
        let is_newer = |new: &str, old| {
            let file = Download { size: 0, sha256: String::new() };
            News { version: new.into(), windows: file.clone(), mac: file }.is_newer_than(old)
        };
        assert!(is_newer("0.2.0", "0.1.0") && is_newer("0.10.0", "0.9.9") && is_newer("1.0.0", "0.99.99"));
        assert!(!is_newer("0.2.0", "0.2.0") && !is_newer("0.1.9", "0.2.0"));
        assert!(numbers(env!("CARGO_PKG_VERSION")).is_some());
    }
}
