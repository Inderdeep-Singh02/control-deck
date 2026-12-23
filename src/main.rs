//! Control Deck: turns a phone's browser into a control surface for this laptop.
//! Lives in the system tray. It is on while it is open, and off once you quit it.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod autostart;
mod buttons;
mod controls;
mod firewall;
mod journal;
mod link;
mod media;
mod networks;
mod pc;
mod picker;
mod server;
mod sound;
mod stats;
mod symbols;
mod wallpaper;
mod window;
mod worker;
mod youtube;

use std::path::PathBuf;
use std::sync::Arc;

use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HWND, LPARAM, WPARAM};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::System::Threading::*;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, w};

const TITLE: &str = "Control Deck";
const ICON_256: &[u8] = include_bytes!("../assets/icon_256.png");
const ICON_32: &[u8] = include_bytes!("../assets/icon_32.png");

struct Options {
    port: u16,
    /// Where deck.json and data are.
    home: PathBuf,
    hidden: bool,
}

fn main() {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let has = |name: &str| arguments.iter().any(|argument| argument == name);
    let after = |name: &str| arguments.iter().skip_while(|argument| *argument != name).nth(1);
    let port = after("--port").and_then(|port| port.parse().ok()).unwrap_or(8766);

    if has("--window") {
        return window::run(TITLE, ICON_256);
    }
    if has("--allow-phones") || has("--forget-phones") {
        // Started by firewall::ask, with administrator rights.
        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        let done = if has("--allow-phones") { firewall::add_rule(port) } else { firewall::remove_rule() };
        std::process::exit(done.is_err() as i32);
    }
    let beside = std::env::current_exe().ok().and_then(|program| Some(program.parent()?.to_path_buf()));
    let home = after("--home").map(PathBuf::from).or(beside).unwrap_or_default();
    run_tray(Options { port, home, hidden: has("--tray") });
}

fn message(text: &str) {
    unsafe { MessageBoxW(None, &HSTRING::from(text), w!("Control Deck"), MB_OK | MB_ICONINFORMATION) };
}

/// The long-running part: the deck itself and the tray icon. No graphics.
fn run_tray(options: Options) {
    let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };

    // One at a time: opening it again just shows the first one's window.
    let show_name = HSTRING::from(format!("Local\\ControlDeckShow{}", options.port));
    let only_one = unsafe { CreateMutexW(None, false, &HSTRING::from(format!("Local\\ControlDeck{}", options.port))) };
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        if let Ok(show) = unsafe { OpenEventW(EVENT_MODIFY_STATE, false, &show_name) } {
            allow_in_front(ASFW_ANY);
            let _ = unsafe { SetEvent(show) };
        }
        return;
    }
    std::mem::forget(only_one);

    let deck = match server::Deck::new(options.home.clone(), options.port) {
        Ok(deck) => deck,
        Err(error) => {
            return message(&format!("Control Deck can't save its settings in {}.\n\n{error}", options.home.display()));
        }
    };
    journal::open(&options.home.join("data"));
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("no runtime");
    let serving = deck.clone();
    std::thread::spawn(move || runtime.block_on(serving.serve()));

    // If it starts with Windows, keep that working after the app was moved to another folder.
    if autostart::is_on() {
        let _ = autostart::set(true);
    }

    let main_thread = unsafe { GetCurrentThreadId() };
    let quit = move || {
        let _ = unsafe { PostThreadMessageW(main_thread, WM_QUIT, WPARAM(0), LPARAM(0)) };
    };

    let (open_item, quit_item) = (MenuItem::new("Open Control Deck", true, None), MenuItem::new("Quit", true, None));
    let menu = Menu::new();
    let _ = menu.append_items(&[&open_item, &PredefinedMenuItem::separator(), &quit_item]);
    let icon = image::load_from_memory(ICON_32).expect("bad embedded icon").into_rgba8();
    let tray = TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_menu_on_left_click(false)
        .with_tooltip(TITLE)
        .with_icon(Icon::from_rgba(icon.into_raw(), 32, 32).expect("bad embedded icon"))
        .build();

    // The first time the window is closed, say that the deck is still on and how to turn it off.
    let (told, on) = (options.home.join("data").join("told-about-tray"), deck.clone());
    let owner = tray.as_ref().ok().map(|tray| tray.window_handle() as usize);
    let window = link::WindowProcess::new(deck.clone(), move || {
        if let Some(owner) = owner.filter(|_| on.is_usable() && !told.exists()) {
            let text = "To turn it off, right-click its icon next to the clock.";
            if tell(HWND(owner as _), "Control Deck is still on", text) {
                let _ = std::fs::write(&told, "");
            }
        }
    });
    if let Ok(show) = unsafe { CreateEventW(None, false, false, &show_name) } {
        let (show, window) = (show.0 as usize, window.clone());
        std::thread::spawn(move || {
            while unsafe { WaitForSingleObject(HANDLE(show as _), INFINITE) }.0 == 0 {
                window.open();
            }
        });
    }

    {
        let (window, open_id, quit_id) = (window.clone(), open_item.id().clone(), quit_item.id().clone());
        MenuEvent::set_event_handler(Some(Arc::new(move |event: MenuEvent| {
            if event.id == open_id {
                window.open();
            } else if event.id == quit_id {
                quit();
            }
        })));
    }
    {
        let window = window.clone();
        TrayIconEvent::set_event_handler(Some(move |event: TrayIconEvent| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = event {
                window.open();
            }
        }));
    }
    // Without a tray icon the window is the only way in.
    if !options.hidden || tray.is_err() {
        window.open();
    }

    unsafe {
        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).0 > 0 {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
    deck.finish();
    drop(tray);
    std::process::exit(0); // closes the pipe, which closes the window
}

/// A quiet Windows notification from the tray icon. Returns whether Windows took it.
fn tell(owner: HWND, title: &str, text: &str) -> bool {
    let mut note = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: owner,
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

// ------------------------------------------------------------------ the window, from outside

/// The Control Deck window belonging to this process.
fn find_window(process: u32) -> Option<HWND> {
    let mut previous = None;
    unsafe {
        while let Ok(window) = FindWindowExW(None, previous, None, w!("Control Deck")) {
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

fn bring_to_front(process: u32) {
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

fn allow_in_front(process: u32) {
    let _ = unsafe { AllowSetForegroundWindow(process) };
}
