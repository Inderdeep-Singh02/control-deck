//! Keys, mouse, volume, mic, brightness, apps and their icons.
//!
//! The keyboard and mouse functions can be called from any thread. The rest uses COM, so call it
//! from the deck's one Windows thread (see worker.rs).

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::c_void;
use std::mem::{size_of, size_of_val};
use std::sync::OnceLock;
use std::time::Duration;

use serde_json::{Value, json};
use windows::Win32::Foundation::{ERROR_MORE_DATA, ERROR_SUCCESS, SIZE};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::*;
use windows::Win32::Storage::FileSystem::QueryDosDeviceW;
use windows::Win32::System::Com::*;
use windows::Win32::System::Environment::ExpandEnvironmentStringsW;
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows::Win32::System::Registry::*;
use windows::Win32::System::Shutdown::LockWorkStation;
use windows::Win32::System::SystemInformation::{ComputerNameDnsHostname, GetComputerNameExW};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::System::Wmi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BSTR, HSTRING, Interface, PCWSTR, PWSTR, w};

use super::open_apps;
use crate::controls::App;
use crate::fault::{Done, Fault, say};

impl From<windows::core::Error> for Fault {
    fn from(error: windows::core::Error) -> Self {
        Fault::Other(format!("{} ({:#010x})", error.message(), error.code().0))
    }
}

/// Takes over a string Windows allocated.
pub fn take_text(text: PWSTR) -> String {
    if text.is_null() {
        return String::new();
    }
    unsafe {
        let copy = String::from_utf16_lossy(text.as_wide());
        CoTaskMemFree(Some(text.0 as _));
        copy
    }
}

pub fn from_wide(text: &[u16]) -> String {
    String::from_utf16_lossy(&text[..text.iter().position(|&c| c == 0).unwrap_or(text.len())])
}

/// Call first on any thread that uses the rest of this file.
pub fn prepare_thread() {
    let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
}

/// The same for the thread that talks to media players.
pub fn prepare_players_thread() {
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
}

/// Runs one job on such a thread, cleaning up after it. Windows needs nothing here.
pub fn tidily<T>(job: impl FnOnce() -> T) -> T {
    job()
}

pub fn laptop_name() -> String {
    let (mut text, mut size) = ([0u16; 256], 256);
    match unsafe { GetComputerNameExW(ComputerNameDnsHostname, Some(PWSTR(text.as_mut_ptr())), &mut size) } {
        Ok(()) => from_wide(&text),
        Err(_) => std::env::var("COMPUTERNAME").unwrap_or_default(),
    }
}

// ------------------------------------------------------------ keys and mouse

const KEYS: &[(&str, u16)] = &[
    ("ctrl", 0x11), ("shift", 0x10), ("alt", 0x12), ("win", 0x5B),
    ("enter", 0x0D), ("esc", 0x1B), ("tab", 0x09), ("space", 0x20), ("backspace", 0x08), ("delete", 0x2E),
    ("insert", 0x2D), ("home", 0x24), ("end", 0x23), ("pageup", 0x21), ("pagedown", 0x22),
    ("left", 0x25), ("up", 0x26), ("right", 0x27), ("down", 0x28),
    ("printscreen", 0x2C), ("pause", 0x13), ("capslock", 0x14), ("menu", 0x5D),
    ("playpause", 0xB3), ("nexttrack", 0xB0), ("previoustrack", 0xB1), ("stop", 0xB2),
    ("volumemute", 0xAD), ("volumedown", 0xAE), ("volumeup", 0xAF),
    (";", 0xBA), ("=", 0xBB), ("plus", 0xBB), (",", 0xBC), ("-", 0xBD), (".", 0xBE), ("/", 0xBF), ("`", 0xC0),
    ("[", 0xDB), ("\\", 0xDC), ("]", 0xDD), ("'", 0xDE),
    ("num0", 0x60), ("num1", 0x61), ("num2", 0x62), ("num3", 0x63), ("num4", 0x64), ("num5", 0x65), ("num6", 0x66),
    ("num7", 0x67), ("num8", 0x68), ("num9", 0x69), ("num*", 0x6A), ("numplus", 0x6B), ("num-", 0x6D), ("num.", 0x6E),
    ("num/", 0x6F), ("numlock", 0x90), ("scrolllock", 0x91),
];
const EXTENDED_KEYS: &[u16] = &[
    0x5B, 0x5D, 0x2E, 0x2D, 0x24, 0x23, 0x21, 0x22, 0x25, 0x26, 0x27, 0x28, 0x2C, 0xB0, 0xB1, 0xB2, 0xB3, 0xAD, 0xAE,
    0xAF, 0x6F, 0x90,
];

