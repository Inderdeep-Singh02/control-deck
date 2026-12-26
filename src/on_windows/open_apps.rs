//! Which apps are open, and bringing one back by the window used last.

use std::cell::RefCell;
use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use windows::Win32::Foundation::{CloseHandle, FILETIME, HWND, LPARAM, RECT};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows::Win32::Storage::EnhancedStorage::{PKEY_AppUserModel_ID, PKEY_Link_TargetParsingPath};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Threading::{
    GetExitCodeProcess, GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook};
use windows::Win32::UI::Shell::IShellItem2;
use windows::Win32::UI::Shell::PropertiesSystem::{IPropertyStore, SHGetPropertyStoreForWindow};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::BOOL;

use super::pc::{self, shell_item, take_text};
use super::sound;
use crate::controls::App;
use crate::fault::{Done, say};

/// Whether it is a window people would find in the taskbar, on the desktop they are looking at.
/// Some of those have no title, such as TablePlus's.
unsafe fn is_real(window: HWND) -> bool {
    unsafe {
        let style = GetWindowLongPtrW(window, GWL_EXSTYLE) as u32;
        let owned = GetWindow(window, GW_OWNER).is_ok_and(|owner| IsWindowVisible(owner).as_bool());
        let listed = style & WS_EX_APPWINDOW.0 != 0 || (style & (WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0) == 0 && !owned);
        let mut cloaked = 0u32; // on another desktop, or a Store app that is asleep
        let _ = DwmGetWindowAttribute(window, DWMWA_CLOAKED, &mut cloaked as *mut u32 as _, size_of::<u32>() as u32);
        let mut place = RECT::default();
        let _ = GetWindowRect(window, &mut place);
        IsWindowVisible(window).as_bool()
            && listed
            && cloaked == 0
            && place.right > place.left
            && place.bottom > place.top
            && window != GetShellWindow()
    }
}

/// Front to back, with the minimised ones behind the others.
fn windows() -> Vec<HWND> {
    unsafe extern "system" fn look(window: HWND, found: LPARAM) -> BOOL {
        unsafe {
            if is_real(window) {
                (*(found.0 as *mut Vec<HWND>)).push(window);
            }
        }
        true.into()
    }
    let mut found = Vec::new();
    let _ = unsafe { EnumWindows(Some(look), LPARAM(&mut found as *mut Vec<HWND> as isize)) };
    found
}

/// The app a window says it belongs to. Most say nothing.
fn own_id(window: HWND) -> Option<String> {
    let store: IPropertyStore = unsafe { SHGetPropertyStoreForWindow(window) }.ok()?;
    let id = unsafe { store.GetValue(&PKEY_AppUserModel_ID) }.ok()?.to_string();
    (!id.is_empty()).then_some(id)
}

/// What a window belongs to.
#[derive(Clone, Debug)]
struct Owner {
    /// If Windows knows it as an app of its own.
    id: Option<String>,
    program: String,
}

impl Owner {
    fn of(window: HWND) -> Option<Self> {
        let mut pid = 0;
        unsafe { GetWindowThreadProcessId(window, Some(&mut pid)) };
        let (store_app, program) = sound::source_of(pid)?;
        // Websites installed as apps share their browser's program, and only their windows know the difference.
        let own = own_id(window).filter(|own| own.contains("._crx_") || Program::new(own).is_some());
        Some(Self { id: own.or(store_app), program })
    }
}

/// An app a button can open.
pub struct Program {
    id: String,
    /// Unless it is a Store app.
    path: Option<String>,
}

impl Program {
    pub fn new(id: &str) -> Option<Self> {
        let item: IShellItem2 = shell_item(&pc::place_of(id))?;
        let path = unsafe { item.GetString(&PKEY_Link_TargetParsingPath) }.ok().map(take_text);
        let path = path.or_else(|| pc::is_path(id).then(|| id.to_string()));
        Some(Self { id: id.into(), path: path.filter(|path| path.to_lowercase().ends_with(".exe")) })
    }

    fn has(&self, owner: &Owner) -> bool {
        match &owner.id {
            Some(id) => id.eq_ignore_ascii_case(&self.id),
            None => self.path.as_ref().is_some_and(|path| path.eq_ignore_ascii_case(&owner.program)),
        }
    }
}

struct Open {
    owner: Owner,
    /// What phones know it by.
    app: sound::App,
    found: Instant,
}

thread_local! {
    /// By window and by app ID, because looking these up is slow.
    static OPEN: RefCell<HashMap<isize, Open>> = RefCell::default();
    static PROGRAMS: RefCell<HashMap<String, Option<Program>>> = RefCell::default();
    /// Apps in the order they are shown.
    static ORDER: RefCell<Vec<String>> = RefCell::default();
}

