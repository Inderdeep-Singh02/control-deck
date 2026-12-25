//! Keys, mouse, volume, mic, brightness, battery, apps and their icons.
//!
//! Pressing keys and moving the mouse only works once the person has allowed it, see
//! host::may_press_keys. Until then macOS ignores them without saying so.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use dispatch2::run_on_main;
use objc2::AnyThread;
use objc2::rc::autoreleasepool;
use objc2_app_kit::{
    NSBitmapImageFileType, NSBitmapImageRep, NSEvent, NSEventModifierFlags, NSEventType, NSScreen, NSWorkspace,
};
use objc2_core_foundation::{CFNumber, CFRetained, CFString, CGPoint};
use objc2_core_graphics::*;
use objc2_core_services::MDItem;
use objc2_foundation::{NSBundle, NSDictionary, NSFileManager, NSPoint, NSRect, NSSize, NSString};
use objc2_io_kit::{IOPSCopyPowerSourcesInfo, IOPSCopyPowerSourcesList, IOPSGetPowerSourceDescription};
use serde_json::{Value, json};

use super::facts::Facts;
use super::{audio, host, layout, private};
use crate::controls::App;
use crate::fault::{Done, Fault, say};

/// Macs let any thread use the rest of this file.
pub fn prepare_thread() {}

pub fn prepare_players_thread() {}

/// Runs one job, then lets go of everything macOS handed out during it.
pub fn tidily<T>(job: impl FnOnce() -> T) -> T {
    autoreleasepool(|_| job())
}

/// What a command prints, or None if it fails.
fn output_of(program: &str, arguments: &[&str]) -> Option<String> {
    let output = Command::new(program).args(arguments).stdin(Stdio::null()).output().ok()?;
    let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
    (output.status.success() && !text.is_empty()).then_some(text)
}

/// The one that works with ".local" behind it.
pub fn laptop_name() -> String {
    let name = output_of("/usr/sbin/scutil", &["--get", "LocalHostName"]);
    name.or_else(|| output_of("/bin/hostname", &["-s"])).unwrap_or_else(|| "localhost".into())
}

// ------------------------------------------------------------ keys and mouse

/// Added to the codes of the keys above the numbers that control sound, which work differently.
const MEDIA: u16 = 0x100;

const KEYS: &[(&str, u16)] = &[
    ("cmd", 0x37), ("win", 0x37), ("ctrl", 0x3B), ("alt", 0x3A), ("option", 0x3A), ("shift", 0x38), ("fn", 0x3F),
    ("enter", 0x24), ("esc", 0x35), ("tab", 0x30), ("space", 0x31), ("backspace", 0x33), ("delete", 0x75),
    ("home", 0x73), ("end", 0x77), ("pageup", 0x74), ("pagedown", 0x79), ("capslock", 0x39),
    ("left", 0x7B), ("right", 0x7C), ("down", 0x7D), ("up", 0x7E),
    ("volumeup", MEDIA), ("volumedown", MEDIA + 1), ("volumemute", MEDIA + 7),
    ("playpause", MEDIA + 16), ("nexttrack", MEDIA + 17), ("previoustrack", MEDIA + 18),
    ("a", 0x00), ("s", 0x01), ("d", 0x02), ("f", 0x03), ("h", 0x04), ("g", 0x05), ("z", 0x06), ("x", 0x07), ("c", 0x08),
    ("v", 0x09), ("b", 0x0B), ("q", 0x0C), ("w", 0x0D), ("e", 0x0E), ("r", 0x0F), ("y", 0x10), ("t", 0x11), ("o", 0x1F),
    ("u", 0x20), ("i", 0x22), ("p", 0x23), ("l", 0x25), ("j", 0x26), ("k", 0x28), ("n", 0x2D), ("m", 0x2E),
    ("1", 0x12), ("2", 0x13), ("3", 0x14), ("4", 0x15), ("5", 0x17), ("6", 0x16), ("7", 0x1A), ("8", 0x1C), ("9", 0x19),
    ("0", 0x1D), ("=", 0x18), ("plus", 0x18), ("-", 0x1B), ("[", 0x21), ("]", 0x1E), ("'", 0x27), (";", 0x29),
    ("\\", 0x2A), (",", 0x2B), ("/", 0x2C), (".", 0x2F), ("`", 0x32),
    ("f1", 0x7A), ("f2", 0x78), ("f3", 0x63), ("f4", 0x76), ("f5", 0x60), ("f6", 0x61), ("f7", 0x62), ("f8", 0x64),
    ("f9", 0x65), ("f10", 0x6D), ("f11", 0x67), ("f12", 0x6F), ("f13", 0x69), ("f14", 0x6B), ("f15", 0x71), ("f16", 0x6A),
    ("f17", 0x40), ("f18", 0x4F), ("f19", 0x50), ("f20", 0x5A),
];

