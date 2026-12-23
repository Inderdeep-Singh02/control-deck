//! Parts of macOS that Apple keeps to itself. Each is looked up while running, because a future macOS
//! may not have it.

use std::ffi::{CString, c_void};
use std::mem::transmute;
use std::ptr::null;

use objc2_core_graphics::CGDirectDisplayID;

fn find(library: &str, function: &str) -> Option<*mut c_void> {
    let library = CString::new(format!("/System/Library/PrivateFrameworks/{library}")).ok()?;
    let function = CString::new(function).ok()?;
    unsafe {
        let library = libc::dlopen(library.as_ptr(), libc::RTLD_LAZY);
        if library.is_null() {
            return None;
        }
        Some(libc::dlsym(library, function.as_ptr())).filter(|found| !found.is_null())
    }
}

const SCREENS: &str = "DisplayServices.framework/DisplayServices";

/// From 0 to 1, for a laptop's own screen.
pub fn brightness(screen: CGDirectDisplayID) -> Option<f32> {
    let get = find(SCREENS, "DisplayServicesGetBrightness")?;
    let mut level = 0.0;
    let status = unsafe {
        transmute::<*mut c_void, unsafe extern "C" fn(CGDirectDisplayID, *mut f32) -> i32>(get)(screen, &mut level)
    };
    (status == 0).then_some(level)
}

/// Returns whether the screen took it.
pub fn set_brightness(screen: CGDirectDisplayID, level: f32) -> bool {
    let Some(set) = find(SCREENS, "DisplayServicesSetBrightness") else { return false };
    unsafe { transmute::<*mut c_void, unsafe extern "C" fn(CGDirectDisplayID, f32) -> i32>(set)(screen, level) == 0 }
}

/// Returns whether macOS knows how.
pub fn lock_screen() -> bool {
    let Some(lock) = find("login.framework/Versions/Current/login", "SACLockScreenImmediate") else { return false };
    unsafe { transmute::<*mut c_void, unsafe extern "C" fn() -> i32>(lock)() };
    true
}

/// Unlike the media key, which does the opposite of what it did last. Returns whether macOS took it.
pub fn play(on: bool) -> bool {
    let Some(tell) = find("MediaRemote.framework/MediaRemote", "MRMediaRemoteSendCommand") else { return false };
    let command = if on { 0 } else { 1 };
    unsafe { transmute::<*mut c_void, unsafe extern "C" fn(u32, *const c_void) -> u8>(tell)(command, null()) != 0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn this_macos_still_has_them() {
        for (library, function) in [
            (SCREENS, "DisplayServicesGetBrightness"),
            (SCREENS, "DisplayServicesSetBrightness"),
            ("login.framework/Versions/Current/login", "SACLockScreenImmediate"),
            ("MediaRemote.framework/MediaRemote", "MRMediaRemoteSendCommand"),
        ] {
            assert!(find(library, function).is_some(), "{function}");
        }
        assert!(find(SCREENS, "NothingLikeIt").is_none());
    }
}