fn key_code(name: &str) -> Option<u16> {
    if let Some((_, code)) = KEYS.iter().find(|(known, _)| *known == name) {
        return Some(*code);
    }
    if let &[letter] = name.as_bytes()
        && letter.is_ascii_alphanumeric()
    {
        return Some(letter.to_ascii_uppercase() as u16);
    }
    let number: u16 = name.strip_prefix('f').filter(|n| !n.starts_with(['0', '+']))?.parse().ok()?;
    (1..=24).contains(&number).then_some(0x6F + number)
}

/// "win+shift+s" as key codes, or a message naming the part that is wrong.
pub fn parse_keys(combo: &str) -> Result<Vec<u16>, String> {
    let names = combo.to_lowercase().replace(' ', "");
    names
        .split('+')
        .map(|name| key_code(name).ok_or_else(|| format!("\"{name}\" is not a key I know in \"{combo}\"")))
        .collect()
}

fn key_input(code: u16, scan: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    let ki = KEYBDINPUT { wVk: VIRTUAL_KEY(code), wScan: scan, dwFlags: flags, ..Default::default() };
    INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki } }
}

fn key(code: u16, up: bool) -> INPUT {
    let mut flags = KEYBD_EVENT_FLAGS(0);
    if EXTENDED_KEYS.contains(&code) {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    if up {
        flags |= KEYEVENTF_KEYUP;
    }
    key_input(code, unsafe { MapVirtualKeyW(code as u32, MAPVK_VK_TO_VSC) } as u16, flags)
}

fn mouse(flags: MOUSE_EVENT_FLAGS, dx: i32, dy: i32, data: i32) -> INPUT {
    let mi = MOUSEINPUT { dx, dy, mouseData: data as u32, dwFlags: flags, ..Default::default() };
    INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi } }
}

fn send(inputs: &[INPUT]) -> Done {
    if !inputs.is_empty() && unsafe { SendInput(inputs, size_of::<INPUT>() as i32) } as usize != inputs.len() {
        return say("Windows blocked that. Is the laptop locked?");
    }
    Ok(())
}

pub fn press(combo: &str) -> Done {
    let codes = parse_keys(combo).map_err(Fault::Other)?;
    let down = codes.iter().map(|&code| key(code, false));
    send(&down.chain(codes.iter().rev().map(|&code| key(code, true))).collect::<Vec<_>>())
}

/// As long as a finger would. Games look at the keys once per picture and miss a shorter press.
pub fn press_a_moment(combo: &str) -> Done {
    let codes = parse_keys(combo).map_err(Fault::Other)?;
    send(&codes.iter().map(|&code| key(code, false)).collect::<Vec<_>>())?;
    std::thread::sleep(Duration::from_millis(45));
    send(&codes.iter().rev().map(|&code| key(code, true)).collect::<Vec<_>>())?;
    std::thread::sleep(Duration::from_millis(25)); // or two in a row would look like one
    Ok(())
}

pub fn type_text(text: &str) -> Done {
    let mut inputs = Vec::new();
    for unit in text.replace("\r\n", "\n").encode_utf16() {
        match unit {
            0x0A => inputs.extend([key(0x0D, false), key(0x0D, true)]),
            0x09 => inputs.extend([key(0x09, false), key(0x09, true)]),
            _ => inputs.extend([
                key_input(0, unit, KEYEVENTF_UNICODE),
                key_input(0, unit, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP),
            ]),
        }
    }
    send(&inputs)
}

