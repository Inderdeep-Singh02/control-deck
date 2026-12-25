//! What YouTube shows in the front tab of a browser, and its own buttons.
//!
//! Browsers tell Windows what plays, but not everything and not always right: some of its tabs ignore
//! Windows' commands, and a preview that starts under the mouse can take the place of the real video.
//! The page itself knows better. This reads it through Windows' accessibility interface, so the mouse,
//! keyboard and window in front are left alone. Call from the same thread as media.rs.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HWND, LPARAM};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, BSTR, Interface, Result};

use super::pc::from_wide;
use super::sound;
use crate::update;

const PLAY: &str = "ytp-play-button ytp-button";
const NEXT: &str = "ytp-next-button ytp-button";
/// A browser needs a moment to describe its page after a while of not being asked.
const WAKING_UP: Duration = Duration::from_millis(2500);

thread_local! {
    static AUTOMATION: RefCell<Option<IUIAutomation2>> = const { RefCell::new(None) };
}

fn automation() -> Result<IUIAutomation2> {
    AUTOMATION.with_borrow_mut(|kept| {
        if kept.is_none() {
            unsafe {
                let automation: IUIAutomation2 = CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)?;
                automation.SetConnectionTimeout(1000)?; // never wait on a hung browser
                automation.SetTransactionTimeout(1500)?;
                *kept = Some(automation);
            }
        }
        Ok(kept.clone().unwrap())
    })
}

/// A browser window with YouTube in front.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Tab {
    window: isize,
    pub title: String,
}

/// What such a tab is on.
#[derive(Clone, Debug, PartialEq)]
pub struct Video {
    pub id: String,
    pub title: String,
    pub by: String,
    pub playing: bool,
    /// In ms. The page only says this while it shows its controls, as it does when paused.
    pub position: i64,
    /// None for a live stream.
    pub length: Option<i64>,
}

/// "(3) A song - YouTube - Google Chrome" is about "A song". None for other sites, and for YouTube's own
/// front page.
fn video_title(window: &str) -> Option<&str> {
    let (title, rest) = window.rsplit_once(" - YouTube")?;
    if !(rest.is_empty() || rest.starts_with(" - ") || rest.starts_with(" and ")) {
        return None; // YouTube Music, or a video about YouTube on another site
    }
    let counted = title.strip_prefix('(').and_then(|rest| rest.split_once(") "));
    let title = counted.filter(|(count, _)| count.trim_end_matches('+').parse::<u32>().is_ok()).map_or(title, |(_, title)| title);
    Some(title.trim()).filter(|title| !title.is_empty())
}

/// Browser windows with YouTube in the front tab, the one used last first.
pub fn tabs() -> Vec<Tab> {
    unsafe extern "system" fn look(window: HWND, found: LPARAM) -> BOOL {
        unsafe {
            let mut text = [0u16; 400];
            GetClassNameW(window, &mut text);
            // Chrome, Edge, Brave and others share this name.
            if from_wide(&text) == "Chrome_WidgetWin_1" && IsWindowVisible(window).as_bool() {
                text = [0; 400];
                GetWindowTextW(window, &mut text);
                if let Some(title) = video_title(&from_wide(&text)) {
                    (*(found.0 as *mut Vec<Tab>)).push(Tab { window: window.0 as isize, title: title.into() });
                }
            }
        }
        true.into()
    }
    let mut found = Vec::new();
    let _ = unsafe { EnumWindows(Some(look), LPARAM(&mut found as *mut Vec<Tab> as isize)) };
    found
}

/// A video's address holds its ID.
fn id_in(address: &str) -> Option<&str> {
    let rest = address.split_once("://")?.1.split_once("youtube.com/")?;
    if !matches!(rest.0, "" | "www." | "m.") {
        return None;
    }
    let after = |start: &str| rest.1.strip_prefix(start);
    let id = match after("watch?") {
        Some(query) => query.split(['&', '#']).find_map(|part| part.strip_prefix("v="))?,
        None => after("shorts/").or_else(|| after("live/"))?.split(['?', '/', '#', '&']).next()?,
    };
    let fits = id.len() == 11 && id.bytes().all(|letter| letter.is_ascii_alphanumeric() || b"-_".contains(&letter));
    fits.then_some(id)
}

/// "1 Minutes 19 Seconds of 10 Minutes 34 Seconds" starts with 79 seconds.
fn seconds_in(time: &str) -> Option<i64> {
    let words: Vec<_> = time.split(" of ").next()?.split_whitespace().collect();
    let mut seconds = None;
    for pair in words.chunks(2) {
        let [number, unit] = pair else { return None };
        let length = [("Second", 1), ("Minute", 60), ("Hour", 3600), ("Day", 86400)].into_iter().find(|(name, _)| unit.starts_with(name))?.1;
        seconds = Some(seconds.unwrap_or(0) + number.parse::<i64>().ok()? * length);
    }
    seconds
}

