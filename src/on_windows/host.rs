//! Starting, staying on and quitting, and what Windows has to say about our window.

use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;
use std::time::Duration;

use eframe::egui::FontData;
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};
use windows::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Security::Cryptography::{BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, LOAD_LIBRARY_SEARCH_SYSTEM32, SetDefaultDllDirectories};
use windows::Win32::System::SystemInformation::{GetLocalTime, GetSystemDirectoryW};
use windows::Win32::System::Threading::*;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, HSTRING, w};

use super::{firewall, pc};

pub const START_BY_ITSELF: &str = "Start with Windows";
/// Said when the window is closed for the first time.
pub const HOW_TO_QUIT: &str = "To turn it off, right-click its icon next to the clock.";

/// Where deck.json and data are: next to the program.
pub fn home() -> PathBuf {
    std::env::current_exe().ok().and_then(|program| Some(program.parent()?.to_path_buf())).unwrap_or_default()
}

/// The firewall can only be changed by a copy of this program with administrator rights, which
/// firewall::ask starts. Returns that copy's exit code.
pub fn errand(arguments: &[String], port: u16) -> Option<i32> {
    let allow = arguments.iter().any(|argument| argument == "--allow-phones");
    if !allow && !arguments.iter().any(|argument| argument == "--forget-phones") {
        return None;
    }
    pc::prepare_thread();
    let done = if allow { firewall::add_rule(port) } else { firewall::remove_rule() };
    Some(done.is_err() as i32)
}

/// Call first in the long-running part.
pub fn prepare() {
    MAIN_THREAD.get_or_init(|| unsafe { GetCurrentThreadId() });
    let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
}

pub fn message(text: &str) {
    unsafe { MessageBoxW(None, &HSTRING::from(text), w!("Sidelap"), MB_OK | MB_ICONINFORMATION) };
}

// --------------------------------------------------------------- one at a time

/// Proof that this is the only copy.
pub struct OnlyOne {
    show_name: HSTRING,
}

/// None if it is already running. That one then shows its window.
pub fn only_one(port: u16) -> Option<OnlyOne> {
    let show_name = HSTRING::from(format!("Local\\SidelapShow{port}"));
    let only_one = unsafe { CreateMutexW(None, false, &HSTRING::from(format!("Local\\Sidelap{port}"))) };
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        if let Ok(show) = unsafe { OpenEventW(EVENT_MODIFY_STATE, false, &show_name) } {
            allow_in_front(ASFW_ANY);
            let _ = unsafe { SetEvent(show) };
        }
        return None;
    }
    std::mem::forget(only_one);
    Some(OnlyOne { show_name })
}

impl OnlyOne {
    /// Calls `open` whenever the person starts the app again.
    pub fn when_opened_again(self, open: impl Fn() + Send + 'static) {
        let Ok(show) = (unsafe { CreateEventW(None, false, false, &self.show_name) }) else { return };
        let show = show.0 as usize;
        std::thread::spawn(move || {
            while unsafe { WaitForSingleObject(HANDLE(show as _), INFINITE) }.0 == 0 {
                open();
            }
        });
    }
}

// ------------------------------------------------------------ staying on, quitting

static MAIN_THREAD: OnceLock<u32> = OnceLock::new();

/// Only takes libraries from Windows' own folder. Otherwise one that lies next to the app, such as in
/// Downloads, would be used instead. build.rs sees to those that are needed before `main`.
pub fn only_own_libraries() {
    let _ = unsafe { SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32) };
}

/// Where Windows keeps its own programs.
pub fn system_folder() -> Option<String> {
    let mut path = [0; 260];
    let length = unsafe { GetSystemDirectoryW(Some(&mut path)) } as usize;
    let known = path.get(..length).filter(|path| !path.is_empty()).map(String::from_utf16_lossy);
    Some(known.unwrap_or_else(|| r"C:\Windows\System32".into()))
}

/// Can be called from any thread. Ends `run_until_quit`.
pub fn quit() {
    if let Some(&thread) = MAIN_THREAD.get() {
        let _ = unsafe { PostThreadMessageW(thread, WM_QUIT, WPARAM(0), LPARAM(0)) };
    }
}

pub fn run_until_quit() {
    unsafe {
        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).0 > 0 {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}

static LAST_WORDS: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();

/// Calls `then` when Windows shuts down or the person signs out. That ends us without `run_until_quit`
/// ever returning, and only windows are told. So this makes one that nobody sees.
pub fn before_shutdown(then: impl Fn() + Send + Sync + 'static) {
    unsafe extern "system" fn hear(window: HWND, message: u32, one: WPARAM, two: LPARAM) -> LRESULT {
        if message == WM_ENDSESSION && one.0 != 0 && let Some(then) = LAST_WORDS.get() {
            then();
        }
        unsafe { DefWindowProcW(window, message, one, two) }
    }
    if LAST_WORDS.set(Box::new(then)).is_err() {
        return;
    }
    let name = w!("SidelapShutdown");
    unsafe {
        let Ok(program) = GetModuleHandleW(None) else { return };
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(hear), hInstance: program.into(), lpszClassName: name, ..Default::default() });
        let _ = CreateWindowExW(WS_EX_TOOLWINDOW, name, name, WS_POPUP, 0, 0, 0, 0, None, None, Some(program.into()), None);
    }
}

/// The icon next to the clock. A click opens the window and a right-click the menu.
pub fn tray_icon() -> TrayIconBuilder {
    let icon = image::load_from_memory(include_bytes!("../../assets/icon_32.png")).expect("bad embedded icon").into_rgba8();
    let icon = Icon::from_rgba(icon.into_raw(), 32, 32).expect("bad embedded icon");
    TrayIconBuilder::new().with_icon(icon).with_menu_on_left_click(false)
}

