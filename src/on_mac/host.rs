//! Starting, staying on and quitting, the menu bar, and bringing our window forward.

use std::cell::RefCell;
use std::ffi::OsStr;
use std::fs::File;
use std::io::{Error, Read, Result};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

use dispatch2::DispatchQueue;
use eframe::egui::{FontData, FontTweak, epaint::text::VariationCoords};
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2::{MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{
    NSApplication, NSApplicationActivationOptions, NSApplicationActivationPolicy, NSApplicationDelegate, NSEvent,
    NSEventModifierFlags, NSEventType, NSRunningApplication, NSWorkspace,
};
use objc2_core_foundation::{
    CFBoolean, CFDictionary, CFRetained, CFString, CFUserNotification, kCFUserNotificationNoteAlertLevel,
};
use objc2_foundation::{NSActivityOptions, NSNotification, NSObject, NSObjectProtocol, NSPoint, NSProcessInfo, NSString};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};

use crate::symbols;

pub const START_BY_ITSELF: &str = "Open at login";
/// Said when the window is closed for the first time.
pub const HOW_TO_QUIT: &str = "To turn it off, click its icon in the menu bar and choose Quit.";

/// Where deck.json and data are. An app on a Mac may not keep anything next to itself.
pub fn home() -> PathBuf {
    let folder = std::env::home_dir().unwrap_or_default().join("Library/Application Support");
    let (home, old) = (folder.join("Sidelap"), folder.join("Control Deck")); // its name up to version 0.2
    if !home.exists() && old.exists() {
        let _ = std::fs::rename(old, &home);
    }
    home
}

/// Macs need no other jobs from this program.
pub fn errand(_arguments: &[String], _port: u16) -> Option<i32> {
    None
}

// -------------------------------------------------------------- opened again

thread_local! {
    /// What to do when the person opens the app while it is already on. Only used on the main thread.
    static OPEN: RefCell<Option<Arc<dyn Fn() + Send + Sync>>> = const { RefCell::new(None) };
    /// macOS doesn't keep this alive for us.
    static LISTENER: RefCell<Option<Retained<Listener>>> = const { RefCell::new(None) };
}

define_class!(
    // SAFETY: NSObject has no special rules for its subclasses, and Listener doesn't implement Drop.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "SidelapListener"]
    struct Listener;

    unsafe impl NSObjectProtocol for Listener {}

    unsafe impl NSApplicationDelegate for Listener {
        #[unsafe(method(applicationDidFinishLaunching:))]
        fn launched(&self, _: &NSNotification) {
            stop(self.mtm()); // for prepare, which only waits for this
        }

        /// Finder, Spotlight and the Dock don't start a second copy but tell the first.
        #[unsafe(method(applicationShouldHandleReopen:hasVisibleWindows:))]
        fn opened_again(&self, _app: &NSApplication, _visible: bool) -> bool {
            if let Some(open) = OPEN.with_borrow(|open| open.clone()) {
                open();
            }
            false
        }
    }
);

/// Call first in the long-running part, on the main thread.
pub fn prepare() {
    let main = MainThreadMarker::new().expect("not on the main thread");
    let app = NSApplication::sharedApplication(main);
    app.setActivationPolicy(NSApplicationActivationPolicy::Accessory); // in the menu bar, not in the Dock
    let listener: Retained<Listener> = unsafe { msg_send![Listener::alloc(main), init] };
    app.setDelegate(Some(ProtocolObject::from_ref(&*listener)));
    LISTENER.set(Some(listener));
    app.run(); // until it has launched: an icon made earlier can go missing over full-screen apps
    // Without a window in sight, macOS would slow us down, and the trackpad with us. The laptop may still sleep.
    let reason = NSString::from_str("Phones can connect at any moment");
    let options = NSActivityOptions::UserInitiatedAllowingIdleSystemSleep;
    std::mem::forget(NSProcessInfo::processInfo().beginActivityWithOptions_reason(options, &reason));
}

pub fn message(text: &str) {
    notice("Sidelap", text);
}

/// A small message that doesn't hold anything up. Returns whether macOS took it.
fn notice(title: &str, text: &str) -> bool {
    let [title, text, button] = [title, text, "OK"].map(CFString::from_str);
    CFUserNotification::display_notice(
        0.0,
        kCFUserNotificationNoteAlertLevel,
        None,
        None,
        None,
        Some(&title),
        Some(&text),
        Some(&button),
    ) == 0
}

/// Proof that this is the only copy.
pub struct OnlyOne {
    listener: UnixListener,
    /// Lets go by itself when the program ends, however that happens.
    _lock: File,
}

