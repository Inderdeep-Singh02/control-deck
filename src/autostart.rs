//! "Start with Windows", for this person only.

use windows::Win32::System::Registry::*;
use windows::core::{PCWSTR, Result, w};

const RUN: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const NAME: PCWSTR = w!("ControlDeck");

pub fn is_on() -> bool {
    unsafe { RegGetValueW(HKEY_CURRENT_USER, RUN, NAME, RRF_RT_REG_SZ, None, None, None).is_ok() }
}

pub fn set(on: bool) -> Result<()> {
    unsafe {
        if !on {
            return RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN, NAME).ok();
        }
        let program = std::env::current_exe().unwrap_or_default();
        let command: Vec<u16> = format!("\"{}\" --tray\0", program.display()).encode_utf16().collect();
        let size = (command.len() * 2) as u32;
        RegSetKeyValueW(HKEY_CURRENT_USER, RUN, NAME, REG_SZ.0, Some(command.as_ptr() as _), size).ok()
    }
}
