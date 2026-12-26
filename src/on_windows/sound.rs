//! Sound outputs and the per-app volume mixer.
//!
//! Uses COM: call everything here from the deck's one Windows thread.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ffi::c_void;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Mutex;

use serde_json::{Value, json};
use windows::Win32::Foundation::{CloseHandle, E_NOINTERFACE, PROPERTYKEY};
use windows::Win32::Media::Audio::*;
use windows::Win32::Storage::Packaging::Appx::GetApplicationUserModelId;
use windows::Win32::System::Com::StructuredStorage::{PropVariantToStringAlloc, PropVariantToUInt32};
use windows::Win32::System::Com::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Shell::IShellItem2;
use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;
use windows::Win32::System::WinRT::RoGetActivationFactory;
use windows::core::{GUID, HRESULT, HSTRING, IUnknown, Interface, PCWSTR, PWSTR, w};

use super::pc::{self, take_text};
use crate::fault::{Done, say};

const FULL_NAME: PROPERTYKEY = PROPERTYKEY { fmtid: GUID::from_u128(0xA45C254E_DF1C_4EFD_8020_67D146A850E0), pid: 14 };
const DEVICE_NAME: PROPERTYKEY = PROPERTYKEY { fmtid: FULL_NAME.fmtid, pid: 2 };
const FORM_FACTOR: PROPERTYKEY = PROPERTYKEY { fmtid: GUID::from_u128(0x1DA5D803_D492_4EDD_8C23_E0C0FFEE7F0E), pid: 0 };
const FILE_DESCRIPTION: PROPERTYKEY =
    PROPERTYKEY { fmtid: GUID::from_u128(0x0CEF7D53_FA64_11D1_A203_0000F81FEDEE), pid: 3 };

#[derive(Clone)]
struct Output {
    id: String,
    short: String,
    full: String,
    kind: &'static str,
}

#[derive(Clone, PartialEq, Eq, Hash)]
pub struct App {
    pub id: String,
    pub name: String,
    pub source: Option<String>,
}

thread_local! {
    /// By ID. Reading these is slow and they never change.
    static OUTPUTS: RefCell<HashMap<String, Output>> = RefCell::default();
    /// By process ID.
    static APPS: RefCell<HashMap<u32, App>> = RefCell::default();
}

/// By app ID. Outlives the process, because phones ask for icons later.
static ICON_SOURCES: Mutex<BTreeMap<String, String>> = Mutex::new(BTreeMap::new());

// ------------------------------------------------------------------- outputs

/// Playback devices that are plugged in.
fn devices() -> windows::core::Result<Vec<IMMDevice>> {
    unsafe {
        let found = pc::sound_devices()?.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)?;
        (0..found.GetCount()?).map(|i| found.Item(i)).collect()
    }
}

fn id_of(device: &IMMDevice) -> windows::core::Result<String> {
    unsafe { device.GetId() }.map(take_text)
}

fn describe(device: &IMMDevice) -> windows::core::Result<Output> {
    let id = id_of(device)?;
    if let Some(known) = OUTPUTS.with_borrow(|outputs| outputs.get(&id).cloned()) {
        return Ok(known);
    }
    let properties: IPropertyStore = unsafe { device.OpenPropertyStore(STGM_READ)? };
    let text = |key: &PROPERTYKEY| unsafe {
        properties.GetValue(key).and_then(|value| PropVariantToStringAlloc(&value)).map(take_text).unwrap_or_default()
    };
    let form = unsafe { properties.GetValue(&FORM_FACTOR).and_then(|value| PropVariantToUInt32(&value)) };
    let output = Output {
        id: id.clone(),
        short: short_name(&text(&DEVICE_NAME), &text(&FULL_NAME)),
        full: Some(text(&FULL_NAME)).filter(|name| !name.is_empty()).unwrap_or_else(|| "Unknown output".into()),
        kind: match form {
            Ok(3 | 5) => "headphones",
            Ok(9) => "monitor",
            _ => "speakers",
        },
    };
    OUTPUTS.with_borrow_mut(|outputs| outputs.insert(id, output.clone()));
    Ok(output)
}