/// None if it is already running. That one then shows its window.
pub fn only_one(port: u16) -> Option<OnlyOne> {
    // This folder belongs to this person alone.
    let door = std::env::temp_dir().join(format!("sidelap-{port}"));
    let start = || -> Result<Option<OnlyOne>> {
        std::fs::create_dir_all(home())?;
        let lock = File::create(home().join(format!("running-{port}")))?;
        if lock.try_lock().is_err() {
            return Ok(None);
        }
        let _ = std::fs::remove_file(&door); // left behind by the previous copy
        Ok(Some(OnlyOne { listener: UnixListener::bind(&door)?, _lock: lock }))
    };
    match start() {
        Ok(Some(only_one)) => return Some(only_one),
        Ok(None) => {}
        Err(error) => {
            message(&format!("Sidelap can't start: {error}"));
            return None;
        }
    }
    // The other copy may have started only just now.
    for _ in 0..20 {
        if let Ok(mut other) = UnixStream::connect(&door) {
            let _ = other.read(&mut [0]); // until it has heard us
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    None
}

impl OnlyOne {
    /// Calls `open` whenever the person starts the app again.
    pub fn when_opened_again(self, open: impl Fn() + Send + Sync + 'static) {
        let open: Arc<dyn Fn() + Send + Sync> = Arc::new(open);
        OPEN.set(Some(open.clone()));
        std::thread::spawn(move || {
            let all = self; // the lock, too
            for _ in all.listener.incoming().flatten() {
                open();
            }
        });
    }
}

// ------------------------------------------------------------ staying on, quitting

/// Makes `run` return.
fn stop(main: MainThreadMarker) {
    let app = NSApplication::sharedApplication(main);
    app.stop(None);
    // It only notices once something else happens.
    let event = NSEvent::otherEventWithType_location_modifierFlags_timestamp_windowNumber_context_subtype_data1_data2(
        NSEventType::ApplicationDefined,
        NSPoint::new(0.0, 0.0),
        NSEventModifierFlags::empty(),
        0.0,
        0,
        None,
        0,
        0,
        0,
    );
    if let Some(event) = event {
        app.postEvent_atStart(&event, true);
    }
}

/// macOS doesn't look for libraries next to a program.
pub fn only_own_libraries() {}

/// Only Windows has one.
pub fn system_folder() -> Option<String> {
    None
}

/// Can be called from any thread. Ends `run_until_quit`.
pub fn quit() {
    DispatchQueue::main().exec_async(|| stop(MainThreadMarker::new().expect("not on the main thread")));
}

pub fn run_until_quit() {
    if let Some(main) = MainThreadMarker::new() {
        NSApplication::sharedApplication(main).run();
    }
}

/// Not told yet: signing out of macOS ends us without a word.
pub fn before_shutdown(_then: impl Fn() + Send + Sync + 'static) {}

/// The icon in the menu bar. A click opens the menu, like every other icon there.
pub fn tray_icon() -> TrayIconBuilder {
    const SQUARES: &str = r#"<rect x="2.5" y="8.5" width="13" height="13" rx="3.6"/><rect x="8.5" y="2.5" width="13" height="13" rx="3.6"/>"#;
    // Only its shape counts: macOS makes it black or white, whichever can be seen.
    // 18 points, twice as fine for sharp screens.
    let icon = symbols::render(SQUARES, 36).and_then(|pixels| Icon::from_rgba_with_scale(pixels, 36, 36, 2.0).ok());
    TrayIconBuilder::new().with_icon_templated(icon.expect("bad built-in icon"))
}

/// Says something to the person at the laptop. Returns whether macOS took it.
pub fn teller(_tray: &TrayIcon) -> impl Fn(&str, &str) -> bool + Send + Sync + 'static {
    notice
}

// ------------------------------------------------------------------- a new version

/// This system's file on the download page.
pub const DOWNLOAD: &str = "Sidelap.zip";

pub fn download_spot() -> PathBuf {
    home().join("update.zip")
}

fn run(program: &str, arguments: &[&OsStr]) -> Result<()> {
    let done = Command::new(program).args(arguments).status()?;
    if done.success() { Ok(()) } else { Err(Error::other(format!("{program} said no"))) }
}

/// Puts a downloaded copy in the place of this one and starts it. If that fails, this one stays.
pub fn change_to(new: &Path, arguments: &[String]) -> Result<()> {
    let program = std::env::current_exe()?;
    let app = program.ancestors().nth(3).filter(|app| app.extension().is_some_and(|kind| kind == "app"));
    // macOS runs a downloaded app from a made-up place until the person moves it somewhere.
    let app = app.filter(|app| !app.to_string_lossy().contains("/AppTranslocation/"));
    let app = app.ok_or_else(|| Error::other("Move Sidelap to your Applications folder first."))?;
    // Next to the app, so that putting it in place is only a change of name.
    let folder = app.with_file_name(".Sidelap update");
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir(&folder)?;
    let done = swap(app, new, &folder, arguments);
    let _ = std::fs::remove_dir_all(&folder); // by now with the old copy in it
    done
}

fn swap(app: &Path, zip: &Path, folder: &Path, arguments: &[String]) -> Result<()> {
    run("/usr/bin/ditto", &["-x".as_ref(), "-k".as_ref(), zip.as_ref(), folder.as_ref()])?;
    let (new, old) = (folder.join("Sidelap.app"), folder.join("old.app"));
    run("/usr/bin/codesign", &["--verify".as_ref(), "--strict".as_ref(), new.as_ref()])?;
    std::fs::rename(app, &old)?;
    let start = || {
        let mut all: Vec<&OsStr> = vec!["-n".as_ref(), app.as_ref(), "--args".as_ref()];
        all.extend(arguments.iter().map(OsStr::new));
        run("/usr/bin/open", &all)
    };
    let done = std::fs::rename(&new, app).and_then(|()| start());
    if done.is_err() {
        let _ = std::fs::rename(app, &new);
        std::fs::rename(&old, app)?;
    }
    done
}

/// Waits until the version before this one has quit.
pub fn wait_for_end(process: u32) {
    for _ in 0..150 {
        if unsafe { libc::kill(process as libc::pid_t, 0) } != 0 {
            return;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// The old copy is already gone.
pub fn clean_up() {}

// ------------------------------------------------------------------ the window

pub fn bring_to_front(process: u32) {
    if let Some(app) = NSRunningApplication::runningApplicationWithProcessIdentifier(process as libc::pid_t) {
        app.activateWithOptions(NSApplicationActivationOptions::ActivateAllWindows);
    }
}

/// The window comes forward by itself when it opens.
pub fn allow_in_front(_process: u32) {}

pub fn with_console(command: &mut Command) -> &mut Command {
    command
}

pub fn without_console(command: &mut Command) -> &mut Command {
    command
}

/// Whether "Reduce motion" is off.
pub fn animations_on() -> bool {
    !NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion()
}

/// The Mac's own typeface, which has every weight in one file.
pub fn typeface(semibold: bool) -> Option<FontData> {
    let font = std::fs::read("/System/Library/Fonts/SFNS.ttf").ok()?;
    let weight = if semibold { 600.0 } else { 400.0 };
    let tweak = FontTweak { coords: VariationCoords::new([(b"wght", weight)]), ..Default::default() };
    Some(FontData::from_owned(font).tweak(tweak))
}

// ------------------------------------------------------------- pressing keys

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    fn AXIsProcessTrusted() -> u8;
    fn AXIsProcessTrustedWithOptions(options: Option<&CFDictionary<CFString, CFBoolean>>) -> u8;
}

/// Whether the person has let us press keys and move the mouse.
pub fn may_press_keys() -> bool {
    unsafe { AXIsProcessTrusted() != 0 }
}

/// Puts us in the list of programs that want to, and shows that list.
pub fn ask_for_access() {
    let prompt = CFString::from_str("AXTrustedCheckOptionPrompt");
    let options: CFRetained<CFDictionary<CFString, CFBoolean>> =
        CFDictionary::from_slices(&[&*prompt], &[CFBoolean::new(true)]);
    unsafe { AXIsProcessTrustedWithOptions(Some(&options)) };
    let list = "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility";
    let _ = Command::new("/usr/bin/open").arg(list).status();
}

// ------------------------------------------------------------------ odds and ends

pub fn fill_random(bytes: &mut [u8]) -> Result<()> {
    unsafe { libc::arc4random_buf(bytes.as_mut_ptr().cast(), bytes.len()) };
    Ok(())
}

/// Year, month, day, hour, minute and second.
pub fn local_time() -> [u16; 6] {
    unsafe {
        let (now, mut parts) = (libc::time(std::ptr::null_mut()), std::mem::zeroed::<libc::tm>());
        libc::localtime_r(&now, &mut parts);
        let [year, month] = [parts.tm_year + 1900, parts.tm_mon + 1];
        [year, month, parts.tm_mday, parts.tm_hour, parts.tm_min, parts.tm_sec].map(|part| part as u16)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_time_random_numbers_and_typeface_are_there() {
        let [year, month, day, hour, minute, second] = local_time();
        assert!(year >= 2026 && (1..=12).contains(&month) && (1..=31).contains(&day));
        assert!(hour < 24 && minute < 60 && second < 61);
        let mut bytes = [0; 32];
        fill_random(&mut bytes).unwrap();
        assert_ne!(bytes, [0; 32]);
        assert!(typeface(true).is_some() && typeface(false).is_some());
        println!("may press keys: {}, animations: {}", may_press_keys(), animations_on());
    }

    #[test]
    fn a_second_copy_wakes_the_first() {
        let port = 18799;
        let (heard, hearing) = std::sync::mpsc::channel();
        let first = only_one(port).unwrap();
        first.when_opened_again(move || heard.send(()).unwrap());
        assert!(only_one(port).is_none());
        hearing.recv_timeout(Duration::from_secs(5)).unwrap();
        let _ = std::fs::remove_file(home().join(format!("running-{port}")));
    }
}