/// "cmd+shift+4" as key codes, or a message naming the part that is wrong.
pub fn parse_keys(combo: &str) -> Result<Vec<u16>, String> {
    let names = combo.to_lowercase().replace(' ', "");
    let code = |name: &str| KEYS.iter().find(|(known, _)| *known == name).map(|(_, code)| *code);
    names
        .split('+')
        .map(|name| code(name).ok_or_else(|| format!("\"{name}\" is not a key I know in \"{combo}\"")))
        .collect()
}

/// What holding this key means for the others.
fn modifier(code: u16) -> CGEventFlags {
    match code {
        0x37 => CGEventFlags::MaskCommand,
        0x3B => CGEventFlags::MaskControl,
        0x3A => CGEventFlags::MaskAlternate,
        0x38 => CGEventFlags::MaskShift,
        0x3F => CGEventFlags::MaskSecondaryFn,
        _ => CGEventFlags::empty(),
    }
}

/// What a real keyboard always sends along with this key. macOS' own shortcuts only react if it is there.
fn always_with(code: u16) -> CGEventFlags {
    match code {
        0x7B..=0x7E => CGEventFlags::MaskSecondaryFn | CGEventFlags::MaskNumericPad,
        0x73..=0x75 | 0x77 | 0x79 => CGEventFlags::MaskSecondaryFn, // Home, Page Up, Delete, End, Page Down
        0x7A | 0x78 | 0x63 | 0x76 | 0x60 | 0x61 | 0x62 | 0x64 | 0x65 | 0x6D | 0x67 | 0x6F | 0x69 | 0x6B | 0x71 | 0x6A
        | 0x40 | 0x4F | 0x50 | 0x5A => CGEventFlags::MaskSecondaryFn, // F1 to F20
        _ => CGEventFlags::empty(),
    }
}

fn allowed() -> Done {
    if host::may_press_keys() {
        return Ok(());
    }
    say("The Mac blocked that. Turn on Sidelap in System Settings > Privacy & Security > Accessibility.")
}

fn send(event: Option<CFRetained<CGEvent>>) -> Done {
    let event = event.ok_or(Fault::Other("could not make an event".into()))?;
    CGEvent::post(CGEventTapLocation::HIDEventTap, Some(&event));
    Ok(())
}

fn key(code: u16, down: bool, held: CGEventFlags) -> Done {
    let event = CGEvent::new_keyboard_event(None, code, down);
    // On the way up they would stick to whatever is pressed next.
    let along = if down { always_with(code) } else { CGEventFlags::empty() };
    CGEvent::set_flags(event.as_deref(), held | along);
    send(event)
}

/// The letter a key has on an American keyboard, which is what the codes above are about.
fn letter_of(code: u16) -> Option<char> {
    let (name, _) = KEYS.iter().find(|(name, theirs)| *theirs == code && name.len() == 1)?;
    name.chars().next().filter(char::is_ascii_lowercase)
}