/// "1 - G27q-30" is "G27q-30", and a device without a name of its own gets the start of its full one.
fn short_name(name: &str, full: &str) -> String {
    let name = if name.is_empty() { full.split(" (").next().unwrap_or(full) } else { name };
    match name.split_once(" - ") {
        Some((number, rest)) if !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()) => rest.into(),
        _ => name.into(),
    }
}

fn default_output(role: ERole) -> Option<String> {
    unsafe { pc::sound_devices().ok()?.GetDefaultAudioEndpoint(eRender, role).ok() }.and_then(|device| id_of(&device).ok())
}

fn outputs() -> windows::core::Result<Vec<Output>> {
    // One that is unplugged while we look is simply left out.
    Ok(devices()?.iter().filter_map(|device| describe(device).ok()).collect())
}

/// The outputs to offer, and where calls go if that differs from everything else.
pub fn read_outputs(hidden: &[String]) -> Done<(Value, Value)> {
    let every = outputs().inspect_err(|_| pc::forget_sound_devices())?;
    let (active, calls) = (default_output(eMultimedia), default_output(eCommunications));
    let is_active = |output: &Output| Some(&output.id) == active.as_ref();
    let is_hidden = |output: &Output| hidden.iter().any(|h| output.full.to_lowercase().contains(&h.to_lowercase()));
    let shown: Vec<_> = every.iter().filter(|output| is_active(output) || !is_hidden(output)).collect();
    let list = shown.iter().map(|output| {
        let alone = shown.iter().filter(|other| other.short == output.short).count() == 1;
        let name = if alone { &output.short } else { &output.full };
        json!({"id": output.id, "name": name, "kind": output.kind, "active": is_active(output)})
    });
    let elsewhere = every.iter().find(|output| calls != active && Some(&output.id) == calls.as_ref());
    Ok((list.collect(), json!(elsewhere.map(|output| &output.full))))
}

pub fn current_output() -> Option<String> {
    default_output(eMultimedia)
}

/// Normal sound and calls together, so they can't drift apart.
pub fn set_output(id: &str) -> Done {
    if !devices()?.iter().any(|device| id_of(device).is_ok_and(|other| other == id)) {
        return say("That output isn't connected any more.");
    }
    // IPolicyConfig is not documented, but it is what Windows' own Sound settings call.
    unsafe {
        let class = GUID::from_u128(0x870AF99C_171D_4F9E_AF0D_E63DF40C2BC9);
        let interface = GUID::from_u128(0xF8679F50_850A_41CF_9C72_430F290290C8);
        let object: IUnknown = CoCreateInstance(&class, None, CLSCTX_ALL)?;
        let mut raw: *mut c_void = std::ptr::null_mut();
        object.query(&interface, &mut raw).ok()?;
        let config = IUnknown::from_raw(raw); // releases it when done
        let table = *(config.as_raw() as *const *const usize);
        type SetDefaultEndpoint = unsafe extern "system" fn(*mut c_void, PCWSTR, i32) -> HRESULT;
        let set_default: SetDefaultEndpoint = std::mem::transmute(*table.add(13));
        let id = HSTRING::from(id);
        for role in [eConsole, eMultimedia, eCommunications] {
            set_default(config.as_raw(), PCWSTR(id.as_ptr()), role.0).ok()?;
        }
    }
    Ok(())
}

/// The connected output with this name, or else one whose name starts with it.
pub fn find_output(name: &str) -> Option<String> {
    let mut every = outputs().ok()?;
    let place = best(every.iter().map(|output| [output.short.as_str(), output.full.as_str()]), name)?;
    Some(every.swap_remove(place).id)
}

/// "Speakers" is not "Speakers 2", unless there is nothing closer.
fn best<'a>(every: impl Iterator<Item = [&'a str; 2]> + Clone, name: &str) -> Option<usize> {
    let name = name.to_lowercase();
    let same = every.clone().position(|names| names.iter().any(|known| known.to_lowercase() == name));
    same.or_else(|| every.clone().position(|names| names.iter().any(|known| known.to_lowercase().starts_with(&name))))
}