pub fn backspace(count: usize) -> Done {
    send(&(0..count).flat_map(|_| [key(0x08, false), key(0x08, true)]).collect::<Vec<_>>())
}

pub fn move_mouse(dx: i32, dy: i32) -> Done {
    send(&[mouse(MOUSEEVENTF_MOVE, dx, dy, 0)])
}

/// 120 is one notch of a mouse wheel. Positive dy scrolls up.
pub fn scroll(dx: i32, dy: i32) -> Done {
    let mut inputs = Vec::new();
    if dy != 0 {
        inputs.push(mouse(MOUSEEVENTF_WHEEL, 0, 0, dy));
    }
    if dx != 0 {
        inputs.push(mouse(MOUSEEVENTF_HWHEEL, 0, 0, dx));
    }
    send(&inputs)
}

pub fn click(right: bool) -> Done {
    let (down, up) = if right {
        (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP)
    } else {
        (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP)
    };
    send(&[mouse(down, 0, 0, 0), mouse(up, 0, 0, 0)])
}

pub fn hold_left(down: bool) -> Done {
    send(&[mouse(if down { MOUSEEVENTF_LEFTDOWN } else { MOUSEEVENTF_LEFTUP }, 0, 0, 0)])
}

pub fn lock() -> Done {
    unsafe { LockWorkStation() }.or_else(|_| say("Windows would not lock the laptop."))
}

// ------------------------------------------------------- volume, mic, screen

thread_local! {
    static ENUMERATOR: RefCell<Option<IMMDeviceEnumerator>> = const { RefCell::new(None) };
    static WMI: RefCell<Option<IWbemServices>> = const { RefCell::new(None) };
}

pub fn sound_devices() -> windows::core::Result<IMMDeviceEnumerator> {
    ENUMERATOR.with_borrow_mut(|kept| {
        if kept.is_none() {
            *kept = Some(unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_INPROC_SERVER)? });
        }
        Ok(kept.clone().unwrap())
    })
}

/// Windows' sound service was restarted; start afresh next time.
pub fn forget_sound_devices() {
    ENUMERATOR.set(None);
}

/// The volume of what is playing or recording now, or None without such a device.
fn endpoint(flow: EDataFlow, role: ERole) -> Option<IAudioEndpointVolume> {
    unsafe { sound_devices().ok()?.GetDefaultAudioEndpoint(flow, role).ok()?.Activate(CLSCTX_ALL, None).ok() }
}

fn speakers() -> Option<IAudioEndpointVolume> {
    endpoint(eRender, eMultimedia)
}

fn microphone() -> Option<IAudioEndpointVolume> {
    endpoint(eCapture, eMultimedia)
}

fn wmi() -> windows::core::Result<IWbemServices> {
    WMI.with_borrow_mut(|kept| {
        if kept.is_none() {
            unsafe {
                let locator: IWbemLocator = CoCreateInstance(&WbemLocator, None, CLSCTX_INPROC_SERVER)?;
                let none = BSTR::new();
                let services = locator.ConnectServer(&BSTR::from("root\\WMI"), &none, &none, &none, 0, &none, None)?;
                CoSetProxyBlanket(
                    &services,
                    10, // RPC_C_AUTHN_WINNT
                    0,  // RPC_C_AUTHZ_NONE
                    PCWSTR::null(),
                    RPC_C_AUTHN_LEVEL_CALL,
                    RPC_C_IMP_LEVEL_IMPERSONATE,
                    None,
                    EOAC_NONE,
                )?;
                *kept = Some(services);
            }
        }
        Ok(kept.clone().unwrap())
    })
}

/// The built-in screen's WMI object, or None. External monitors do not have one.
fn brightness_object(kind: &str) -> Option<IWbemClassObject> {
    let find = || unsafe {
        let query = BSTR::from(format!("SELECT * FROM {kind} WHERE Active = TRUE"));
        let found = wmi()?.ExecQuery(
            &BSTR::from("WQL"),
            &query,
            WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY,
            None,
        )?;
        let (mut item, mut got) = ([None], 0);
        found.Next(2000, &mut item, &mut got).ok()?;
        Ok::<_, windows::core::Error>(item[0].take())
    };
    find().unwrap_or_else(|_| {
        WMI.set(None); // start afresh next time
        None
    })
}