/// Play, volume and such are not keys to macOS but messages of their own.
fn media_key(number: u16, down: bool) -> Done {
    let state = if down { 0xA } else { 0xB };
    let event = NSEvent::otherEventWithType_location_modifierFlags_timestamp_windowNumber_context_subtype_data1_data2(
        NSEventType::SystemDefined,
        NSPoint::new(0.0, 0.0),
        NSEventModifierFlags::from_bits_retain(state << 8),
        0.0,
        0,
        None,
        8, // NX_SUBTYPE_AUX_CONTROL_BUTTONS
        ((number as isize) << 16) | ((state as isize) << 8),
        -1,
    );
    let event = event.and_then(|event| event.CGEvent()).ok_or(Fault::Other("could not make a media key".into()))?;
    CGEvent::post(CGEventTapLocation::HIDEventTap, Some(&event));
    Ok(())
}

pub fn press(combo: &str) -> Done {
    press_for(combo, Duration::from_millis(10)) // nobody is faster, and some shortcuts miss it otherwise
}

/// As long as a finger would. Games look at the keys once per picture and miss a shorter press.
pub fn press_a_moment(combo: &str) -> Done {
    press_for(combo, Duration::from_millis(45))
}

fn press_for(combo: &str, time: Duration) -> Done {
    let mut codes = parse_keys(combo).map_err(Fault::Other)?;
    allowed()?;
    layout::adjust(&mut codes, letter_of);
    tidily(|| {
        let mut held = CGEventFlags::empty();
        for &code in &codes {
            held |= modifier(code);
            if code >= MEDIA { media_key(code - MEDIA, true)? } else { key(code, true, held)? }
        }
        std::thread::sleep(time);
        for &code in codes.iter().rev() {
            held &= !modifier(code);
            if code >= MEDIA { media_key(code - MEDIA, false)? } else { key(code, false, held)? }
        }
        Ok(())
    })
}

pub fn type_text(text: &str) -> Done {
    if text.is_empty() {
        return Ok(());
    }
    allowed()?;
    for letter in text.replace("\r\n", "\n").chars() {
        let code = match letter {
            '\n' => 0x24,
            '\t' => 0x30,
            _ => 0,
        };
        for down in [true, false] {
            let event = CGEvent::new_keyboard_event(None, code, down);
            CGEvent::set_flags(event.as_deref(), CGEventFlags::empty());
            if code == 0 {
                let mut room = [0u16; 2];
                let units = letter.encode_utf16(&mut room);
                unsafe { CGEvent::keyboard_set_unicode_string(event.as_deref(), units.len() as _, units.as_ptr()) };
            }
            send(event)?;
        }
    }
    Ok(())
}

pub fn backspace(count: usize) -> Done {
    if count > 0 {
        allowed()?;
    }
    for _ in 0..count {
        key(0x33, true, CGEventFlags::empty())?;
        key(0x33, false, CGEventFlags::empty())?;
    }
    Ok(())
}

/// Whether the left button is down, because macOS calls moving with it something else.
static HOLDING: AtomicBool = AtomicBool::new(false);

/// Where we moved the pointer to, and when.
static MOVED: Mutex<Option<(CGPoint, Instant)>> = Mutex::new(None);

fn pointer() -> CGPoint {
    // It takes macOS a moment to act on a move, and until then it gives the old place.
    let moved = MOVED.lock().unwrap().filter(|(_, at)| at.elapsed() < Duration::from_millis(60));
    moved.map_or_else(|| CGEvent::location(CGEvent::new(None).as_deref()), |(place, _)| place)
}

/// The nearest place that is on a screen. macOS would let the pointer wander off.
fn on_screen(to: CGPoint) -> CGPoint {
    let (mut screens, mut count) = ([0; 16], 0);
    unsafe { CGGetActiveDisplayList(16, screens.as_mut_ptr(), &mut count) };
    let nearest = |screen: &CGDirectDisplayID| {
        let area = CGDisplayBounds(*screen);
        CGPoint {
            x: to.x.clamp(area.origin.x, area.origin.x + area.size.width.max(1.0) - 1.0),
            y: to.y.clamp(area.origin.y, area.origin.y + area.size.height.max(1.0) - 1.0),
        }
    };
    let away = |place: &CGPoint| (place.x - to.x).hypot(place.y - to.y);
    screens[..count as usize].iter().map(nearest).min_by(|a, b| away(a).total_cmp(&away(b))).unwrap_or(to)
}

