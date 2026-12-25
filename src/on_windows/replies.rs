//! Sends a message to a coding session as if it was typed there.
//!
//! Nothing is typed into whatever happens to be in front. In the Claude app the page's address says which
//! session it shows, and its message box is filled through Windows' accessibility interface. A session in
//! a terminal gets the keys from its own console, whichever tab or window that is in.

use std::thread::sleep;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{CloseHandle, GENERIC_READ, GENERIC_WRITE, HWND, LPARAM};
use windows::Win32::Storage::FileSystem::{CreateFileW, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::System::Console::*;
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::Input::KeyboardAndMouse::VK_RETURN;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, BSTR, Result, w};

use super::{pc, sound};
use crate::fault::{Done, Fault, say};
use crate::sessions::Way;

pub const WORKS: bool = true;

/// One of the classes of the message box in the Claude app, and what the button next to it may be called.
const BOX: &str = "ProseMirror";
const SEND: [&str; 2] = ["Send", "Send message"];
/// The app may have to open the session first, and to begin describing its page.
const OPENING: Duration = Duration::from_secs(9);

const LEFT_THERE: &str = "Your text is in the message box on the laptop, but couldn't be sent.";
const NO_LONGER_FREE: &str = "That session just went on by itself, so nothing was sent.";

/// `is_free` says whether the session still waits for a message, and for nothing else.
pub fn send(way: &Way, text: &str, is_free: &dyn Fn() -> bool) -> Done {
    match way {
        Way::App(id) => to_app(id, text, is_free),
        Way::Terminal(pid) => to_terminal(*pid, text, is_free),
    }
}

// --------------------------------------------------------------- the Claude app

struct App(IUIAutomation2);

impl App {
    fn new() -> Result<Self> {
        unsafe {
            let automation: IUIAutomation2 = CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)?;
            automation.SetConnectionTimeout(1500)?; // never wait on a hung app
            automation.SetTransactionTimeout(2000)?;
            Ok(Self(automation))
        }
    }

    fn all(&self, inside: &IUIAutomationElement, what: UIA_PROPERTY_ID, is: impl Into<VARIANT>) -> Vec<IUIAutomationElement> {
        let find = || unsafe {
            let found = inside.FindAll(TreeScope_Descendants, &self.0.CreatePropertyCondition(what, &is.into())?)?;
            (0..found.Length()?).map(|index| found.GetElement(index)).collect::<Result<Vec<_>>>()
        };
        find().unwrap_or_default()
    }

    /// The window that shows this session right now.
    fn window_with(&self, id: &str) -> Option<IUIAutomationElement> {
        let windows = windows().into_iter().filter(|&window| !unsafe { IsIconic(window) }.as_bool());
        windows.filter_map(|window| unsafe { self.0.ElementFromHandle(window) }.ok()).find(|window| self.shows(window, id))
    }

    fn shows(&self, window: &IUIAutomationElement, id: &str) -> bool {
        let is_it = |address: String| address.split(['?', '#']).next().is_some_and(|path| path.trim_end_matches('/').ends_with(&format!("/{id}")));
        self.all(window, UIA_AutomationIdPropertyId, BSTR::from("RootWebArea")).iter().filter_map(|page| read(page).ok()).any(is_it)
    }

    fn boxes(&self, window: &IUIAutomationElement) -> Vec<IUIAutomationElement> {
        let mut fields = self.all(window, UIA_ControlTypePropertyId, UIA_EditControlTypeId.0);
        fields.retain(|field| unsafe { field.CurrentClassName() }.is_ok_and(|class| text_of(&class).split(' ').any(|class| class == BOX)));
        fields
    }

    /// The button that belongs to this box, and not one of the same name elsewhere.
    fn button(&self, near: &IUIAutomationElement) -> Option<IUIAutomationElement> {
        let walker = unsafe { self.0.ControlViewWalker() }.ok()?;
        let mut around = near.clone();
        for _ in 0..6 {
            around = unsafe { walker.GetParentElement(&around) }.ok()?;
            let is_it = |found: &IUIAutomationElement| unsafe {
                found.CurrentName().is_ok_and(|name| SEND.contains(&&*text_of(&name))) && found.CurrentIsEnabled().is_ok_and(BOOL::as_bool)
            };
            if let Some(button) = self.all(&around, UIA_ControlTypePropertyId, UIA_ButtonControlTypeId.0).into_iter().find(is_it) {
                return Some(button);
            }
        }
        None
    }
}

