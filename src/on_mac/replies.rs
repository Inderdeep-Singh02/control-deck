//! Sends a message to a coding session as if it was typed there. Not possible on Macs yet.

use crate::fault::{Done, say};
use crate::sessions::Way;

pub const WORKS: bool = false;

pub fn send(_: &Way, _: &str, _: &dyn Fn() -> bool) -> Done {
    say("Replies don't work on a Mac yet.")
}