/// Looks at every window, front to back.
fn with_windows<T>(look: impl FnOnce(&[(HWND, &Open)]) -> T) -> T {
    let windows = windows();
    OPEN.with_borrow_mut(|known| {
        // Some only say what they belong to when they have been open for a moment.
        let is_sure = |open: &Open| open.found.elapsed() > Duration::from_secs(5);
        known.retain(|window, open| is_sure(open) || !windows.iter().any(|there| there.0 as isize == *window));
        known.retain(|window, _| windows.iter().any(|there| there.0 as isize == *window));
        for &window in &windows {
            if let Entry::Vacant(place) = known.entry(window.0 as isize)
                && let Some(owner) = Owner::of(window)
            {
                let app = sound::as_app(owner.id.clone(), &owner.program);
                place.insert(Open { owner, app, found: Instant::now() });
            }
        }
        let seen: Vec<_> = windows.iter().filter_map(|&window| Some((window, known.get(&(window.0 as isize))?))).collect();
        look(&seen)
    })
}

/// {"deck": the apps with a button that are open, "others": the open apps without one}
pub fn read(on_deck: &[String]) -> Value {
    PROGRAMS.with_borrow_mut(|programs| {
        for id in on_deck {
            programs.entry(id.clone()).or_insert_with(|| Program::new(id));
        }
        let ourselves = std::env::current_exe().unwrap_or_default().to_string_lossy().to_lowercase();
        with_windows(|windows| {
            let has = |id: &String, owner| programs[id].as_ref().is_some_and(|program| program.has(owner));
            let deck: Vec<_> = on_deck.iter().filter(|id| windows.iter().any(|(_, open)| has(id, &open.owner))).collect();
            let others = windows.iter().map(|(_, open)| *open).filter(|open| {
                open.owner.program.to_lowercase() != ourselves && !on_deck.iter().any(|id| has(id, &open.owner))
            });
            let others: Vec<_> = others.map(|open| &open.app).collect();
            json!({"deck": deck, "others": in_order(&others)})
        })
    })
}

/// Which of these lists the app in front is on. None while that can't be said: nothing with a window of its own
/// is in front, such as the Start menu, or we are.
pub fn in_front(lists: &[Vec<String>]) -> Option<Option<usize>> {
    let window = unsafe { GetAncestor(GetForegroundWindow(), GA_ROOTOWNER) };
    if window.is_invalid() || !unsafe { is_real(window) } {
        return None;
    }
    let known = OPEN.with_borrow(|known| known.get(&(window.0 as isize)).map(|open| open.owner.clone()));
    let owner = known.or_else(|| Owner::of(window))?;
    let program = owner.program.to_lowercase();
    let ourselves = std::env::current_exe().unwrap_or_default().to_string_lossy().to_lowercase();
    if program == ourselves || program.contains("\\windows\\systemapps\\") {
        return None;
    }
    PROGRAMS.with_borrow_mut(|programs| {
        let mut has = |id: &String| {
            let program = programs.entry(id.clone()).or_insert_with(|| Program::new(id));
            program.as_ref().is_some_and(|program| program.has(&owner))
        };
        Some(lists.iter().position(|ids| ids.iter().any(&mut has)))
    })
}

/// From now on calls this whenever another window comes to the front. Only the first call counts.
pub fn on_switch(tell: impl Fn() + Send + Sync + 'static) {
    static TELL: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();
    unsafe extern "system" fn switched(_: HWINEVENTHOOK, _: u32, _: HWND, _: i32, _: i32, _: u32, _: u32) {
        TELL.get().inspect(|tell| tell());
    }
    if TELL.set(Box::new(tell)).is_err() {
        return;
    }
    // Windows wakes this thread for it. The rest of the time it sleeps.
    std::thread::spawn(|| unsafe {
        let every = WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS;
        let _hook = SetWinEventHook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, None, Some(switched), 0, 0, every);
        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).as_bool() {}
    });
}

/// Each app once, the newest first. They stay where they are when another one is used.
fn in_order(apps: &[&sound::App]) -> Vec<Value> {
    ORDER.with_borrow_mut(|order| {
        order.retain(|id| apps.iter().any(|app| app.id == *id));
        let mut new = Vec::new();
        for app in apps {
            if !order.contains(&app.id) && !new.contains(&app.id) {
                new.push(app.id.clone());
            }
        }
        order.splice(0..0, new);
        let named = |id: &String| apps.iter().find(|app| app.id == *id).map(|app| json!({"id": id, "name": app.name}));
        order.iter().filter_map(named).collect()
    })
}