// --------------------------------------------------------------------- mixer

/// (the Start menu ID if it is a Store app, the program's path)
pub fn source_of(pid: u32) -> Option<(Option<String>, String)> {
    unsafe {
        let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return Some((None, pc::protected_program(pid)?));
        };
        let (mut text, mut size) = ([0u16; 1024], 1024u32);
        let package = GetApplicationUserModelId(process, &mut size, Some(PWSTR(text.as_mut_ptr())))
            .is_ok()
            .then(|| pc::from_wide(&text));
        size = text.len() as u32;
        let path = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(text.as_mut_ptr()), &mut size)
            .map(|()| String::from_utf16_lossy(&text[..size as usize]));
        let _ = CloseHandle(process);
        Some((package, path.ok()?))
    }
}

fn program_name(path: &str) -> String {
    let described = pc::shell_item::<IShellItem2>(path)
        .and_then(|item| unsafe { item.GetString(&FILE_DESCRIPTION) }.ok())
        .map(take_text)
        .filter(|name| !name.trim().is_empty());
    described.unwrap_or_else(|| {
        std::path::Path::new(path).file_stem().map(|stem| stem.to_string_lossy().into_owned()).unwrap_or_default()
    })
}

/// Which app a process belongs to, in words a person would use. Can be called from any thread with COM.
pub fn identify(pid: u32) -> Option<App> {
    if pid == 0 {
        return Some(App { id: "system".into(), name: "System sounds".into(), source: None });
    }
    let (mut package, mut path) = source_of(pid)?;
    if path.to_lowercase().ends_with("\\msedgewebview2.exe") {
        // Apps built on web technology play through a helper; the app is further up.
        let (running, mut main) = (pc::processes(), pid);
        for _ in 0..10 {
            match running.get(&main) {
                Some((parent, name)) if name.eq_ignore_ascii_case("msedgewebview2.exe") && running.contains_key(parent) => {
                    main = *parent
                }
                _ => break,
            }
        }
        (package, path) = source_of(main)?;
    }
    Some(as_app(package, &path))
}

/// Its name and an ID, which phones can also ask for its icon with.
pub fn as_app(package: Option<String>, path: &str) -> App {
    let listed = package.and_then(|package| {
        let source = format!("shell:AppsFolder\\{package}");
        Some((pc::shell_name(&source)?, source))
    });
    let (name, source) = listed.unwrap_or_else(|| (program_name(path), path.into()));
    let mut hasher = DefaultHasher::new(); // the same every time, so phones can keep icons
    source.to_lowercase().hash(&mut hasher);
    let app = App { id: format!("{:016x}", hasher.finish()), name, source: Some(source.clone()) };
    ICON_SOURCES.lock().unwrap().insert(app.id.clone(), source);
    app
}

/// The same, remembered for as long as the process has sound open.
fn identify_player(pid: u32) -> Option<App> {
    if let Some(known) = APPS.with_borrow(|apps| apps.get(&pid).cloned()) {
        return Some(known);
    }
    let app = identify(pid)?;
    APPS.with_borrow_mut(|apps| apps.insert(pid, app.clone()));
    Some(app)
}

/// How likely this entry is the one you are hearing: playing first, then on the current output.
type Rank = (bool, bool);
type Entries = Vec<Entry>;

struct Entry {
    rank: Rank,
    volume: ISimpleAudioVolume,
    pid: u32,
}

/// Every program with sound open, on every output. Programs leave idle entries behind on outputs
/// they used before, hence the ranks.
fn sessions() -> Done<HashMap<App, Entries>> {
    let (mut found, mut alive) = (HashMap::<App, Entries>::new(), HashSet::new());
    let current = current_output();
    for device in devices()? {
        let mut read = || -> windows::core::Result<()> {
            unsafe {
                let on_current = Some(id_of(&device)?) == current;
                let manager: IAudioSessionManager2 = device.Activate(CLSCTX_ALL, None)?;
                let list = manager.GetSessionEnumerator()?;
                for i in 0..list.GetCount()? {
                    let control: IAudioSessionControl2 = list.GetSession(i)?.cast()?;
                    let state = control.GetState()?;
                    if state == AudioSessionStateExpired {
                        continue; // its program has closed
                    }
                    let pid = control.GetProcessId()?;
                    alive.insert(pid);
                    if let Some(app) = identify_player(pid) {
                        let rank = (state == AudioSessionStateActive, on_current);
                        found.entry(app).or_default().push(Entry { rank, volume: control.cast()?, pid });
                    }
                }
                Ok(())
            }
        };
        let _ = read(); // an error means it was unplugged while we were looking
    }
    APPS.with_borrow_mut(|apps| apps.retain(|pid, _| alive.contains(pid)));
    Ok(found)
}

