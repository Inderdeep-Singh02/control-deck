//! Where letters are on this keyboard. To macOS a key is a place, and on a French keyboard Z is where
//! others have W.

use std::ffi::{c_ulong, c_void};
use std::ptr::NonNull;

use dispatch2::run_on_main;
use objc2_core_foundation::{CFData, CFRetained, CFString, CFType};

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    static kTISPropertyUnicodeKeyLayoutData: &'static CFString;
    fn TISCopyCurrentASCIICapableKeyboardLayoutInputSource() -> Option<NonNull<CFType>>;
    fn TISGetInputSourceProperty(source: &CFType, name: &CFString) -> Option<NonNull<CFData>>;
    fn LMGetKbdType() -> u8;
    fn UCKeyTranslate(
        layout: *const c_void,
        key: u16,
        action: u16,
        held: u32,
        keyboard: u32,
        options: u32,
        dead: *mut u32,
        room: c_ulong,
        length: *mut c_ulong,
        text: *mut u16,
    ) -> i32;
}

/// What each key types by itself, by its code.
fn letters() -> Vec<Option<char>> {
    // macOS only answers this on the main thread.
    run_on_main(|_| unsafe {
        let Some(source) = TISCopyCurrentASCIICapableKeyboardLayoutInputSource() else { return Vec::new() };
        let source = CFRetained::from_raw(source);
        let Some(layout) = TISGetInputSourceProperty(&source, kTISPropertyUnicodeKeyLayoutData) else {
            return Vec::new();
        };
        let (layout, keyboard) = (layout.as_ref().byte_ptr().cast(), LMGetKbdType() as u32);
        let typed = |key| {
            let (mut dead, mut length, mut text) = (0, 0, [0u16; 4]);
            // 3: what the key shows. 1: accents don't wait for the next letter.
            let status = UCKeyTranslate(layout, key, 3, 0, keyboard, 1, &mut dead, 4, &mut length, text.as_mut_ptr());
            (status == 0 && length == 1).then(|| char::from_u32(text[0] as u32)).flatten()
        };
        (0..0x32).map(typed).collect()
    })
}

/// Moves the keys that stand for these letters to where they are on this keyboard.
pub fn adjust(codes: &mut [u16], letter_of: impl Fn(u16) -> Option<char>) {
    if codes.iter().any(|&code| letter_of(code).is_some()) {
        move_to(codes, letter_of, &letters());
    }
}

fn move_to(codes: &mut [u16], letter_of: impl Fn(u16) -> Option<char>, letters: &[Option<char>]) {
    for code in codes {
        let place = letter_of(*code).and_then(|letter| letters.iter().position(|&typed| typed == Some(letter)));
        if let Some(place) = place {
            *code = place as u16;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_move_with_the_keyboard() {
        // Z and W are swapped, and the rest is unknown.
        let french = |code| [(0x06, 'w'), (0x0D, 'z')].iter().find(|(place, _)| *place == code).map(|(_, letter)| *letter);
        let french: Vec<_> = (0..0x32).map(french).collect();
        let usual = |code| [(0x06, 'z'), (0x0D, 'w'), (0x08, 'c')].iter().find(|(place, _)| *place == code).map(|(_, letter)| *letter);
        let mut codes = [0x37, 0x06, 0x08];
        move_to(&mut codes, usual, &french);
        assert_eq!(codes, [0x37, 0x0D, 0x08]);
    }
}