fn wmi_value(object: &IWbemClassObject, name: &str) -> windows::core::Result<VARIANT> {
    let mut value = VARIANT::default();
    unsafe { object.Get(&HSTRING::from(name), 0, &mut value, None, None)? };
    Ok(value)
}

fn brightness() -> Option<i32> {
    let value = wmi_value(&brightness_object("WmiMonitorBrightness")?, "CurrentBrightness").ok()?;
    i32::try_from(&value).ok()
}

fn percent_of(volume: &IAudioEndpointVolume) -> Option<i32> {
    unsafe { volume.GetMasterVolumeLevelScalar() }.ok().map(|level| (level * 100.0).round() as i32)
}

pub fn is_mic_muted() -> bool {
    microphone().is_some_and(|mic| unsafe { mic.GetMute() }.is_ok_and(|muted| muted.as_bool()))
}

pub fn read_state() -> Value {
    let speakers = speakers();
    let mut power = SYSTEM_POWER_STATUS::default();
    let has_battery =
        unsafe { GetSystemPowerStatus(&mut power) }.is_ok() && power.BatteryFlag & 128 == 0 && power.BatteryLifePercent <= 100;
    json!({
        "volume": speakers.as_ref().and_then(percent_of),
        "muted": speakers.is_some_and(|s| unsafe { s.GetMute() }.is_ok_and(|muted| muted.as_bool())),
        "micMuted": is_mic_muted(),
        "brightness": brightness(),
        "battery": has_battery.then(|| json!({"percent": power.BatteryLifePercent, "charging": power.ACLineStatus == 1})),
    })
}

pub fn set_volume(percent: i32) -> Done {
    let Some(speakers) = speakers() else { return say("No speakers or headphones found.") };
    unsafe {
        speakers.SetMasterVolumeLevelScalar(percent as f32 / 100.0, std::ptr::null())?;
        if percent > 0 && speakers.GetMute()?.as_bool() {
            speakers.SetMute(false, std::ptr::null())?;
        }
    }
    Ok(())
}

pub fn set_brightness(percent: i32) -> Done {
    let Some(screen) = brightness_object("WmiMonitorBrightnessMethods") else {
        return say("This screen's brightness can't be changed from here.");
    };
    unsafe {
        let services = wmi()?;
        let path = BSTR::try_from(&wmi_value(&screen, "__PATH")?)?;
        let (mut class, mut inputs) = (None, None);
        services.GetObject(
            &BSTR::from("WmiMonitorBrightnessMethods"),
            WBEM_GENERIC_FLAG_TYPE(0),
            None,
            Some(&mut class),
            None,
        )?;
        let method = BSTR::from("WmiSetBrightness");
        class.ok_or_else(windows::core::Error::empty)?.GetMethod(&method, 0, &mut inputs, std::ptr::null_mut())?;
        let values = inputs.ok_or_else(windows::core::Error::empty)?.SpawnInstance(0)?;
        values.Put(&HSTRING::from("Timeout"), 0, &VARIANT::from(0i32), 0)?;
        values.Put(&HSTRING::from("Brightness"), 0, &VARIANT::from(percent as u8), 0)?;
        services.ExecMethod(&path, &method, WBEM_GENERIC_FLAG_TYPE(0), None, &values, None, None)?;
    }
    Ok(())
}

fn toggle(volume: &IAudioEndpointVolume) -> Done {
    unsafe { Ok(volume.SetMute(!volume.GetMute()?.as_bool(), std::ptr::null())?) }
}

pub fn toggle_mute() -> Done {
    speakers().map_or_else(|| say("No speakers or headphones found."), |speakers| toggle(&speakers))
}

