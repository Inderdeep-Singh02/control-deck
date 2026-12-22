//! Presses YouTube's own play/pause button, because some of its tabs ignore Windows' media commands.
//!
//! Goes through Windows' accessibility interface, so the mouse, keyboard and window in front are left
//! alone. Only finds YouTube when it is the front tab of a browser window. Call from the same thread
//! as media.rs.

use std::cell::RefCell;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HWND, LPARAM};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, BSTR, Result};

use crate::pc::from_wide;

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

/// Browser windows with YouTube in the front tab.
fn windows() -> Vec<HWND> {
    unsafe extern "system" fn look(window: HWND, found: LPARAM) -> BOOL {
        unsafe {
            let mut text = [0u16; 400];
            GetClassNameW(window, &mut text);
            // Chrome, Edge, Brave and others share this name.
            if from_wide(&text) == "Chrome_WidgetWin_1" && IsWindowVisible(window).as_bool() {
                text = [0; 400];
                GetWindowTextW(window, &mut text);
                if from_wide(&text).contains("YouTube") {
                    (*(found.0 as *mut Vec<HWND>)).push(window);
                }
            }
        }
        true.into()
    }
    let mut found = Vec::new();
    let _ = unsafe { EnumWindows(Some(look), LPARAM(&mut found as *mut Vec<HWND> as isize)) };
    found
}

/// Presses the button wherever YouTube is not yet as wanted, and says whether there was one to press.
pub fn press(play: bool) -> Result<bool> {
    let windows = windows();
    if windows.is_empty() {
        return Ok(false);
    }
    let automation = automation()?;
    unsafe {
        let text = |text: &str| VARIANT::from(BSTR::from(text));
        let is_button =
            automation.CreatePropertyCondition(UIA_ClassNamePropertyId, &text("ytp-play-button ytp-button"))?;
        let is_logo = automation.CreatePropertyCondition(UIA_AutomationIdPropertyId, &text("logo"))?;
        // Finding nothing is an error too, one with an OK code.
        let find = |condition: &IUIAutomationCondition| -> Result<Vec<IUIAutomationElement>> {
            let mut found = Vec::new();
            for &window in &windows {
                match automation.ElementFromHandle(window)?.FindFirst(TreeScope_Descendants, condition) {
                    Ok(element) => found.push(element),
                    Err(error) if error.code().is_ok() => {}
                    Err(error) => return Err(error),
                }
            }
            Ok(found)
        };
        let end = Instant::now() + Duration::from_millis(2500);
        // A browser needs a moment to describe its page after a while of not being asked.
        let buttons = loop {
            let buttons = find(&is_button)?;
            if !buttons.is_empty() || Instant::now() > end {
                break buttons;
            }
            if find(&is_logo)?.len() == windows.len() {
                break buttons; // the pages are ready and none has a player, such as YouTube's front page
            }
            std::thread::sleep(Duration::from_millis(100));
        };
        // It is one button for both, so only its label says which it will do. This needs YouTube in English.
        let word = if play { "Play" } else { "Pause" };
        let mut pressed = false;
        for button in buttons {
            if button.CurrentName().is_ok_and(|name| String::from_utf16_lossy(&name).starts_with(word)) {
                button.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId)?.Invoke()?;
                pressed = true;
            }
        }
        Ok(pressed)
    }
}
