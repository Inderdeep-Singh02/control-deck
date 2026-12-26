//! Sound outputs. macOS has no volume per app, so there is no mixer.

use std::collections::BTreeMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Mutex;

use objc2_core_audio::*;
use serde_json::{Value, json};

use super::media::no_mixer;
use super::{audio, pc};
use crate::fault::{Done, say};

struct Output {
    device: audio::Object,
    /// Stays the same when it is plugged in again.
    id: String,
    name: String,
    kind: &'static str,
}

/// The connected outputs that System Settings would offer.
fn outputs() -> Vec<Output> {
    let describe = |device: audio::Object| {
        let has_output = !audio::read_list(device, kAudioDevicePropertyStreams, audio::OUTPUT).is_empty();
        let offered = audio::read::<u32>(device, kAudioDevicePropertyDeviceCanBeDefaultDevice, audio::OUTPUT) != Some(0);
        let hidden = audio::read::<u32>(device, kAudioDevicePropertyIsHidden, audio::ANY) == Some(1);
        if !has_output || !offered || hidden {
            return None;
        }
        let name = audio::read_text(device, kAudioObjectPropertyName)?;
        let transport = audio::read(device, kAudioDevicePropertyTransportType, audio::ANY).unwrap_or_default();
        let source = audio::read(device, kAudioDevicePropertyDataSource, audio::OUTPUT).unwrap_or_default();
        let kind = kind_of(&name, transport, source);
        Some(Output { device, id: audio::read_text(device, kAudioDevicePropertyDeviceUID)?, name, kind })
    };
    let every = audio::read_list(audio::SYSTEM, kAudioHardwarePropertyDevices, audio::ANY);
    every.into_iter().filter_map(describe).collect()
}

#[allow(non_upper_case_globals)]
fn kind_of(name: &str, transport: u32, source: u32) -> &'static str {
    const HEADPHONE_JACK: u32 = u32::from_be_bytes(*b"hdpn");
    let name = name.to_lowercase();
    let sounds_like = |words: &[&str]| words.iter().any(|word| name.contains(word));
    match transport {
        _ if source == HEADPHONE_JACK || sounds_like(&["headphone", "headset", "airpods", "buds"]) => "headphones",
        _ if sounds_like(&["speaker"]) => "speakers",
        kAudioDeviceTransportTypeBluetooth | kAudioDeviceTransportTypeBluetoothLE => "headphones",
        kAudioDeviceTransportTypeHDMI | kAudioDeviceTransportTypeDisplayPort => "monitor",
        _ => "speakers",
    }
}

/// The outputs to offer. Calls always go where everything else goes, hence the null.
pub fn read_outputs(hidden: &[String]) -> Done<(Value, Value)> {
    let active = audio::speakers();
    let is_hidden = |output: &Output| hidden.iter().any(|h| output.name.to_lowercase().contains(&h.to_lowercase()));
    let every = outputs();
    let shown = every.iter().filter(|output| Some(output.device) == active || !is_hidden(output));
    let list = shown.map(|output| {
        json!({"id": output.id, "name": output.name, "kind": output.kind, "active": Some(output.device) == active})
    });
    Ok((list.collect(), Value::Null))
}

pub fn current_output() -> Option<String> {
    audio::read_text(audio::speakers()?, kAudioDevicePropertyDeviceUID)
}

pub fn set_output(id: &str) -> Done {
    let Some(output) = outputs().into_iter().find(|output| output.id == id) else {
        return say("That output isn't connected any more.");
    };
    // Alerts too, so they can't drift apart.
    audio::write(audio::SYSTEM, kAudioHardwarePropertyDefaultSystemOutputDevice, audio::ANY, output.device);
    if audio::write(audio::SYSTEM, kAudioHardwarePropertyDefaultOutputDevice, audio::ANY, output.device) {
        return Ok(());
    }
    say("The Mac wouldn't switch to that output.")
}

/// The connected output whose name starts with this, or None. "Headphones" finds any.
pub fn find_output(name: &str) -> Option<String> {
    let name = name.to_lowercase();
    let mut every = outputs();
    let place = every.iter().position(|output| output.name.to_lowercase() == name);
    let place = place.or_else(|| every.iter().position(|output| output.name.to_lowercase().starts_with(&name)));
    let place = place.or_else(|| every.iter().position(|output| name == "headphones" && output.kind == "headphones"))?;
    Some(every.swap_remove(place).id)
}

// --------------------------------------------------------------------- mixer

/// Null tells the phone not to show a mixer.
pub fn read_apps(_hidden: &[String]) -> Done<Value> {
    Ok(Value::Null)
}

pub fn set_app_volume(_app_id: &str, _percent: i32) -> Done {
    no_mixer()
}

pub fn set_app_output(_app_id: &str, _output: Option<&str>) -> Done {
    no_mixer()
}

pub fn toggle_app_mute(_app_id: &str) -> Done {
    no_mixer()
}

// ---------------------------------------------------- icons for the Stats page

/// {what the phone calls it: where the app is}
static ICONS: Mutex<BTreeMap<String, String>> = Mutex::new(BTreeMap::new());

/// Lets phones ask for the icon of the app at this place, by the name this returns.
pub fn offer_icon(app: &str) -> String {
    let mut hasher = DefaultHasher::new(); // the same every time, so phones can keep icons
    app.hash(&mut hasher);
    let id = format!("{:016x}", hasher.finish());
    ICONS.lock().unwrap().insert(id.clone(), app.into());
    id
}

pub fn has_icon(id: &str) -> bool {
    ICONS.lock().unwrap().contains_key(id)
}

pub fn app_icon(id: &str) -> Option<Vec<u8>> {
    let place = ICONS.lock().unwrap().get(id).cloned()?;
    pc::icon_at(&place)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outputs_get_the_right_picture() {
        let kind = |name: &str, transport| kind_of(name, transport, 0);
        assert_eq!(kind("MacBook Air Speakers", kAudioDeviceTransportTypeBuiltIn), "speakers");
        assert_eq!(kind("External Headphones", kAudioDeviceTransportTypeBuiltIn), "headphones");
        assert_eq!(kind("Sam's AirPods", kAudioDeviceTransportTypeBluetooth), "headphones");
        assert_eq!(kind("Kitchen Speaker", kAudioDeviceTransportTypeBluetooth), "speakers");
        assert_eq!(kind("G27q-30", kAudioDeviceTransportTypeDisplayPort), "monitor");
    }

    #[test]
    fn this_laptop_has_outputs_or_says_so() {
        let (outputs, elsewhere) = read_outputs(&[]).unwrap();
        println!("{outputs}");
        assert!(outputs.is_array() && elsewhere.is_null());
        // Choosing the one that is on changes nothing, and must work.
        if let Some(output) = current_output() {
            set_output(&output).unwrap();
            assert_eq!(current_output().unwrap(), output);
        }
        assert!(set_output("nothing like it").is_err());
    }
}