/// Programs that are open but not among these apps, such as one that was never installed.
pub fn unlisted(apps: &[App]) -> Vec<App> {
    let ourselves = std::env::current_exe().unwrap_or_default().to_string_lossy().into_owned();
    let mut found: Vec<App> = Vec::new();
    with_windows(|windows| {
        for (_, open) in windows {
            let program = &open.owner.program;
            if open.owner.id.is_none() && !found.iter().any(|app| app.id == *program) && *program != ourselves {
                found.push(App { id: program.clone(), name: open.app.name.clone(), used: 0 });
            }
        }
    });
    if !found.is_empty() {
        let listed: Vec<_> = apps.iter().filter_map(|app| Program::new(&app.id)?.path).collect();
        found.retain(|app| !listed.iter().any(|path| path.eq_ignore_ascii_case(&app.id)));
    }
    found
}

/// Of windows from front to back, whether each is minimised: the one used last. Windows puts a window
/// at the very end when it is minimised.
fn last_used(minimised: &[bool]) -> Option<usize> {
    minimised.iter().position(|minimised| !minimised).or(minimised.len().checked_sub(1))
}

/// Returns whether there was a window, and it came.
fn bring(is_wanted: impl Fn(&Open) -> bool) -> bool {
    let windows = with_windows(|windows| {
        windows.iter().filter(|(_, open)| is_wanted(open)).map(|(window, _)| *window).collect::<Vec<_>>()
    });
    bring_one(&windows)
}

/// The one of these that was used last.
fn bring_one(windows: &[HWND]) -> bool {
    let minimised: Vec<_> = windows.iter().map(|&window| unsafe { IsIconic(window) }.as_bool()).collect();
    let Some(chosen) = last_used(&minimised) else { return false };
    pc::let_next_window_in_front();
    unsafe {
        if minimised[chosen] {
            let _ = ShowWindowAsync(windows[chosen], SW_RESTORE); // an app that hangs must not hold us up
        }
        // If it is asking something, that question has to be in front.
        SetForegroundWindow(GetLastActivePopup(windows[chosen])).as_bool()
    }
}

/// For an app with a button.
pub fn bring_back(app_id: &str) -> bool {
    Program::new(app_id).is_some_and(|program| bring(|open| program.has(&open.owner)))
}

/// For one of the others, by the ID that `read` gave it.
pub fn to_front(id: &str) -> Done {
    if bring(|open| open.app.id == id) { Ok(()) } else { say("That app isn't open any more.") }
}

/// Whether this process is still the one that started then, in Windows' own count of time.
pub fn is_running(pid: u32, started: Option<u64>) -> bool {
    unsafe {
        let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return false };
        let (mut code, mut times) = (0, [FILETIME::default(); 4]);
        let [begin, end, kernel, user] = &mut times;
        let answered = GetExitCodeProcess(process, &mut code).is_ok() && GetProcessTimes(process, begin, end, kernel, user).is_ok();
        let _ = CloseHandle(process);
        let began = (times[0].dwHighDateTime as u64) << 32 | times[0].dwLowDateTime as u64;
        // 259 means it has not ended.
        answered && code == 259 && started.is_none_or(|started| started == began)
    }
}

/// Every process: its number, that of the one that started it, and its file's name in small letters.
fn processes() -> Vec<(u32, u32, String)> {
    let mut found = Vec::new();
    unsafe {
        let Ok(list) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return found };
        let mut entry = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut more = Process32FirstW(list, &mut entry).is_ok();
        while more {
            found.push((entry.th32ProcessID, entry.th32ParentProcessID, pc::from_wide(&entry.szExeFile).to_lowercase()));
            more = Process32NextW(list, &mut entry).is_ok();
        }
        let _ = CloseHandle(list);
    }
    found
}

/// The process of a program that is open, by its file's name in small letters.
pub fn find_process(file: &str) -> Option<u32> {
    processes().into_iter().find(|(.., name)| name == file).map(|(pid, ..)| pid)
}

/// Which of these have started one of `programs` that is still running.
pub fn still_run(pids: &[u32], programs: &[&str]) -> Vec<u32> {
    let is_one = |name: &str| programs.contains(&name.trim_end_matches(".exe"));
    let theirs = processes().into_iter().filter(|(_, parent, name)| pids.contains(parent) && is_one(name));
    theirs.map(|(_, parent, _)| parent).collect()
}

/// This process, the one that started it, and so on. Stops at Explorer, which starts everything.
fn family(pid: u32) -> Vec<u32> {
    let known = processes().into_iter().filter(|(.., name)| name != "explorer.exe");
    let parents: HashMap<_, _> = known.map(|(pid, parent, _)| (pid, parent)).collect();
    let mut family = Vec::new();
    let mut next = Some(&pid).filter(|pid| parents.contains_key(pid)).copied();
    while let Some(pid) = next.filter(|pid| !family.contains(pid)) {
        family.push(pid);
        next = parents.get(&pid).copied().filter(|parent| parents.contains_key(parent));
    }
    family
}