pub fn move_mouse(dx: i32, dy: i32) -> Done {
    allowed()?;
    let from = pointer();
    let to = on_screen(CGPoint { x: from.x + dx as f64, y: from.y + dy as f64 });
    let kind = if HOLDING.load(Ordering::Relaxed) { CGEventType::LeftMouseDragged } else { CGEventType::MouseMoved };
    let event = CGEvent::new_mouse_event(None, kind, to, CGMouseButton::Left);
    CGEvent::set_integer_value_field(event.as_deref(), CGEventField::MouseEventDeltaX, dx as i64);
    CGEvent::set_integer_value_field(event.as_deref(), CGEventField::MouseEventDeltaY, dy as i64);
    send(event)?;
    *MOVED.lock().unwrap() = Some((to, Instant::now()));
    Ok(())
}

/// 120 is one notch of a mouse wheel. Positive dy scrolls up.
pub fn scroll(dx: i32, dy: i32) -> Done {
    allowed()?;
    // In pixels, at about the pace of Windows. A Mac counts sideways the other way around.
    let (across, up) = (-dx * 5 / 6, dy * 5 / 6);
    send(CGEvent::new_scroll_wheel_event2(None, CGScrollEventUnit::Pixel, 2, up, across, 0))
}

struct Click {
    at: Instant,
    place: CGPoint,
    right: bool,
    count: i64,
}

/// macOS leaves it to whoever clicks to say that it is a double-click.
static LAST_CLICK: Mutex<Option<Click>> = Mutex::new(None);

fn count_click(place: CGPoint, right: bool) -> i64 {
    let mut last = LAST_CLICK.lock().unwrap();
    let again = last.as_ref().filter(|last| {
        last.right == right
            && last.at.elapsed() < Duration::from_millis(500)
            && (last.place.x - place.x).hypot(last.place.y - place.y) < 5.0
    });
    let count = again.map_or(1, |last| last.count + 1);
    *last = Some(Click { at: Instant::now(), place, right, count });
    count
}

fn button(kind: CGEventType, right: bool, place: CGPoint, count: i64) -> Done {
    let event = CGEvent::new_mouse_event(None, kind, place, if right { CGMouseButton::Right } else { CGMouseButton::Left });
    CGEvent::set_integer_value_field(event.as_deref(), CGEventField::MouseEventClickState, count);
    send(event)
}

pub fn click(right: bool) -> Done {
    allowed()?;
    let (down, up) = if right {
        (CGEventType::RightMouseDown, CGEventType::RightMouseUp)
    } else {
        (CGEventType::LeftMouseDown, CGEventType::LeftMouseUp)
    };
    let place = pointer();
    let count = count_click(place, right);
    button(down, right, place, count)?;
    button(up, right, place, count)
}

pub fn hold_left(down: bool) -> Done {
    allowed()?;
    HOLDING.store(down, Ordering::Relaxed);
    let kind = if down { CGEventType::LeftMouseDown } else { CGEventType::LeftMouseUp };
    button(kind, false, pointer(), 1)
}

pub fn lock() -> Done {
    if private::lock_screen() { Ok(()) } else { press("ctrl+cmd+q") }
}

// ------------------------------------------------ volume, mic, screen, battery

/// The laptop's own screen, unless it is closed.
fn own_screen() -> Option<CGDirectDisplayID> {
    let (mut screens, mut count) = ([0; 16], 0);
    unsafe { CGGetOnlineDisplayList(16, screens.as_mut_ptr(), &mut count) }; // also while it shows the same as another
    screens[..count as usize].iter().copied().find(|&screen| CGDisplayIsBuiltin(screen))
}