/// (volume, muted) as the person hears it.
fn heard(entries: &Entries) -> windows::core::Result<(i32, bool)> {
    let best = entries.iter().map(|entry| entry.rank).max();
    let (mut loudest, mut all_muted) = (0, true);
    for Entry { volume, .. } in entries.iter().filter(|entry| Some(entry.rank) == best) {
        unsafe {
            loudest = loudest.max((volume.GetMasterVolume()? * 100.0).round() as i32);
            all_muted &= volume.GetMute()?.as_bool();
        }
    }
    Ok((loudest, all_muted))
}

/// `hidden` are the starts of names to leave out.
pub fn read_apps(hidden: &[String]) -> Done<Value> {
    let mut apps = Vec::new();
    let connected: Vec<String> = devices()?.iter().filter_map(|device| id_of(device).ok()).collect();
    for (app, entries) in sessions()? {
        let name = app.name.to_lowercase();
        if hidden.iter().any(|start| name.starts_with(&start.to_lowercase())) {
            continue;
        }
        if let Ok((volume, muted)) = heard(&entries) {
            let mut row = json!({"id": app.id, "name": app.name, "volume": volume, "muted": muted});
            // Windows' own sounds always follow the laptop.
            if app.id != "system" && let Some(own) = entries.first().and_then(|entry| own_output(entry.pid)) {
                row["output"] = json!(own.filter(|id| connected.contains(id)));
            }
            apps.push(((app.id == "system", name, app.id), row));
        }
    }
    apps.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(apps.into_iter().map(|(_, row)| row).collect())
}

fn entries_of(app_id: &str) -> Done<Entries> {
    let found = sessions()?.into_iter().find(|(app, _)| app.id == app_id);
    found.map_or_else(|| say("That app has closed."), |(_, entries)| Ok(entries))
}

pub fn set_app_volume(app_id: &str, percent: i32) -> Done {
    for Entry { volume, .. } in entries_of(app_id)? {
        unsafe {
            volume.SetMasterVolume(percent as f32 / 100.0, std::ptr::null())?;
            if percent > 0 && volume.GetMute()?.as_bool() {
                volume.SetMute(false, std::ptr::null())?;
            }
        }
    }
    Ok(())
}

pub fn toggle_app_mute(app_id: &str) -> Done {
    let entries = entries_of(app_id)?;
    let mute = !heard(&entries)?.1;
    for Entry { volume, .. } in &entries {
        unsafe { volume.SetMute(mute, std::ptr::null())? };
    }
    Ok(())
}

// ------------------------------------------------------- an output for one app
//
// What Windows' own "App volume and device preferences" calls. It is not documented, and Windows
// remembers the choice for the program, also after it has closed.

const POLICY: PCWSTR = w!("Windows.Media.Internal.AudioPolicyConfig");
/// The same functions, for Windows 11 and for older ones.
const POLICY_IDS: [u128; 2] = [0xAB3D4648_E242_459F_B02F_541C70306324, 0x2A59116D_6C4F_45E0_A74F_707E3FEF9258];
const SET_OUTPUT: usize = 25;
const GET_OUTPUT: usize = 26;
/// Around the ID of an output.
const BEFORE: &str = r"\\?\SWD#MMDEVAPI#";
const AFTER: &str = "#{e6327cad-dcec-4949-ae8a-991e976a79d2}";

thread_local! {
    static CONFIG: RefCell<Option<IUnknown>> = const { RefCell::new(None) };
}