/// Brings the window a program runs in to the front, such as its terminal's.
pub fn bring_process(pid: u32) -> bool {
    let windows = windows();
    let belongs = |window: HWND| {
        let mut owner = 0;
        unsafe { GetWindowThreadProcessId(window, Some(&mut owner)) };
        owner
    };
    let of = |pid: u32| windows.iter().copied().filter(|&window| belongs(window) == pid).collect::<Vec<_>>();
    family(pid).into_iter().map(of).find(|windows| !windows.is_empty()).is_some_and(|windows| bring_one(&windows))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use windows::core::{HSTRING, w};

    use super::*;

    /// One test opens windows and another counts them, so they take turns.
    static TURNS: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn windows_in_the_taskbar_are_real() {
        let _turn = TURNS.lock();
        // Far outside the screen, so that nobody sees them.
        let is_real = |style, title: &str, size| unsafe {
            let title = HSTRING::from(title);
            let shown = WS_POPUP | WS_VISIBLE;
            let window = CreateWindowExW(style, w!("STATIC"), &title, shown, -9000, -9000, size, size, None, None, None, None);
            let window = window.unwrap();
            let real = is_real(window);
            DestroyWindow(window).unwrap();
            real
        };
        let plain = WINDOW_EX_STYLE(0);
        assert!(is_real(plain, "Notes", 90));
        assert!(is_real(plain, "", 90) && is_real(WS_EX_APPWINDOW, "", 90)); // as TablePlus
        assert!(!is_real(plain, "Notes", 0));
        assert!(!is_real(WS_EX_TOOLWINDOW, "Notes", 90) && !is_real(WS_EX_NOACTIVATE, "Notes", 90));
    }

    #[test]
    fn the_window_used_last_is_chosen() {
        assert_eq!(last_used(&[]), None);
        assert_eq!(last_used(&[false, false, true]), Some(0));
        assert_eq!(last_used(&[true, false, true]), Some(1));
        assert_eq!(last_used(&[true, true, true]), Some(2));
    }

    #[test]
    fn the_app_in_front_is_on_the_right_list() {
        // Whatever is in front while this runs, an app that isn't can't be it.
        let lists = [vec!["no such app".to_string()], vec![]];
        let front = pc::tidily(|| in_front(&lists));
        assert!(matches!(front, None | Some(None)), "{front:?}");
    }

    #[test]
    fn apps_stay_where_they_are() {
        let app = |id: &str| sound::App { id: id.into(), name: id.into(), source: None };
        let (a, b, c) = (app("a"), app("b"), app("c"));
        let ids = |apps: &[&sound::App]| -> String { in_order(apps).iter().map(|app| app["id"].as_str().unwrap()).collect() };
        assert_eq!(ids(&[&a, &b, &a]), "ab");
        assert_eq!(ids(&[&b, &a]), "ab"); // B was used
        assert_eq!(ids(&[&b, &c, &a]), "cab"); // C is new
        assert_eq!(ids(&[&c, &b]), "cb"); // A was closed
    }

    #[test]
    fn open_windows_are_matched_to_apps() {
        let _turn = TURNS.lock();
        pc::prepare_thread();
        let installed: Vec<_> = pc::installed_apps().into_iter().map(|app| app.id).collect();
        let without_buttons = || -> BTreeSet<String> {
            let open = read(&[]);
            assert!(open["deck"].as_array().unwrap().is_empty());
            open["others"].as_array().unwrap().iter().map(|app| app["id"].to_string()).collect()
        };
        // Whatever is open is either a button or among the others. Apps may come and go while this looks, so it
        // looks again until nothing did.
        let is_steady = (0..50).any(|_| {
            let before = without_buttons();
            let open = read(&installed);
            let is_steady = without_buttons() == before;
            if is_steady {
                println!("{open}");
                let count = |list: &str| open[list].as_array().unwrap().len();
                assert_eq!(count("deck") + count("others"), before.len());
            }
            is_steady
        });
        assert!(is_steady);
        assert!(Program::new("nothing like it").is_none() && to_front("nothing like it").is_err());
    }

    #[test]
    fn processes_are_told_apart() {
        let me = std::process::id();
        assert!(is_running(me, None) && !is_running(me, Some(1)) && !is_running(0xFFFF_FFF0, None));
        let family = family(me);
        assert!(family[0] == me && family.len() > 1, "{family:?}");
    }
}