pub fn toggle_mic() -> Done {
    microphone().map_or_else(|| say("No microphone found."), |mic| toggle(&mic))
}

// ---------------------------------------------------------------------- apps

/// What Explorer knows about a path or "shell:AppsFolder\<app ID>", or None if it does not exist.
pub fn shell_item<T: Interface>(source: &str) -> Option<T> {
    unsafe { SHCreateItemFromParsingName(&HSTRING::from(source), None) }.ok()
}

pub fn shell_name(source: &str) -> Option<String> {
    let item: IShellItem = shell_item(source)?;
    unsafe { item.GetDisplayName(SIGDN_NORMALDISPLAY) }.ok().map(take_text)
}

pub fn is_path(app_id: &str) -> bool {
    app_id.get(1..3) == Some(":\\")
}

/// Where Explorer keeps an app. Those that aren't in the Start menu are known by their path.
pub fn place_of(app_id: &str) -> String {
    let listed = format!("shell:AppsFolder\\{app_id}");
    if is_path(app_id) && shell_item::<IShellItem>(&listed).is_none() { app_id.into() } else { listed }
}

/// Windows only lets a program bring a window forward if it handled the latest input.
///
/// An empty mouse move makes that us, and then we pass the right on to whatever opens next.
pub fn let_next_window_in_front() {
    let _ = send(&[mouse(MOUSEEVENTF_MOVE, 0, 0, 0)]);
    let _ = unsafe { AllowSetForegroundWindow(ASFW_ANY) };
}

/// Opens a path, link or app the way a double-click would.
fn shell_open(target: &str) -> bool {
    let result = unsafe {
        ShellExecuteW(None, PCWSTR::null(), &HSTRING::from(target), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL)
    };
    result.0 as usize > 32
}

/// Minutes of use by app ID, in lower case. Windows counts this for the Start menu's "Most used".
fn time_used() -> HashMap<String, u64> {
    const COUNTS: PCWSTR = w!(
        "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\UserAssist\\{CEBFF5CD-ACE2-4F4F-9178-9926F41749EA}\\Count"
    );
    let (mut used, mut key) = (HashMap::new(), HKEY::default());
    unsafe {
        if RegOpenKeyExW(HKEY_CURRENT_USER, COUNTS, None, KEY_READ, &mut key).is_err() {
            return used;
        }
        for index in 0.. {
            let (mut name, mut length) = ([0u16; 1024], 1024);
            let (mut entry, mut size) = ([0u8; 72], 72);
            let name_room = Some(PWSTR(name.as_mut_ptr()));
            match RegEnumValueW(key, index, name_room, &mut length, None, None, Some(entry.as_mut_ptr()), Some(&mut size)) {
                ERROR_SUCCESS if size == 72 => {}
                ERROR_SUCCESS | ERROR_MORE_DATA => continue, // some other kind of entry
                _ => break,
            }
            let number = |at: usize| u32::from_le_bytes(entry[at..at + 4].try_into().unwrap()) as u64;
            // How often it was opened, and for how many milliseconds it was in front.
            used.insert(unscramble(&from_wide(&name)).to_lowercase(), number(4) + number(12) / 60_000);
        }
        let _ = RegCloseKey(key);
    }
    used
}

/// Windows stores these names with every letter moved 13 places.
fn unscramble(text: &str) -> String {
    let turn = |letter: char| match letter {
        'a'..='z' => ((letter as u8 - b'a' + 13) % 26 + b'a') as char,
        'A'..='Z' => ((letter as u8 - b'A' + 13) % 26 + b'A') as char,
        _ => letter,
    };
    text.chars().map(turn).collect()
}