fn policy() -> windows::core::Result<IUnknown> {
    if let Some(known) = CONFIG.with_borrow(Clone::clone) {
        return Ok(known);
    }
    let factory: IUnknown = unsafe { RoGetActivationFactory(&HSTRING::from_wide(POLICY.as_wide()))? };
    let mut raw: *mut c_void = std::ptr::null_mut();
    let found = POLICY_IDS.iter().any(|id| unsafe { factory.query(&GUID::from_u128(*id), &mut raw) }.is_ok());
    if !found {
        return Err(E_NOINTERFACE.into());
    }
    let config = unsafe { IUnknown::from_raw(raw) }; // releases it when done
    CONFIG.set(Some(config.clone()));
    Ok(config)
}

/// None if Windows can't tell, and Some(None) for a program that plays where everything plays.
fn own_output(pid: u32) -> Option<Option<String>> {
    type Get = unsafe extern "system" fn(*mut c_void, u32, i32, i32, *mut HSTRING) -> HRESULT;
    let config = policy().ok()?;
    let mut text = HSTRING::new();
    let done = unsafe {
        let table = *(config.as_raw() as *const *const usize);
        let get: Get = std::mem::transmute(*table.add(GET_OUTPUT));
        get(config.as_raw(), pid, eRender.0, eMultimedia.0, &mut text)
    };
    if done.is_err() {
        CONFIG.set(None);
        return None;
    }
    let text = text.to_string_lossy();
    Some(text.strip_prefix(BEFORE).and_then(|rest| rest.strip_suffix(AFTER)).map(Into::into))
}

/// Without an output, the app plays where everything plays again.
pub fn set_app_output(app_id: &str, output: Option<&str>) -> Done {
    if output.is_some_and(|id| !devices().is_ok_and(|every| every.iter().any(|device| id_of(device).is_ok_and(|other| other == id)))) {
        return say("That output isn't connected any more.");
    }
    type Set = unsafe extern "system" fn(*mut c_void, u32, i32, i32, *mut c_void) -> HRESULT;
    let pids: HashSet<u32> = entries_of(app_id)?.iter().map(|entry| entry.pid).collect();
    let config = policy()?;
    let text = output.map(|id| HSTRING::from(format!("{BEFORE}{id}{AFTER}"))).unwrap_or_default();
    for pid in pids {
        // The last one is for calls.
        for role in [eConsole, eMultimedia, eCommunications] {
            unsafe {
                let table = *(config.as_raw() as *const *const usize);
                let set: Set = std::mem::transmute(*table.add(SET_OUTPUT));
                set(config.as_raw(), pid, eRender.0, role.0, std::mem::transmute_copy(&text)).ok().inspect_err(|_| CONFIG.set(None))?;
            }
        }
    }
    Ok(())
}

pub fn has_icon(app_id: &str) -> bool {
    ICON_SOURCES.lock().unwrap().contains_key(app_id)
}

pub fn app_icon(app_id: &str) -> Option<Vec<u8>> {
    let source = ICON_SOURCES.lock().unwrap().get(app_id).cloned()?;
    pc::shell_icon(&source)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outputs_get_short_names() {
        assert_eq!(short_name("Headphones", "Headphones (Realtek(R) Audio)"), "Headphones");
        assert_eq!(short_name("1 - G27q-30", "1 - G27q-30 (NVIDIA High Definition Audio)"), "G27q-30");
        assert_eq!(short_name("", "Speakers (USB)"), "Speakers");
        assert_eq!(short_name("Left - Right", ""), "Left - Right");
    }

    #[test]
    fn the_closest_output_is_taken() {
        let every = [["Speakers 2", "Speakers 2 (USB)"], ["Speakers", "Speakers (Realtek)"], ["Headset", "Headset (Buds)"]];
        let find = |name| best(every.iter().copied(), name);
        assert_eq!([find("speakers"), find("Speakers 2"), find("head"), find("Speakers (Real")], [Some(1), Some(0), Some(2), Some(1)]);
        assert_eq!(find("Monitor"), None);
    }
}
