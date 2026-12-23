//! The dictionaries macOS describes batteries and networks with.

use objc2_core_foundation::{CFArray, CFDictionary, CFNumber, CFRetained, CFString, CFType};

pub struct Facts(CFRetained<CFDictionary<CFString, CFType>>);

impl Facts {
    /// # Safety
    /// All keys must be text, as they are in everything IOKit and SystemConfiguration return.
    pub unsafe fn new(dictionary: CFRetained<CFDictionary>) -> Self {
        Self(unsafe { CFRetained::cast_unchecked(dictionary) })
    }

    fn get(&self, key: &str) -> Option<CFRetained<CFType>> {
        self.0.get(&CFString::from_str(key))
    }

    pub fn text(&self, key: &str) -> Option<String> {
        self.get(key)?.downcast::<CFString>().ok().map(|text| text.to_string())
    }

    pub fn number(&self, key: &str) -> Option<i64> {
        self.get(key)?.downcast::<CFNumber>().ok()?.as_i64()
    }

    /// A list of texts.
    pub fn texts(&self, key: &str) -> Vec<String> {
        let Some(Ok(list)) = self.get(key).map(|list| list.downcast::<CFArray>()) else { return Vec::new() };
        texts_in(list)
    }
}

pub fn texts_in(list: CFRetained<CFArray>) -> Vec<String> {
    // Everything in a property list is a CFType, so asking each one what it is, is safe.
    let list: CFRetained<CFArray<CFType>> = unsafe { CFRetained::cast_unchecked(list) };
    let text = |index| list.get(index)?.downcast::<CFString>().ok().map(|text| text.to_string());
    (0..list.len()).filter_map(text).collect()
}
