//! "Start with Windows", for this person only.

use windows::Win32::System::Registry::*;
use windows::core::{PCWSTR, Result, w};

const RUN: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const NAME: PCWSTR = w!("Sidelap");
/// What the app was called up to version 0.2.
const OLD_NAME: PCWSTR = w!("ControlDeck");

pub fn is_on() -> bool {
    let there = |name| unsafe { RegGetValueW(HKEY_CURRENT_USER, RUN, name, RRF_RT_REG_SZ, None, None, None).is_ok() };
    there(NAME) || there(OLD_NAME)
}

pub fn set(on: bool) -> Result<()> {
    unsafe {
        let had_old = RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN, OLD_NAME).is_ok();
        if !on {
            let gone = RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN, NAME).ok();
            return if had_old { Ok(()) } else { gone };
        }
        let program = std::env::current_exe().unwrap_or_default();
        let command: Vec<u16> = format!("\"{}\" --tray\0", program.display()).encode_utf16().collect();
        let size = (command.len() * 2) as u32;
        RegSetKeyValueW(HKEY_CURRENT_USER, RUN, NAME, REG_SZ.0, Some(command.as_ptr() as _), size).ok()
    }
}