fn text(text: Result<BSTR>) -> String {
    text.map(|text| String::from_utf16_lossy(&text)).unwrap_or_default()
}

impl Tab {
    fn page(&self) -> Result<IUIAutomationElement> {
        unsafe { automation()?.ElementFromHandle(HWND(self.window as _)) }
    }

    /// Whether this is a window of the browser that calls itself this in Windows' media controls.
    pub fn is_of(&self, app: &str) -> bool {
        let mut pid = 0;
        unsafe { GetWindowThreadProcessId(HWND(self.window as _), Some(&mut pid)) };
        let Some((_, program)) = sound::source_of(pid) else { return false };
        let program = program.rsplit('\\').next().unwrap_or_default().to_lowercase();
        // Edge's program is msedge.exe.
        let name = program.trim_end_matches(".exe").trim_start_matches("ms");
        !name.is_empty() && app.to_lowercase().contains(name)
    }

    /// Whether a player with this title is this tab.
    pub fn shows(&self, title: &str) -> bool {
        let plain = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
        let title = plain(title);
        !title.is_empty() && plain(&self.title) == title
    }

    /// What it is on, or None if there is no video in it. A browser that wasn't asked for a while needs
    /// some `patience` first.
    pub fn look(&self, patience: Duration) -> Result<Option<Video>> {
        let end = Instant::now() + patience;
        loop {
            match self.read()? {
                None if Instant::now() < end => std::thread::sleep(Duration::from_millis(100)),
                answer => return Ok(answer),
            }
        }
    }

    fn read(&self) -> Result<Option<Video>> {
        let (automation, page) = (automation()?, self.page()?);
        unsafe {
            let is_page = automation.CreatePropertyCondition(UIA_ControlTypePropertyId, &VARIANT::from(UIA_DocumentControlTypeId.0))?;
            let pages = page.FindAll(TreeScope_Descendants, &is_page)?;
            let addresses = (0..pages.Length()?).filter_map(|index| {
                let value: IUIAutomationValuePattern = pages.GetElement(index).ok()?.GetCurrentPatternAs(UIA_ValuePatternId).ok()?;
                Some(text(value.CurrentValue()))
            });
            let Some(id) = addresses.filter_map(|address| id_in(&address).map(str::to_string)).next() else { return Ok(None) };
            let Some(button) = find(&page, UIA_ClassNamePropertyId, PLAY)? else { return Ok(None) };
            let range = |element: IUIAutomationElement| -> Option<(f64, f64)> {
                let range: IUIAutomationRangeValuePattern = element.GetCurrentPatternAs(UIA_RangeValuePatternId).ok()?;
                Some((range.CurrentValue().ok()?, range.CurrentMaximum().ok()?))
            };
            let (at, end) = find(&page, UIA_ClassNamePropertyId, "ytp-progress-bar")?.and_then(range).unwrap_or_default();
            // Its slider says so too, but often stays behind.
            let time = find(&page, UIA_ClassNamePropertyId, "ytp-time-contents")?.and_then(|time| seconds_in(&text(time.CurrentName())));
            let live = find(&page, UIA_ClassNamePropertyId, "ytp-live-badge ytp-button")?.is_some();
            let by = find(&page, UIA_AutomationIdPropertyId, "owner")?.map(|owner| names_in(&automation, &owner)).transpose()?;
            Ok(Some(Video {
                id,
                title: self.title.clone(),
                by: by.unwrap_or_default(),
                playing: text(button.CurrentName()).starts_with("Pause"),
                position: time.unwrap_or(at as i64) * 1000,
                length: Some((end * 1000.0) as i64).filter(|length| !live && *length > 0),
            }))
        }
    }

    /// Presses play or pause if the video isn't as wanted yet, and says whether it had to.
    /// It is one button for both, so only its label says which it will do. This needs YouTube in English.
    pub fn press(&self, play: bool) -> Result<bool> {
        let end = Instant::now() + WAKING_UP;
        let button = loop {
            let page = self.page()?;
            if let Some(button) = find(&page, UIA_ClassNamePropertyId, PLAY)? {
                break button;
            }
            // With YouTube's logo there, the page is ready and has no player.
            if Instant::now() > end || find(&page, UIA_AutomationIdPropertyId, "logo")?.is_some() {
                return Ok(false);
            }
            std::thread::sleep(Duration::from_millis(100));
        };
        let wanted = text(unsafe { button.CurrentName() }).starts_with(if play { "Play" } else { "Pause" });
        if wanted {
            invoke(&button)?;
        }
        Ok(wanted)
    }

