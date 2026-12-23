//! Nothing to do here: a Mac that keeps programs from being reached asks about each one itself.

use crate::fault::Done;

pub fn lets_phones_in(_port: u16) -> Done<bool> {
    Ok(true)
}

pub fn ask(_port: u16) -> bool {
    true
}
