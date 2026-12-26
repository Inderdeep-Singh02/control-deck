//! The publisher's side of updates. publish.ps1 uses it.
//!
//!   cargo run --example publish -- key
//!       Makes the signing key if there is none yet, and shows the half that goes in src/news.rs.
//!   cargo run --example publish -- sign <version> <Sidelap.exe> [<Sidelap.zip>]
//!       Writes update.txt, which tells every Sidelap that this version is out, and what is new in it
//!       according to docs/whats-new.md. Without the zip, only those on Windows.

use std::path::{Path, PathBuf};

use ed25519_compact::{KeyPair, Seed};
use sha2::{Digest, Sha256};

#[path = "../src/news.rs"]
#[allow(dead_code)]
mod news;

use news::{Download, KEY, LONGEST, News, from_hex, hex, points};

/// Outside the project, so it can't end up on GitHub. The folder still has the app's first name.
fn place() -> PathBuf {
    std::env::home_dir().expect("no home folder").join(".control-deck").join("signing-key.txt")
}

fn keys() -> Option<KeyPair> {
    let text = std::fs::read_to_string(place()).ok()?;
    let seed = Seed::from_slice(&from_hex(text.trim())?).expect("the signing key is damaged");
    Some(KeyPair::from_seed(seed))
}

fn new_keys() -> KeyPair {
    let seed = Seed::generate();
    std::fs::create_dir_all(place().parent().unwrap()).unwrap();
    std::fs::write(place(), hex(seed.as_ref())).unwrap();
    println!("Made {}. Keep a copy somewhere safe: without it nobody gets updates any more.", place().display());
    KeyPair::from_seed(seed)
}

fn describe(file: &str) -> Download {
    let bytes = std::fs::read(Path::new(file)).unwrap_or_else(|error| panic!("{file}: {error}"));
    Download { size: bytes.len() as u64, sha256: hex(&Sha256::digest(&bytes)) }
}

fn main() {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    match arguments.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["key"] => println!("{}", hex(keys().unwrap_or_else(new_keys).pk.as_ref())),
        ["sign", version, windows, ref mac @ ..] if mac.len() < 2 => {
            let keys = keys().expect("there is no signing key on this computer");
            let none = || Download { size: 0, sha256: String::new() };
            let mac = mac.first().map_or_else(none, |mac| describe(mac));
            let notes = std::fs::read_to_string("docs/whats-new.md").expect("docs/whats-new.md");
            assert!(!points(&notes).is_empty(), "docs/whats-new.md has no list of what is new");
            let news = News { version: version.into(), windows: describe(windows), mac, notes };
            let text = news.sign(&keys);
            assert!((text.len() as u64) < LONGEST, "docs/whats-new.md is too long: installed copies could not read update.txt");
            assert_eq!(News::read(&text, KEY), Some(news), "the app would not accept this key or version");
            std::fs::write("update.txt", text).unwrap();
            println!("update.txt now says {version}");
        }
        _ => println!("publish key | publish sign <version> <Sidelap.exe> [<Sidelap.zip>]"),
    }
}