/// Everything in the Start menu and whatever else is open, by name.
pub fn installed_apps() -> Vec<App> {
    let (used, mut found) = (time_used(), Vec::new());
    unsafe {
        let Some(folder) = shell_item::<IShellItem>("shell:AppsFolder") else { return found };
        let Ok(items) = folder.BindToHandler::<_, IEnumShellItems>(None, &BHID_EnumItems) else { return found };
        loop {
            let (mut item, mut got) = ([None], 0);
            if items.Next(&mut item, Some(&mut got)).is_err() {
                break;
            }
            let [Some(item)] = item else { break };
            let text = |form| item.GetDisplayName(form).ok().map(take_text).filter(|text| !text.is_empty());
            let (Some(id), Some(name)) = (text(SIGDN_PARENTRELATIVEPARSING), text(SIGDN_NORMALDISPLAY)) else { continue };
            // Programs also leave their websites, manuals and uninstallers here.
            let ending = id.rsplit('.').next().unwrap_or_default().to_lowercase();
            let is_document = matches!(&*ending, "chm" | "htm" | "html" | "md" | "pdf" | "rtf" | "txt" | "url");
            if is_document || id.starts_with("http") || name.to_lowercase().starts_with("uninstall") {
                continue;
            }
            let used = used.get(&id.to_lowercase()).copied().unwrap_or(0);
            found.push(App { id, name, used });
        }
    }
    let more = open_apps::unlisted(&found);
    found.extend(more);
    found.sort_by_key(|app| app.name.to_lowercase());
    found
}

/// A PNG of an app's own icon, or None.
pub fn app_icon(app_id: &str) -> Option<Vec<u8>> {
    shell_icon(&place_of(app_id))
}

/// If it is already open, brings back the window used last.
pub fn open_app(app_id: &str) -> Done {
    let source = place_of(app_id);
    if shell_item::<IShellItem>(&source).is_none() {
        return say("That app isn't installed on this laptop.");
    }
    if open_apps::bring_back(app_id) {
        return Ok(());
    }
    let_next_window_in_front();
    if shell_open(&source) { Ok(()) } else { say("Windows couldn't open that app.") }
}

pub fn open_target(target: &str) -> Done {
    let mut full = [0u16; 2048];
    let length = unsafe { ExpandEnvironmentStringsW(&HSTRING::from(target), Some(&mut full)) } as usize;
    let expanded = if (1..=full.len()).contains(&length) { from_wide(&full) } else { target.to_string() };
    let_next_window_in_front();
    if shell_open(&expanded) { Ok(()) } else { say(format!("Couldn't open {target}")) }
}

/// Where people keep their videos.
pub fn video_folders() -> Vec<std::path::PathBuf> {
    let place = |id| unsafe { SHGetKnownFolderPath(&id, KF_FLAG_DEFAULT, None) }.ok().map(take_text);
    [FOLDERID_Videos, FOLDERID_Downloads, FOLDERID_Desktop].into_iter().filter_map(place).map(Into::into).collect()
}

/// A still from a video, as a JPEG. The first time, this can take a second.
pub fn video_picture(path: &std::path::Path) -> Option<Vec<u8>> {
    let mut shape = BITMAP::default();
    let mut pixels;
    unsafe {
        let factory: IShellItemImageFactory = shell_item(&path.to_string_lossy())?;
        let bitmap = factory.GetImage(SIZE { cx: 320, cy: 180 }, SIIGBF_THUMBNAILONLY).ok()?;
        GetObjectW(bitmap.into(), size_of::<BITMAP>() as i32, Some(&mut shape as *mut _ as _));
        pixels = vec![0u8; (shape.bmWidth * shape.bmHeight * 4) as usize];
        let rows = copy_pixels(bitmap, shape.bmWidth, shape.bmHeight, &mut pixels);
        let _ = DeleteObject(bitmap.into());
        if rows == 0 || rows != shape.bmHeight {
            return None;
        }
    }
    let colours = pixels.chunks_exact(4).flat_map(|pixel| [pixel[2], pixel[1], pixel[0]]).collect();
    let picture = image::RgbImage::from_raw(shape.bmWidth as u32, shape.bmHeight as u32, colours)?;
    let mut jpeg = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 78).encode_image(&picture).ok()?;
    Some(jpeg)
}