fn brightness() -> Option<i32> {
    Some((private::brightness(own_screen()?)? * 100.0).round() as i32)
}

pub fn set_brightness(percent: i32) -> Done {
    let level = percent.max(1) as f32 / 100.0; // at 0 the screen goes black
    if own_screen().is_some_and(|screen| private::set_brightness(screen, level)) {
        return Ok(());
    }
    say("This screen's brightness can't be changed from here.")
}

fn battery() -> Option<Value> {
    let everything = IOPSCopyPowerSourcesInfo()?;
    let sources = unsafe { IOPSCopyPowerSourcesList(Some(&everything)) }?;
    (0..sources.count()).find_map(|index| {
        // Each entry is only good for asking about it.
        let source = unsafe { sources.value_at_index(index).cast::<objc2_core_foundation::CFType>().as_ref() };
        let facts = unsafe { Facts::new(IOPSGetPowerSourceDescription(Some(&everything), source)?) };
        if facts.text("Type")? != "InternalBattery" {
            return None;
        }
        let percent = facts.number("Current Capacity")? * 100 / facts.number("Max Capacity")?.max(1);
        Some(json!({"percent": percent, "charging": facts.text("Power Source State")? == "AC Power"}))
    })
}

pub fn is_mic_muted() -> bool {
    audio::microphone().is_some_and(|mic| audio::is_muted(mic, audio::INPUT))
}

pub fn read_state() -> Value {
    let speakers = audio::speakers();
    let volume = speakers.and_then(|speakers| audio::volume(speakers, audio::OUTPUT));
    json!({
        "volume": volume.map(|level| (level * 100.0).round() as i32),
        "muted": speakers.is_some_and(|speakers| audio::is_muted(speakers, audio::OUTPUT)),
        "micMuted": is_mic_muted(),
        "brightness": brightness(),
        "battery": battery(),
    })
}

pub fn set_volume(percent: i32) -> Done {
    let Some(speakers) = audio::speakers() else { return say("No speakers or headphones found.") };
    if percent > 0 && audio::is_muted(speakers, audio::OUTPUT) {
        audio::set_muted(speakers, audio::OUTPUT, false);
    }
    if audio::set_volume(speakers, audio::OUTPUT, percent as f32 / 100.0) {
        return Ok(());
    }
    say("This output has no volume of its own. Use its own buttons.")
}

fn toggle(device: audio::Object, side: u32) -> Done {
    if audio::set_muted(device, side, !audio::is_muted(device, side)) {
        return Ok(());
    }
    say("The Mac can't mute this device.")
}

pub fn toggle_mute() -> Done {
    audio::speakers().map_or_else(|| say("No speakers or headphones found."), |it| toggle(it, audio::OUTPUT))
}

pub fn toggle_mic() -> Done {
    audio::microphone().map_or_else(|| say("No microphone found."), |it| toggle(it, audio::INPUT))
}

// ---------------------------------------------------------------------- apps

fn text(text: &str) -> objc2::rc::Retained<NSString> {
    NSString::from_str(text)
}

/// The name Finder shows, in the person's own language.
pub fn name_of(app: &str) -> String {
    let name = NSFileManager::defaultManager().displayNameAtPath(&text(app)).to_string();
    name.strip_suffix(".app").map(str::to_string).unwrap_or(name)
}

/// How often it was opened. Spotlight counts this.
fn times_used(app: &str) -> u64 {
    let read = || unsafe {
        let item = MDItem::new(None, Some(&CFString::from_str(app)))?;
        item.attribute(Some(&CFString::from_str("kMDItemUseCount")))?.downcast::<CFNumber>().ok()?.as_i64()
    };
    read().unwrap_or(0).max(0) as u64
}

/// Every .app in a folder and in the folders right below it.
fn find_apps(folder: &Path, deeper: usize, found: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.extension().is_some_and(|ending| ending == "app") {
            found.push(path);
        } else if deeper > 0 && path.is_dir() {
            find_apps(&path, deeper - 1, found);
        }
    }
}

