//! Bringing back the last used window of an app that is already open.

use windows::Win32::Foundation::{HWND, LPARAM};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows::Win32::Storage::EnhancedStorage::{PKEY_AppUserModel_ID, PKEY_Link_TargetParsingPath};
use windows::Win32::UI::Shell::IShellItem2;
use windows::Win32::UI::Shell::PropertiesSystem::{IPropertyStore, SHGetPropertyStoreForWindow};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::BOOL;

use super::pc::{shell_item, take_text};
use super::sound::source_of;

/// Whether it is a window people would find in the taskbar, on the desktop they are looking at.
unsafe fn is_real(window: HWND) -> bool {
    unsafe {
        let style = GetWindowLongPtrW(window, GWL_EXSTYLE) as u32;
        let owned = GetWindow(window, GW_OWNER).is_ok_and(|owner| IsWindowVisible(owner).as_bool());
        let listed = style & WS_EX_APPWINDOW.0 != 0 || (style & WS_EX_TOOLWINDOW.0 == 0 && !owned);
        let mut cloaked = 0u32; // on another desktop, or a Store app that is asleep
        let _ = DwmGetWindowAttribute(window, DWMWA_CLOAKED, &mut cloaked as *mut u32 as _, size_of::<u32>() as u32);
        IsWindowVisible(window).as_bool()
            && listed
            && cloaked == 0
            && GetWindowTextLengthW(window) > 0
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

struct App {
    id: String,
    /// Unless it is a Store app.
    program: Option<String>,
}

impl App {
    fn new(id: &str) -> Option<Self> {
        let item: IShellItem2 = shell_item(&format!("shell:AppsFolder\\{id}"))?;
        let program = unsafe { item.GetString(&PKEY_Link_TargetParsingPath) }.ok().map(take_text);
        Some(Self { id: id.into(), program: program.filter(|program| program.to_lowercase().ends_with(".exe")) })
    }

    fn has(&self, window: HWND) -> bool {
        if let Some(own) = own_id(window) {
            if own.eq_ignore_ascii_case(&self.id) {
                return true;
            }
            // Websites installed as apps share their browser's program.
            if own.contains("._crx_") || Self::new(&own).is_some() {
                return false;
            }
        }
        let mut pid = 0;
        unsafe { GetWindowThreadProcessId(window, Some(&mut pid)) };
        match source_of(pid) {
            Some((Some(store_app), _)) => store_app.eq_ignore_ascii_case(&self.id),
            Some((None, path)) => self.program.as_ref().is_some_and(|program| program.eq_ignore_ascii_case(&path)),
            None => false,
        }
    }
}

/// Of windows from front to back, whether each is minimised: the one used last. Windows puts a window
/// at the very end when it is minimised.
fn last_used(minimised: &[bool]) -> Option<usize> {
    minimised.iter().position(|minimised| !minimised).or(minimised.len().checked_sub(1))
}

/// Returns whether there was a window. Call right after making sure we may bring one forward.
pub fn bring_back(app_id: &str) -> bool {
    let Some(app) = App::new(app_id) else { return false };
    let windows: Vec<_> = windows().into_iter().filter(|&window| app.has(window)).collect();
    let minimised: Vec<_> = windows.iter().map(|&window| unsafe { IsIconic(window) }.as_bool()).collect();
    let Some(chosen) = last_used(&minimised) else { return false };
    unsafe {
        if minimised[chosen] {
            let _ = ShowWindowAsync(windows[chosen], SW_RESTORE); // an app that hangs must not hold us up
        }
        // If it is asking something, that question has to be in front.
        SetForegroundWindow(GetLastActivePopup(windows[chosen])).as_bool()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pc;

    #[test]
    fn the_window_used_last_is_chosen() {
        assert_eq!(last_used(&[]), None);
        assert_eq!(last_used(&[false, false, true]), Some(0));
        assert_eq!(last_used(&[true, false, true]), Some(1));
        assert_eq!(last_used(&[true, true, true]), Some(2));
    }

    #[test]
    fn open_windows_are_matched_to_apps() {
        pc::prepare_thread();
        let apps = pc::installed_apps();
        for window in windows() {
            let mine: Vec<_> = apps.iter().filter(|app| App::new(&app.id).unwrap().has(window)).collect();
            println!("{:?}: {:?}", own_id(window), mine.iter().map(|app| &app.name).collect::<Vec<_>>());
        }
        assert!(App::new("nothing like it").is_none());
    }
}