/// Copies a bitmap from its top row down, and says how many rows that were.
unsafe fn copy_pixels(bitmap: HBITMAP, wide: i32, high: i32, pixels: &mut [u8]) -> i32 {
    let header = BITMAPINFOHEADER {
        biSize: size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: wide,
        biHeight: -high, // negative: top row first
        biPlanes: 1,
        biBitCount: 32,
        ..Default::default()
    };
    let mut info = BITMAPINFO { bmiHeader: header, ..Default::default() };
    unsafe {
        let screen = GetDC(None);
        let rows = GetDIBits(screen, bitmap, 0, high as u32, Some(pixels.as_mut_ptr() as _), &mut info, DIB_RGB_COLORS);
        ReleaseDC(None, screen);
        rows
    }
}

/// `side` is how many pixels to ask for.
fn shell_image(source: &str, side: i32) -> Option<image::RgbaImage> {
    let mut pixels = vec![0u8; (side * side * 4) as usize];
    unsafe {
        let factory: IShellItemImageFactory = shell_item(source)?;
        let bitmap = factory.GetImage(SIZE { cx: side, cy: side }, SIIGBF_ICONONLY).ok()?;
        let rows = copy_pixels(bitmap, side, side, &mut pixels);
        let _ = DeleteObject(bitmap.into());
        if rows != side {
            return None;
        }
    }
    for pixel in pixels.chunks_exact_mut(4) {
        let alpha = pixel[3] as u32;
        pixel.swap(0, 2); // Windows keeps blue first, and colours already multiplied by their alpha
        for colour in &mut pixel[..3] {
            *colour = if alpha == 0 { 0 } else { (*colour as u32 * 255 / alpha).min(255) as u8 };
        }
    }
    image::RgbaImage::from_raw(side as u32, side as u32, pixels)
}

/// Whether Windows put a small icon in the middle of a large empty frame, as it does for old programs.
fn is_framed(icon: &image::RgbaImage) -> bool {
    let (side, inset) = (icon.width(), icon.width() / 6);
    let clear = |x, y| icon.get_pixel(x, y)[3] < 40;
    let around = (inset..side - inset).all(|at| {
        clear(at, inset) && clear(at, side - 1 - inset) && clear(inset, at) && clear(side - 1 - inset, at)
    });
    let middle = side / 2;
    around && (0..inset).any(|at| icon.get_pixel(middle, at)[3] > 0 || icon.get_pixel(at, middle)[3] > 0)
}

/// A PNG, or None.
pub fn shell_icon(source: &str) -> Option<Vec<u8>> {
    let mut icon = shell_image(source, 128)?;
    if is_framed(&icon) {
        icon = shell_image(source, 48)?;
    }
    let (mut left, mut top, mut right, mut bottom) = (icon.width(), icon.height(), 0, 0);
    for (x, y, pixel) in icon.enumerate_pixels() {
        if pixel[3] > 0 {
            (left, top, right, bottom) = (left.min(x), top.min(y), right.max(x + 1), bottom.max(y + 1));
        }
    }
    let icon = if right > left {
        image::imageops::crop_imm(&icon, left, top, right - left, bottom - top).to_image()
    } else {
        icon
    };
    let mut png = std::io::Cursor::new(Vec::new());
    icon.write_to(&mut png, image::ImageFormat::Png).ok()?;
    Some(png.into_inner())
}

