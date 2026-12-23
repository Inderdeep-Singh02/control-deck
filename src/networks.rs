//! Which networks the deck may be used on. See here.rs for which one the laptop is on.

use std::collections::BTreeMap;
use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq)]
pub struct Network {
    /// The same every time the laptop is on this network, and different for any other.
    pub id: String,
    pub name: String,
    pub address: Ipv4Addr,
}

/// The networks the person has said yes to, kept in a file.
pub struct Approved {
    path: PathBuf,
    /// {network ID: name}
    pub names: BTreeMap<String, String>,
}

impl Approved {
    pub fn open(path: &Path) -> Self {
        let text = std::fs::read_to_string(path).unwrap_or_default();
        // A file we can't read approves nothing.
        Self { path: path.into(), names: serde_json::from_str(&text).unwrap_or_default() }
    }

    pub fn has(&self, network: &Network) -> bool {
        self.names.contains_key(&network.id)
    }

    fn save(&self) -> std::io::Result<()> {
        let temporary = self.path.with_extension("tmp");
        std::fs::write(&temporary, serde_json::to_string_pretty(&self.names)?)?;
        std::fs::rename(&temporary, &self.path)
    }

    pub fn add(&mut self, network: &Network) -> std::io::Result<()> {
        self.names.insert(network.id.clone(), network.name.clone());
        self.save()
    }

    pub fn remove(&mut self, id: &str) -> std::io::Result<()> {
        self.names.remove(id);
        self.save()
    }
}
