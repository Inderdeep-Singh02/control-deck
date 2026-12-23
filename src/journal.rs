//! data/log.txt. Never holds the key or anything typed.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use crate::host;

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
    let [year, month, day, hour, minute, second] = host::local_time();
    if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let message = message.as_ref();
        let _ = writeln!(file, "{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}:{second:02}  {message}");
    }
}
