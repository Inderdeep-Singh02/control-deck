//! Playing the laptop's sound on a phone. Macs don't hand out their sound without a driver, so phones aren't offered it.

use tokio::sync::mpsc::Sender;

pub const WORKS: bool = false;

pub fn start(_to: Sender<Vec<u8>>) {}

pub fn recover(_data: &std::path::Path) {}

pub fn finish() {}
