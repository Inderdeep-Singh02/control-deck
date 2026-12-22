//! data\log.txt. Never holds the key or anything typed.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use windows::Win32::System::SystemInformation::GetLocalTime;

static FILE: OnceLock<PathBuf> = OnceLock::new();

pub fn open(data: &Path) {
    let path = data.join("log.txt");
    if std::fs::metadata(&path).is_ok_and(|file| file.len() > 1 << 20) {
        let _ = std::fs::rename(&path, data.join("log.old.txt"));
    }
    let _ = FILE.set(path);
    std::panic::set_hook(Box::new(|crash| log(format!("crashed: {crash}"))));
}

pub fn log(message: impl AsRef<str>) {
    let Some(path) = FILE.get() else { return };
    let now = unsafe { GetLocalTime() };
    if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(
            file,
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02}  {}",
            now.wYear, now.wMonth, now.wDay, now.wHour, now.wMinute, now.wSecond, message.as_ref()
        );
    }
}