/// Everything in the Applications folders, by name.
pub fn installed_apps() -> Vec<App> {
    let mut paths = vec![PathBuf::from("/System/Library/CoreServices/Finder.app")];
    let own = std::env::home_dir().unwrap_or_default().join("Applications");
    // Safari has a place of its own.
    let safari = Path::new("/System/Cryptexes/App/System/Applications");
    for folder in [Path::new("/Applications"), Path::new("/System/Applications"), safari, &own] {
        find_apps(folder, 1, &mut paths);
    }
    let mut found = BTreeMap::new();
    for path in paths {
        let path = path.to_string_lossy();
        let bundle = tidily(|| NSBundle::bundleWithPath(&text(&path))?.bundleIdentifier().map(|id| id.to_string()));
        let (id, name) = (bundle.unwrap_or_else(|| path.to_string()), name_of(&path));
        if !name.to_lowercase().starts_with("uninstall") {
            found.entry(id.clone()).or_insert_with(|| App { id, name, used: times_used(&path) });
        }
    }
    let mut found: Vec<App> = found.into_values().collect();
    found.sort_by_key(|app| app.name.to_lowercase());
    found
}

/// Where an app is. Apps without an ID of their own are known by their place.
fn place_of(app_id: &str) -> Option<String> {
    if app_id.starts_with('/') {
        return Path::new(app_id).exists().then(|| app_id.to_string());
    }
    let url = NSWorkspace::sharedWorkspace().URLForApplicationWithBundleIdentifier(&text(app_id))?;
    Some(url.path()?.to_string())
}

/// A PNG of the icon Finder shows for this path, or None.
pub fn icon_at(path: &str) -> Option<Vec<u8>> {
    let icon = NSWorkspace::sharedWorkspace().iconForFile(&text(path));
    let mut size = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(128.0, 128.0));
    let drawn = unsafe { icon.CGImageForProposedRect_context_hints(&mut size, None, None) }?;
    let picture = NSBitmapImageRep::initWithCGImage(NSBitmapImageRep::alloc(), &drawn);
    let png = unsafe { picture.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new()) }?;
    Some(png.to_vec())
}

/// A PNG of an app's own icon, or None.
pub fn app_icon(app_id: &str) -> Option<Vec<u8>> {
    icon_at(&place_of(app_id)?)
}

fn open(target: &str) -> bool {
    // "--" would be taken for a file, so a target that looks like an option is turned down instead.
    !target.starts_with('-') && Command::new("/usr/bin/open").arg(target).status().is_ok_and(|done| done.success())
}

/// If it is already open, this brings its windows back with the one used last in front, also when they
/// are hidden or in the Dock.
pub fn open_app(app_id: &str) -> Done {
    let Some(place) = place_of(app_id) else { return say("That app isn't installed on this laptop.") };
    if open(&place) { Ok(()) } else { say("The Mac couldn't open that app.") }
}

pub fn open_target(target: &str) -> Done {
    let own = || target.strip_prefix("~/").map(|rest| std::env::home_dir().unwrap_or_default().join(rest));
    let full = own().map_or_else(|| target.to_string(), |path| path.to_string_lossy().into_owned());
    if open(&full) { Ok(()) } else { say(format!("Couldn't open {target}")) }
}

/// Where people keep their videos. macOS asks them before the first look into the last two.
pub fn video_folders() -> Vec<std::path::PathBuf> {
    let home = std::env::home_dir().unwrap_or_default();
    ["Movies", "Downloads", "Desktop"].into_iter().map(|folder| home.join(folder)).collect()
}

/// Phones show a sign instead.
pub fn video_picture(_: &std::path::Path) -> Option<Vec<u8>> {
    None
}

// ----------------------------------------------------------------- wallpaper