    /// The same, but makes sure that it worked, and says whether the video is as wanted now.
    pub fn press_surely(&self, play: bool) -> Result<bool> {
        for _ in 0..3 {
            self.press(play)?;
            let end = Instant::now() + Duration::from_millis(700);
            while Instant::now() < end {
                std::thread::sleep(Duration::from_millis(40)); // the page needs a moment to say so
                if self.look(Duration::ZERO)?.is_some_and(|video| video.playing == play) {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    pub fn next(&self) -> Result<bool> {
        let button = find(&self.page()?, UIA_ClassNamePropertyId, NEXT)?;
        button.map(|button| invoke(&button)).transpose().map(|pressed| pressed.is_some())
    }
}

fn invoke(button: &IUIAutomationElement) -> Result<()> {
    unsafe { button.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId)?.Invoke() }
}

fn find(within: &IUIAutomationElement, what: UIA_PROPERTY_ID, value: &str) -> Result<Option<IUIAutomationElement>> {
    let found = unsafe {
        let condition = automation()?.CreatePropertyCondition(what, &VARIANT::from(BSTR::from(value)))?;
        within.FindFirst(TreeScope_Descendants, &condition)
    };
    match found {
        Ok(element) => Ok(Some(element)),
        Err(error) if error.code().is_ok() => Ok(None), // finding nothing is an error too, one with an OK code
        Err(error) => Err(error),
    }
}

/// The first link in there that has a name.
fn names_in(automation: &IUIAutomation2, element: &IUIAutomationElement) -> Result<String> {
    unsafe {
        let is_link = automation.cast::<IUIAutomation>()?.CreatePropertyCondition(UIA_ControlTypePropertyId, &VARIANT::from(UIA_HyperlinkControlTypeId.0))?;
        let links = element.FindAll(TreeScope_Descendants, &is_link)?;
        let names = (0..links.Length()?).filter_map(|index| links.GetElement(index).ok()).map(|link| text(link.CurrentName()));
        Ok(names.map(|name| name.trim().to_string()).find(|name| !name.is_empty()).unwrap_or_default())
    }
}

static PICTURES: LazyLock<Mutex<HashMap<String, Option<Vec<u8>>>>> = LazyLock::new(Mutex::default);

/// The video's picture, once it has arrived from YouTube. Never waits for it.
pub fn picture(video: &str) -> Option<Vec<u8>> {
    let mut pictures = PICTURES.lock().unwrap();
    if let Some(known) = pictures.get(video) {
        return known.clone();
    }
    if pictures.len() >= 8 {
        pictures.clear();
    }
    pictures.insert(video.into(), None);
    let video = video.to_string();
    std::thread::spawn(move || {
        let picture = update::small_file(&format!("https://i.ytimg.com/vi/{video}/mqdefault.jpg"), 500_000).ok();
        if let Some(place) = PICTURES.lock().unwrap().get_mut(&video) {
            *place = picture;
        }
    });
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn videos_are_known_by_their_window() {
        assert_eq!(video_title("(166) A song - live - YouTube - Google Chrome"), Some("A song - live"));
        assert_eq!(video_title("(Official) A song - YouTube"), Some("(Official) A song"));
        assert_eq!(video_title("A song - YouTube and 3 more pages - Personal - Microsoft Edge"), Some("A song"));
        for other in ["YouTube - Google Chrome", "(3) YouTube - Google Chrome", "A song - YouTube Music - Google Chrome", "Mail"] {
            assert_eq!(video_title(other), None, "{other}");
        }
    }

    #[test]
    fn times_are_read() {
        assert_eq!(seconds_in("1 Minutes 19 Seconds of 10 Minutes 34 Seconds"), Some(79));
        assert_eq!(seconds_in("1 Hours 0 Minutes 2 Seconds of 2 Hours"), Some(3602));
        assert_eq!(seconds_in("0 Seconds"), Some(0));
        for other in ["", "1:19", "Live", "1 Minuten 19 Sekunden von 2"] {
            assert_eq!(seconds_in(other), None, "{other}");
        }
    }

    #[test]
    fn a_videos_address_holds_its_id() {
        for address in ["https://www.youtube.com/watch?v=jNQXAC9IVRw&t=4s", "https://www.youtube.com/watch?list=x&v=jNQXAC9IVRw",
            "https://www.youtube.com/shorts/jNQXAC9IVRw?a=b", "https://m.youtube.com/live/jNQXAC9IVRw"]
        {
            assert_eq!(id_in(address), Some("jNQXAC9IVRw"), "{address}");
        }
        for address in ["https://www.youtube.com/", "https://www.youtube.com/watch?v=short", "https://evil.example/youtube.com/watch?v=jNQXAC9IVRw",
            "https://www.youtube.com/watch?v=jNQXAC9IV/w", "https://evilyoutube.com/watch?v=jNQXAC9IVRw"]
        {
            assert_eq!(id_in(address), None, "{address}");
        }
    }
}