fn text_of(text: &BSTR) -> String {
    String::from_utf16_lossy(text)
}

fn read(element: &IUIAutomationElement) -> Result<String> {
    unsafe {
        let value: IUIAutomationValuePattern = element.GetCurrentPatternAs(UIA_ValuePatternId)?;
        Ok(text_of(&value.CurrentValue()?))
    }
}

fn write(element: &IUIAutomationElement, text: &str) -> Result<()> {
    unsafe {
        let value: IUIAutomationValuePattern = element.GetCurrentPatternAs(UIA_ValuePatternId)?;
        value.SetValue(&BSTR::from(text))
    }
}

fn windows() -> Vec<HWND> {
    unsafe extern "system" fn look(window: HWND, found: LPARAM) -> BOOL {
        let mut class = [0u16; 64];
        unsafe {
            GetClassNameW(window, &mut class);
            if pc::from_wide(&class) == "Chrome_WidgetWin_1" && IsWindowVisible(window).as_bool() {
                (*(found.0 as *mut Vec<HWND>)).push(window);
            }
        }
        true.into()
    }
    let mut found = Vec::new();
    let _ = unsafe { EnumWindows(Some(look), LPARAM(&mut found as *mut Vec<HWND> as isize)) };
    let is_app = |window: &HWND| {
        let mut pid = 0;
        unsafe { GetWindowThreadProcessId(*window, Some(&mut pid)) };
        let program = sound::source_of(pid).map(|(_, path)| path).unwrap_or_default();
        program.rsplit(['\\', '/']).next().is_some_and(|name| name.eq_ignore_ascii_case(&app()))
    };
    found.retain(is_app);
    found
}

/// Tests stand in for the app with a page of their own. Nobody else can.
fn app() -> String {
    let stands_in = if cfg!(debug_assertions) { std::env::var("SIDELAP_TEST_APP").ok() } else { None };
    stands_in.unwrap_or_else(|| "claude.exe".into())
}

fn soon<T>(patience: Duration, mut look: impl FnMut() -> Option<T>) -> Option<T> {
    let late = Instant::now() + patience;
    loop {
        if let Some(found) = look() {
            return Some(found);
        }
        if Instant::now() > late {
            return None;
        }
        sleep(Duration::from_millis(120));
    }
}

/// The app may write spaces its own way.
fn same(one: &str, other: &str) -> bool {
    let letters = |text: &str| text.chars().filter(|letter| !letter.is_whitespace() && *letter != '\u{200b}').collect::<String>();
    letters(one) == letters(other)
}

