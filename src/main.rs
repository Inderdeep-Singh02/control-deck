//! Sidelap: turns a phone's browser into a control surface for this laptop.
//! Lives next to the clock. It is on while it is open, and off once you quit it.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod answers;
mod busiest;
mod buttons;
mod controls;
mod editor;
mod fault;
mod grid;
mod journal;
mod link;
mod networks;
mod news;
mod server;
mod sessions;
mod symbols;
mod themes;
mod update;
mod versions;
mod usage;
mod videos;
mod wallpaper;
mod window;
mod worker;

#[cfg(target_os = "macos")]
#[path = "on_mac/mod.rs"]
mod system;
#[cfg(windows)]
#[path = "on_windows/mod.rs"]
mod system;

use std::path::PathBuf;
use std::sync::Arc;

use system::{autostart, firewall, here, host, listen, media, open_apps, pc, replies, shortcuts, sound, stats};
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{MouseButton, MouseButtonState, TrayIconEvent};

const TITLE: &str = "Sidelap";
const ICON: &[u8] = include_bytes!("../assets/icon_256.png");

struct Options {
    port: u16,
    /// Where deck.json and data are.
    home: PathBuf,
    hidden: bool,
}

fn main() {
    host::only_own_libraries();
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let has = |name: &str| arguments.iter().any(|argument| argument == name);
    let after = |name: &str| arguments.iter().skip_while(|argument| *argument != name).nth(1);
    let port = after("--port").and_then(|port| port.parse().ok()).unwrap_or(server::USUAL_PORT);

    if has("--window") {
        return window::run(TITLE, ICON);
    }
    if let Some(code) = host::errand(&arguments, port) {
        std::process::exit(code);
    }
    let home = after("--home").map(PathBuf::from).unwrap_or_else(host::home);
    if let Some(before) = after("--after").and_then(|process| process.parse().ok()) {
        host::wait_for_end(before);
    }
    run_tray(Options { port, home, hidden: has("--tray") });
}

/// The long-running part: the deck itself and its icon next to the clock. No graphics.
fn run_tray(options: Options) {
    host::prepare();
    // One at a time: opening it again just shows the first one's window.
    let Some(only_one) = host::only_one(options.port) else { return };

    let deck = match server::Deck::new(options.home.clone(), options.port) {
        Ok(deck) => deck,
        Err(error) => {
            let home = options.home.display();
            return host::message(&format!("Sidelap can't save its settings in {home}.\n\n{error}"));
        }
    };
    journal::open(&options.home.join("data"));
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("no runtime");
    let serving = deck.clone();
    std::thread::spawn(move || runtime.block_on(serving.serve()));

    host::clean_up();

    // If it starts by itself, keep that working after the app was moved to another folder.
    if autostart::is_on() {
        let _ = autostart::set(true);
    }

    let (open_item, quit_item) = (MenuItem::new("Open Sidelap", true, None), MenuItem::new("Quit", true, None));
    let menu = Menu::new();
    let _ = menu.append_items(&[&open_item, &PredefinedMenuItem::separator(), &quit_item]);
    let tray = host::tray_icon().with_menu(Box::new(menu)).with_tooltip(TITLE).build();

    // The first time the window is closed, say that the deck is still on and how to turn it off.
    let (told, on) = (options.home.join("data").join("told-about-tray"), deck.clone());
    let tell = tray.as_ref().ok().map(host::teller).map(Arc::new);
    let updates = {
        let (deck, tell) = (deck.clone(), tell.clone());
        let tell = move |news: &str| {
            if let Some(tell) = &tell {
                tell(news, "Open Sidelap to update.");
            }
        };
        update::Updates::watch(&options.home, move || deck.wants_updates(), tell)
    };
    let window = link::WindowProcess::new(deck.clone(), updates, move || {
        if let Some(tell) = &tell
            && on.is_usable()
            && !told.exists()
            && tell("Sidelap is still on", host::HOW_TO_QUIT)
        {
            let _ = std::fs::write(&told, "");
        }
    });
    {
        let window = window.clone();
        only_one.when_opened_again(move || window.open());
    }
    {
        let (window, open_id, quit_id) = (window.clone(), open_item.id().clone(), quit_item.id().clone());
        MenuEvent::set_event_handler(Some(Arc::new(move |event: MenuEvent| {
            if event.id == open_id {
                window.open();
            } else if event.id == quit_id {
                host::quit();
            }
        })));
    }
    // On a Mac, a click on the icon opens the menu instead.
    if cfg!(windows) {
        let window = window.clone();
        TrayIconEvent::set_event_handler(Some(move |event: TrayIconEvent| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = event {
                window.open();
            }
        }));
    }
    // Without its icon the window is the only way in.
    if !options.hidden || tray.is_err() {
        window.open();
    }

    {
        let deck = deck.clone();
        host::before_shutdown(move || deck.finish());
    }
    host::run_until_quit();
    deck.finish();
    drop(tray);
    std::process::exit(0); // closes the pipe, which closes the window
}
