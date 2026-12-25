//! Play, pause and skip.
//!
//! macOS no longer tells programs what is playing. So this presses the same keys a keyboard has, which
//! macOS passes on to whatever played last, and listens for which apps are making sound.

use objc2_core_audio::*;
use serde_json::{Value, json};

use super::{audio, pc, private};
use crate::fault::{Done, say};

/// There is only one player as far as we can tell.
pub type Id = usize;

/// Apps that are playing and not listening. One that does both is a call.
///
/// Most apps keep their sound open for some time after they pause, so a yes can be a little old.
pub fn is_playing() -> Done<bool> {
    let yes = |app: audio::Object, what: u32| audio::read::<u32>(app, what, audio::ANY) == Some(1);
    let apps = audio::read_list(audio::SYSTEM, kAudioHardwarePropertyProcessObjectList, audio::ANY);
    if !apps.is_empty() {
        let plays = |&app: &audio::Object| {
            yes(app, kAudioProcessPropertyIsRunningOutput) && !yes(app, kAudioProcessPropertyIsRunningInput)
        };
        return Ok(apps.iter().any(plays));
    }
    // Before macOS 14.2 it only says whether the speakers are in use at all.
    Ok(audio::speakers().is_some_and(|speakers| yes(speakers, kAudioDevicePropertyDeviceIsRunningSomewhere)))
}

pub struct Cover {
    pub name: String,
    pub kind: &'static str,
    pub bytes: Vec<u8>,
}

/// One player without a name or a song, because macOS keeps those to itself.
pub fn read() -> Done<(Vec<Value>, Vec<Cover>)> {
    Ok((vec![json!({"id": "0", "playing": is_playing()?, "next": true, "previous": true})], Vec::new()))
}

pub fn act(_id: &str, what: &str, _value: i64) -> Done<String> {
    match what {
        "play" => play_pause(),
        "next" | "previous" => skip(what == "next"),
        _ => say("Macs don't let other apps do that."),
    }
}

/// Returns what paused, for resume, and the names of any that wouldn't.
pub fn pause() -> Done<(Vec<Id>, Vec<String>)> {
    if !is_playing()? {
        return Ok((Vec::new(), Vec::new()));
    }
    if !private::play(false) {
        pc::press("playpause")?;
    }
    Ok((vec![0], Vec::new()))
}

pub fn resume(paused: &[Id]) -> Done {
    // Without anything to go on with, macOS would open Music.
    if paused.is_empty() || private::play(true) {
        return Ok(());
    }
    pc::press("playpause")
}

/// Returns a line for the log.
pub fn play_pause() -> Done<String> {
    pc::press("playpause")?;
    Ok("pressed the media key".into())
}

pub fn skip(forward: bool) -> Done<String> {
    pc::press(if forward { "nexttrack" } else { "previoustrack" })?;
    Ok("pressed the media key".into())
}

/// Without knowing what plays, there is nothing to hand over.
pub fn hand_over(_id: &str) -> Done<Value> {
    say("Macs don't tell other apps what is playing.")
}

pub fn take_back(_id: &str, _at: i64) -> Done<String> {
    say("Macs don't tell other apps what is playing.")
}

/// Macs have no volume per app, and so no mixer.
pub fn no_mixer<T>() -> Done<T> {
    say("Macs only have one volume for all apps.")
}

#[cfg(test)]
mod tests {
    #[test]
    fn listening_works() {
        println!("playing: {:?}", super::is_playing().unwrap());
    }
}