fn to_app(id: &str, text: &str, is_free: &dyn Fn() -> bool) -> Done {
    let broken = |error: windows::core::Error| Fault::Other(format!("the Claude app: {error}"));
    let app = App::new().map_err(broken)?;
    let mut window = app.window_with(id);
    if window.is_none() && app_can_be_opened() {
        pc::open_target(&format!("claude://code/continue?session={id}"))?;
    }
    let found = soon(OPENING, || {
        let window = window.take().or_else(|| app.window_with(id))?;
        let boxes = app.boxes(&window);
        (!boxes.is_empty()).then_some((window, boxes))
    });
    let Some((window, boxes)) = found else {
        return say("Couldn't open that session in the Claude app.");
    };
    // Side by side, there is no telling whose box is whose.
    let [field] = &boxes[..] else {
        return say("The Claude app shows several sessions side by side. Show just one and try again.");
    };
    if !read(field).map_err(broken)?.trim().is_empty() {
        return say("There is unsent text in that session on the laptop. Send or delete it first.");
    }
    write(field, text).map_err(broken)?;
    if soon(Duration::from_millis(900), || read(field).ok().filter(|there| same(there, text))).is_none() {
        let _ = write(field, "");
        return say("The Claude app didn't take the text.");
    }
    let Some(button) = soon(Duration::from_millis(2500), || app.button(field)) else {
        return say(LEFT_THERE);
    };
    if !is_free() || !app.shows(&window, id) {
        let _ = write(field, "");
        return say(NO_LONGER_FREE);
    }
    let press = || unsafe { button.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId)?.Invoke() };
    press().map_err(broken)?;
    match soon(Duration::from_secs(3), || read(field).ok().is_none_or(|left| !same(&left, text)).then_some(())) {
        Some(()) => Ok(()),
        None => say(LEFT_THERE),
    }
}

fn app_can_be_opened() -> bool {
    app() == "claude.exe"
}

// ------------------------------------------------------------------ a terminal

/// While we share a session's console, its Ctrl+C must not end us as well.
unsafe extern "system" fn stay(_: u32) -> BOOL {
    true.into()
}

fn type_into(pid: u32, keys: &str) -> Result<()> {
    let record = |unit: u16, down: bool| {
        let enter = unit == 13;
        INPUT_RECORD {
            EventType: KEY_EVENT as u16,
            Event: INPUT_RECORD_0 {
                KeyEvent: KEY_EVENT_RECORD {
                    bKeyDown: down.into(),
                    wRepeatCount: 1,
                    wVirtualKeyCode: if enter { VK_RETURN.0 } else { 0 },
                    wVirtualScanCode: if enter { 28 } else { 0 },
                    uChar: KEY_EVENT_RECORD_0 { UnicodeChar: unit },
                    dwControlKeyState: 0,
                },
            },
        }
    };
    let records: Vec<INPUT_RECORD> = keys.encode_utf16().flat_map(|unit| [record(unit, true), record(unit, false)]).collect();
    unsafe {
        let _ = FreeConsole();
        SetConsoleCtrlHandler(Some(stay), true)?;
        let typed = AttachConsole(pid).and_then(|()| {
            let access = (GENERIC_READ | GENERIC_WRITE).0;
            let input = CreateFileW(w!("CONIN$"), access, FILE_SHARE_READ | FILE_SHARE_WRITE, None, OPEN_EXISTING, FILE_FLAGS_AND_ATTRIBUTES(0), None)?;
            let mut many = 0;
            let mut typed = Ok(());
            // A long text doesn't fit into a console at once.
            for part in records.chunks(400) {
                typed = typed.and_then(|()| WriteConsoleInputW(input, part, &mut many));
                sleep(Duration::from_millis(10));
            }
            let _ = CloseHandle(input);
            typed
        });
        let _ = FreeConsole();
        let _ = SetConsoleCtrlHandler(Some(stay), false);
        typed
    }
}

fn to_terminal(pid: u32, text: &str, is_free: &dyn Fn() -> bool) -> Done {
    let reach = |keys: &str| {
        type_into(pid, keys).map_err(|error| {
            crate::journal::log(format!("could not type into a session: {error}"));
            Fault::Say("Couldn't reach its terminal. It may run as administrator.".into())
        })
    };
    reach(text)?;
    // Right behind the text, Enter would count as a line of it.
    sleep(Duration::from_millis(500));
    // In front of a question, Enter would answer it.
    if !is_free() {
        return say("That session went on by itself. Your text is there, but wasn't sent.");
    }
    reach("\r")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spaces_make_no_difference() {
        assert!(same("Go\u{a0} on, then\n", " Go on, then"));
        assert!(!same("Go on", "Go"));
    }
}