pub fn wallpaper_path() -> Option<String> {
    let mut path = [0u16; 1024];
    let size = path.len() as u32;
    unsafe {
        SystemParametersInfoW(
            SPI_GETDESKWALLPAPER,
            size,
            Some(path.as_mut_ptr() as _),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    }
    .ok()?;
    let path = from_wide(&path);
    std::path::Path::new(&path).is_file().then_some(path)
}

/// The JPEG copy Windows keeps of whatever it shows, for formats we can't read ourselves.
pub fn readable_wallpaper(_: &str) -> Option<String> {
    Some(format!("{}\\Microsoft\\Windows\\Themes\\TranscodedWallpaper", std::env::var("APPDATA").ok()?))
}

/// Number of logical processors.
pub fn processors() -> u32 {
    static COUNT: OnceLock<u32> = OnceLock::new();
    *COUNT.get_or_init(|| std::thread::available_parallelism().map_or(1, |n| n.get() as u32))
}

#[link(name = "ntdll")]
unsafe extern "system" {
    pub fn NtQuerySystemInformation(class: i32, buffer: *mut c_void, size: u32, needed: *mut u32) -> i32;
}

/// The path of a program Windows won't let us open, such as its virus protection.
pub fn protected_program(pid: u32) -> Option<String> {
    #[repr(C)]
    struct Question {
        pid: usize,
        length: u16,
        room: u16,
        text: *mut u16,
    }
    let mut text = [0u16; 1024];
    let mut question = Question { pid: pid as usize, length: 0, room: size_of_val(&text) as u16, text: text.as_mut_ptr() };
    let size = size_of::<Question>() as u32;
    let status = unsafe { NtQuerySystemInformation(88, &mut question as *mut _ as _, size, std::ptr::null_mut()) };
    if status != 0 {
        return None;
    }
    // Windows answers with the disk's internal name, so find the drive letter that stands for it.
    let path = String::from_utf16_lossy(&text[..question.length as usize / 2]);
    ('A'..='Z').find_map(|letter| {
        let mut device = [0u16; 512];
        let drive = format!("{letter}:");
        if unsafe { QueryDosDeviceW(&HSTRING::from(&drive), Some(&mut device)) } == 0 {
            return None;
        }
        let rest = path.strip_prefix(&from_wide(&device))?;
        rest.starts_with('\\').then(|| format!("{drive}{rest}"))
    })
}

/// {process ID: (its parent's ID, its program)} for everything running.
pub fn processes() -> HashMap<u32, (u32, String)> {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Diagnostics::ToolHelp::*;
    let mut found = HashMap::new();
    unsafe {
        let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return found };
        let mut entry = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut more = Process32FirstW(snapshot, &mut entry).is_ok();
        while more {
            found.insert(entry.th32ProcessID, (entry.th32ParentProcessID, from_wide(&entry.szExeFile)));
            more = Process32NextW(snapshot, &mut entry).is_ok();
        }
        let _ = CloseHandle(snapshot);
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_understood() {
        assert_eq!(parse_keys("win+shift+s").unwrap(), [0x5B, 0x10, 0x53]);
        assert_eq!(parse_keys("Ctrl + F5").unwrap(), [0x11, 0x74]);
        assert_eq!(parse_keys("alt+f24").unwrap(), [0x12, 0x87]);
        assert_eq!(parse_keys("ctrl+plus").unwrap(), [0x11, 0xBB]);
        assert_eq!(parse_keys("9").unwrap(), [0x39]);
        assert_eq!(parse_keys("ctrl+num5").unwrap(), [0x11, 0x65]);
        for wrong in ["", "win+", "f0", "f25", "f05", "banana", "é", "ctrl++"] {
            assert!(parse_keys(wrong).is_err(), "{wrong}");
        }
        assert_eq!(parse_keys("win+bogus").unwrap_err(), "\"bogus\" is not a key I know in \"win+bogus\"");
    }

    #[test]
    fn the_start_menu_can_be_read() {
        prepare_thread();
        let apps = installed_apps();
        let files = apps.iter().find(|app| app.id == "Microsoft.Windows.Explorer").unwrap();
        assert!(apps.len() > 20 && !files.name.is_empty());
        assert!(app_icon(&files.id).is_some());
        assert_eq!(unscramble("Zvpebfbsg.Jvaqbjf 3"), "Microsoft.Windows 3");
    }

    #[test]
    fn paths_of_programs_are_found_without_opening_them() {
        let this = std::env::current_exe().unwrap().to_string_lossy().to_lowercase();
        assert_eq!(protected_program(std::process::id()).unwrap().to_lowercase(), this);
        assert_eq!(protected_program(3), None);
    }

    #[test]
    fn text_from_windows_stops_at_the_end() {
        assert_eq!(from_wide(&[72, 105, 0, 99]), "Hi");
        assert_eq!(from_wide(&[72, 105]), "Hi");
    }
}