/// Shows a quiet Windows notification from the tray icon. Returns whether Windows took it.
pub fn teller(tray: &TrayIcon) -> impl Fn(&str, &str) -> bool + Send + Sync + 'static {
    let owner = tray.window_handle() as usize;
    move |title, text| {
        let mut note = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: HWND(owner as _),
            uFlags: NIF_INFO,
            dwInfoFlags: NIIF_USER | NIIF_LARGE_ICON | NIIF_NOSOUND | NIIF_RESPECT_QUIET_TIME,
            ..Default::default()
        };
        let fill = |to: &mut [u16], from: &str| {
            let room = to.len() - 1; // keep the closing zero
            to.iter_mut().zip(from.encode_utf16().take(room)).for_each(|(to, from)| *to = from);
        };
        fill(&mut note.szInfoTitle, title);
        fill(&mut note.szInfo, text);
        // The tray-icon crate keeps the icon's number to itself, but it is a small one.
        (0..16).any(|number| {
            note.uID = number;
            unsafe { Shell_NotifyIconW(NIM_MODIFY, &note) }.as_bool()
        })
    }
}

// ------------------------------------------------------------------- a new version

/// This system's file on the download page.
pub const DOWNLOAD: &str = "Sidelap.exe";

/// Next to the program, so that putting it in place is only a change of name.
pub fn download_spot() -> PathBuf {
    std::env::current_exe().unwrap_or_default().with_extension("new")
}

/// Puts a downloaded copy in the place of this one and starts it. If that fails, this one stays.
pub fn change_to(new: &Path, arguments: &[String]) -> std::io::Result<()> {
    let program = std::env::current_exe()?;
    let old = program.with_extension("old");
    let _ = std::fs::remove_file(&old);
    // Windows doesn't let anyone overwrite a program that is running, but it can be renamed.
    std::fs::rename(&program, &old)?;
    let started = std::fs::rename(new, &program).and_then(|()| Command::new(&program).args(arguments).spawn());
    match started {
        Ok(child) => {
            allow_in_front(child.id());
            Ok(())
        }
        Err(error) => {
            let _ = std::fs::remove_file(&program);
            std::fs::rename(&old, &program)?;
            Err(error)
        }
    }
}

/// Waits until the version before this one has quit.
pub fn wait_for_end(process: u32) {
    if let Ok(process) = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, process) } {
        unsafe { WaitForSingleObject(process, 15_000) };
        let _ = unsafe { CloseHandle(process) };
    }
}

/// Removes the version before this one. Its window may need a moment to close.
pub fn clean_up() {
    let old = std::env::current_exe().unwrap_or_default().with_extension("old");
    std::thread::spawn(move || {
        for _ in 0..20 {
            if !old.exists() || std::fs::remove_file(&old).is_ok() {
                return;
            }
            std::thread::sleep(Duration::from_millis(500));
        }
    });
}

// ------------------------------------------------------------------ the window

/// The Sidelap window belonging to this process.
pub fn find_window(process: u32) -> Option<HWND> {
    let mut previous = None;
    unsafe {
        while let Ok(window) = FindWindowExW(None, previous, None, w!("Sidelap")) {
            let mut owner = 0;
            GetWindowThreadProcessId(window, Some(&mut owner));
            if owner == process && IsWindowVisible(window).as_bool() {
                return Some(window);
            }
            previous = Some(window);
        }
    }
    None
}

pub fn bring_to_front(process: u32) {
    allow_in_front(process);
    if let Some(window) = find_window(process) {
        unsafe {
            if IsIconic(window).as_bool() {
                let _ = ShowWindow(window, SW_RESTORE);
            }
            let _ = SetForegroundWindow(window);
        }
    }
}

/// Windows only lets a program come to the front if the one the person last used says so.
pub fn allow_in_front(process: u32) {
    let _ = unsafe { AllowSetForegroundWindow(process) };
}

/// Without this, a black console window would flash up.
pub fn without_console(command: &mut Command) -> &mut Command {
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    command.creation_flags(CREATE_NO_WINDOW)
}

/// In a console window of its own, for something the person has to answer there.
pub fn with_console(command: &mut Command) -> &mut Command {
    const CREATE_NEW_CONSOLE: u32 = 0x10;
    command.creation_flags(CREATE_NEW_CONSOLE)
}

/// Whether Windows' "Animation effects" setting is on.
pub fn animations_on() -> bool {
    let mut on = BOOL(1);
    let _ = unsafe {
        SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, Some((&raw mut on).cast()), Default::default())
    };
    on.as_bool()
}

/// Windows' own typeface.
pub fn typeface(semibold: bool) -> Option<FontData> {
    let file = if semibold { "seguisb.ttf" } else { "segoeui.ttf" };
    std::fs::read(format!("C:\\Windows\\Fonts\\{file}")).ok().map(FontData::from_owned)
}

// ------------------------------------------------------------------ odds and ends

/// Windows lets every program press keys.
pub fn may_press_keys() -> bool {
    true
}

pub fn ask_for_access() {}

pub fn fill_random(bytes: &mut [u8]) -> std::io::Result<()> {
    Ok(unsafe { BCryptGenRandom(None, bytes, BCRYPT_USE_SYSTEM_PREFERRED_RNG) }.ok()?)
}

/// Year, month, day, hour, minute and second.
pub fn local_time() -> [u16; 6] {
    let now = unsafe { GetLocalTime() };
    [now.wYear, now.wMonth, now.wDay, now.wHour, now.wMinute, now.wSecond]
}