pub fn wallpaper_path() -> Option<String> {
    const STANDARD: &str = "/System/Library/CoreServices/DefaultDesktop.heic";
    let shown = run_on_main(|main| {
        let url = NSWorkspace::sharedWorkspace().desktopImageURLForScreen(&*NSScreen::mainScreen(main)?)?;
        Some(url.path()?.to_string())
    });
    // It can also be a colour, or a folder of pictures that take turns.
    [shown.as_deref(), Some(STANDARD)].into_iter().flatten().find(|path| Path::new(path).is_file()).map(str::to_string)
}

/// A JPEG copy to use once, because Apple's own wallpapers are in a format we can't read ourselves.
pub fn readable_wallpaper(path: &str) -> Option<String> {
    static COPIES: AtomicU32 = AtomicU32::new(0); // two phones may ask at the same time
    let name = format!("sidelap-{}-{}.jpg", std::process::id(), COPIES.fetch_add(1, Ordering::Relaxed));
    let copy = std::env::temp_dir().join(name).to_string_lossy().into_owned();
    let mut convert = Command::new("/usr/bin/sips");
    convert.args(["-s", "format", "jpeg", path, "--out", &copy]).stdout(Stdio::null()).stderr(Stdio::null());
    convert.status().is_ok_and(|done| done.success()).then_some(copy)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_understood() {
        assert_eq!(parse_keys("cmd+shift+4").unwrap(), [0x37, 0x38, 0x15]);
        assert_eq!(parse_keys("Ctrl + F5").unwrap(), [0x3B, 0x60]);
        assert_eq!(parse_keys("playpause").unwrap(), [MEDIA + 16]);
        for wrong in ["", "cmd+", "f0", "f21", "banana", "é", "ctrl++", "printscreen"] {
            assert!(parse_keys(wrong).is_err(), "{wrong}");
        }
        assert_eq!(parse_keys("cmd+bogus").unwrap_err(), "\"bogus\" is not a key I know in \"cmd+bogus\"");
        // No two keys share a code, except those that are the same key.
        let same = [["cmd", "win"], ["alt", "option"], ["=", "plus"]];
        for (name, code) in KEYS {
            let twin = KEYS.iter().find(|(other, theirs)| other != name && theirs == code);
            assert!(twin.is_none_or(|(other, _)| same.iter().any(|pair| pair.contains(name) && pair.contains(other))), "{name}");
        }
    }

    #[test]
    fn events_can_be_made() {
        tidily(|| {
            assert!(CGEvent::new_keyboard_event(None, 0x24, true).is_some());
            let place = pointer();
            assert!(place.x.is_finite() && place.y.is_finite());
            let far = on_screen(CGPoint { x: 1e7, y: 1e7 });
            assert!(far.x < 1e5 && far.y < 1e5, "{far:?}");
        });
        assert_eq!([1, 2, 3].map(|_| count_click(CGPoint { x: 5.0, y: 5.0 }, false)), [1, 2, 3]);
        assert_eq!(count_click(CGPoint { x: 90.0, y: 5.0 }, false), 1);
    }

    #[test]
    fn the_apps_can_be_read() {
        let apps = installed_apps();
        let finder = apps.iter().find(|app| app.id == "com.apple.finder").unwrap();
        assert!(apps.len() > 20 && !finder.name.is_empty());
        let icon = tidily(|| app_icon("com.apple.finder")).unwrap();
        assert!(image::load_from_memory(&icon).unwrap().width() >= 64);
        assert_eq!(tidily(|| app_icon("nothing.like.it")), None);
    }

    #[test]
    fn this_laptop_can_be_read() {
        let state = tidily(read_state);
        println!("{state}");
        assert!(state["volume"].as_i64().is_none_or(|volume| (0..=100).contains(&volume)));
        assert!(!laptop_name().is_empty() && !laptop_name().contains('.'));
    }

    #[test]
    fn apples_own_wallpaper_can_be_shown() {
        let picture = "/System/Library/CoreServices/DefaultDesktop.heic";
        if Path::new(picture).exists() {
            assert!(crate::wallpaper::dimmed(picture).unwrap().len() > 10_000);
        }
    }
}
