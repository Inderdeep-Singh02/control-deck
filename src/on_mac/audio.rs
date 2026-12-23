//! Reading and changing what CoreAudio knows about devices.

use std::collections::HashMap;
use std::ptr::{NonNull, null};
use std::sync::Mutex;

use objc2_core_audio::*;
use objc2_core_foundation::{CFRetained, CFString};

pub type Object = AudioObjectID;

/// The object that lists all others.
pub const SYSTEM: Object = kAudioObjectSystemObject as Object;
pub const ANY: u32 = kAudioObjectPropertyScopeGlobal;
pub const OUTPUT: u32 = kAudioObjectPropertyScopeOutput;
pub const INPUT: u32 = kAudioObjectPropertyScopeInput;
/// One volume for all channels, which is what the Mac's own volume keys change. From AudioToolbox.
const MAIN_VOLUME: u32 = u32::from_be_bytes(*b"vmvc");

// Devices only know MAIN_VOLUME in programs that have AudioToolbox loaded.
#[link(name = "AudioToolbox", kind = "framework")]
unsafe extern "C" {}

/// The kinds of numbers used here.
pub trait Number: Copy + Default {}
impl Number for u32 {}
impl Number for f32 {}

fn address(selector: u32, scope: u32, channel: u32) -> AudioObjectPropertyAddress {
    AudioObjectPropertyAddress { mSelector: selector, mScope: scope, mElement: channel }
}

fn read_channel<T: Number>(object: Object, selector: u32, scope: u32, channel: u32) -> Option<T> {
    let (mut address, mut value, mut size) = (address(selector, scope, channel), T::default(), size_of::<T>() as u32);
    // CoreAudio never writes more than `size` bytes.
    let status = unsafe {
        AudioObjectGetPropertyData(
            object,
            NonNull::from(&mut address),
            0,
            null(),
            NonNull::from(&mut size),
            NonNull::from(&mut value).cast(),
        )
    };
    (status == 0 && size as usize == size_of::<T>()).then_some(value)
}

pub fn read<T: Number>(object: Object, selector: u32, scope: u32) -> Option<T> {
    read_channel(object, selector, scope, kAudioObjectPropertyElementMain)
}

/// For properties that hold a list of objects.
pub fn read_list(object: Object, selector: u32, scope: u32) -> Vec<Object> {
    let mut address = address(selector, scope, kAudioObjectPropertyElementMain);
    let mut size = 0u32;
    unsafe {
        let place = NonNull::from(&mut address);
        if AudioObjectGetPropertyDataSize(object, place, 0, null(), NonNull::from(&mut size)) != 0 || size == 0 {
            return Vec::new();
        }
        let mut list = vec![0; size as usize / size_of::<Object>()];
        let room = NonNull::new_unchecked(list.as_mut_ptr()).cast();
        if AudioObjectGetPropertyData(object, place, 0, null(), NonNull::from(&mut size), room) != 0 {
            return Vec::new();
        }
        list.truncate(size as usize / size_of::<Object>()); // one may have gone in the meantime
        list
    }
}

/// For properties that hold a text.
pub fn read_text(object: Object, selector: u32) -> Option<String> {
    let mut address = address(selector, ANY, kAudioObjectPropertyElementMain);
    let (mut text, mut size) = (None::<NonNull<CFString>>, size_of::<usize>() as u32);
    unsafe {
        let room = NonNull::from(&mut text).cast();
        let status =
            AudioObjectGetPropertyData(object, NonNull::from(&mut address), 0, null(), NonNull::from(&mut size), room);
        // The text is ours to release.
        text.filter(|_| status == 0).map(|text| CFRetained::from_raw(text).to_string())
    }
}

fn write_channel<T: Number>(object: Object, selector: u32, scope: u32, channel: u32, mut value: T) -> bool {
    let (mut address, mut allowed) = (address(selector, scope, channel), 0u8);
    unsafe {
        let place = NonNull::from(&mut address);
        AudioObjectIsPropertySettable(object, place, NonNull::from(&mut allowed)) == 0
            && allowed != 0
            && AudioObjectSetPropertyData(
                object,
                place,
                0,
                null(),
                size_of::<T>() as u32,
                NonNull::from(&mut value).cast(),
            ) == 0
    }
}

pub fn write<T: Number>(object: Object, selector: u32, scope: u32, value: T) -> bool {
    write_channel(object, selector, scope, kAudioObjectPropertyElementMain, value)
}

// ------------------------------------------------------------------- volume

/// What is playing now.
pub fn speakers() -> Option<Object> {
    read(SYSTEM, kAudioHardwarePropertyDefaultOutputDevice, ANY).filter(|&device| device != kAudioObjectUnknown)
}

pub fn microphone() -> Option<Object> {
    read(SYSTEM, kAudioHardwarePropertyDefaultInputDevice, ANY).filter(|&device| device != kAudioObjectUnknown)
}

/// From 0 to 1. None for a device without a volume, such as many monitors.
pub fn volume(device: Object, side: u32) -> Option<f32> {
    let single = || read(device, MAIN_VOLUME, side).or_else(|| read(device, kAudioDevicePropertyVolumeScalar, side));
    single().or_else(|| {
        let channels = [1, 2].map(|channel| read_channel(device, kAudioDevicePropertyVolumeScalar, side, channel));
        channels.into_iter().flatten().reduce(f32::max)
    })
}

/// Returns whether the device took it.
pub fn set_volume(device: Object, side: u32, level: f32) -> bool {
    write(device, MAIN_VOLUME, side, level)
        || write(device, kAudioDevicePropertyVolumeScalar, side, level)
        || [1, 2]
            .map(|channel| write_channel(device, kAudioDevicePropertyVolumeScalar, side, channel, level))
            .contains(&true)
}

/// Many microphones can't be muted, only turned all the way down. This is what they were at before.
static BEFORE_MUTE: Mutex<Option<HashMap<(Object, u32), f32>>> = Mutex::new(None);

pub fn is_muted(device: Object, side: u32) -> bool {
    match read::<u32>(device, kAudioDevicePropertyMute, side) {
        Some(muted) => muted != 0,
        None => volume(device, side) == Some(0.0),
    }
}

/// Returns whether the device took it.
pub fn set_muted(device: Object, side: u32, muted: bool) -> bool {
    if write(device, kAudioDevicePropertyMute, side, muted as u32) {
        return true;
    }
    let mut kept = BEFORE_MUTE.lock().unwrap();
    let kept = kept.get_or_insert_default();
    let level = if muted {
        if let Some(level) = volume(device, side).filter(|&level| level > 0.0) {
            kept.insert((device, side), level);
        }
        0.0
    } else {
        kept.remove(&(device, side)).unwrap_or(0.75)
    };
    set_volume(device, side, level)
}
