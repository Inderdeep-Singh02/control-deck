//! The person's own videos, for watching on a phone.
//!
//! A phone can only ask for something `find` came across, by an ID that doesn't say where it is. Files
//! are sent in the parts a phone asks for, so that it can jump around in a long one.

use std::collections::VecDeque;
use std::fs::{self, File, Metadata};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::task::{Context, Poll, ready};
use std::time::{Duration, Instant, SystemTime};

use axum::body::{Body, Bytes};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use http_body::{Frame, SizeHint};
use tokio::sync::watch;
use tokio::task::{JoinHandle, spawn_blocking};

/// What phones can play, though not every phone all of it.
const KINDS: [(&str, &str); 5] = [
    ("mp4", "video/mp4"),
    ("m4v", "video/mp4"),
    ("mov", "video/quicktime"),
    ("webm", "video/webm"),
    ("mkv", "video/x-matroska"),
];
/// The newest ones.
const MOST: usize = 60;
/// Folders in folders in folders.
const DEEPEST: usize = 3;
const LONGEST_LOOK: Duration = Duration::from_secs(4);
/// Full of other things, and never of someone's videos.
const NOT_IN: [&str; 3] = ["node_modules", "target", "__pycache__"];
const PART: usize = 256 << 10;

#[derive(Clone, Debug)]
pub struct Video {
    pub id: String,
    pub name: String,
    /// The folder it is in.
    pub place: String,
    pub path: PathBuf,
    pub size: u64,
    changed: SystemTime,
    kind: &'static str,
}

/// Looks through these folders, and what is in them.
pub fn find(folders: &[PathBuf]) -> Vec<Video> {
    let end = Instant::now() + LONGEST_LOOK;
    let mut found: Vec<Video> = Vec::new();
    let mut next: VecDeque<(PathBuf, usize)> = folders.iter().map(|folder| (folder.clone(), 0)).collect();
    while let Some((folder, depth)) = next.pop_front().filter(|_| Instant::now() < end) {
        for entry in fs::read_dir(&folder).into_iter().flatten().flatten() {
            let (name, Ok(about)) = (entry.file_name().to_string_lossy().into_owned(), entry.metadata()) else { continue };
            if name.starts_with('.') || about.is_symlink() || is_away(&about) {
                continue;
            }
            if about.is_file() {
                found.extend(video(entry.path(), &about));
            } else if depth < DEEPEST && !NOT_IN.contains(&name.as_str()) && !folders.contains(&entry.path()) {
                next.push_back((entry.path(), depth + 1));
            }
        }
    }
    found.sort_by_key(|video| std::cmp::Reverse(video.changed));
    found.truncate(MOST);
    found
}

fn video(path: PathBuf, about: &Metadata) -> Option<Video> {
    let ending = path.extension()?.to_string_lossy().to_lowercase();
    let (_, kind) = KINDS.into_iter().find(|(known, _)| *known == ending)?;
    let mut hasher = DefaultHasher::new();
    path.hash(&mut hasher);
    Some(Video {
        id: format!("{:016x}", hasher.finish()),
        name: path.file_stem()?.to_string_lossy().into_owned(),
        place: path.parent().and_then(Path::file_name).unwrap_or_default().to_string_lossy().into_owned(),
        size: about.len(),
        changed: about.modified().unwrap_or(SystemTime::UNIX_EPOCH),
        kind,
        path,
    })
    .filter(|video| video.size > 0)
}

/// Hidden, or only in the cloud: opening that would download it.
#[cfg(windows)]
fn is_away(about: &Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    use windows::Win32::Storage::FileSystem::*;
    let any = FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM | FILE_ATTRIBUTE_OFFLINE | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS;
    about.file_attributes() & any.0 != 0
}

#[cfg(not(windows))]
fn is_away(_: &Metadata) -> bool {
    false
}

/// The part of it that was asked for, or all of it.
pub async fn serve(video: Video, asked: Option<&str>, link: watch::Receiver<String>) -> Response {
    let opened = spawn_blocking(move || -> io::Result<_> {
        let file = File::open(&video.path)?;
        let size = file.metadata()?.len();
        Ok((file, size))
    });
    let Ok(Ok((mut file, size))) = opened.await else { return StatusCode::NOT_FOUND.into_response() };
    let headers = [
        (header::CONTENT_TYPE, video.kind),
        (header::ACCEPT_RANGES, "bytes"),
        (header::CACHE_CONTROL, "private, no-store"),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
    ];
    let (first, last) = match part(asked, size) {
        Asked::All => {
            let body = Body::new(Sending { file: Some(file), left: size, reading: None, link });
            return (headers, [(header::CONTENT_LENGTH, size)], body).into_response();
        }
        Asked::Part(first, last) => (first, last),
        Asked::Outside => {
            return (StatusCode::RANGE_NOT_SATISFIABLE, [(header::CONTENT_RANGE, format!("bytes */{size}"))]).into_response();
        }
    };
    if file.seek(SeekFrom::Start(first)).is_err() {
        return StatusCode::NOT_FOUND.into_response();
    }
    let left = last - first + 1;
    let about = [(header::CONTENT_RANGE, format!("bytes {first}-{last}/{size}")), (header::CONTENT_LENGTH, left.to_string())];
    let body = Body::new(Sending { file: Some(file), left, reading: None, link });
    (StatusCode::PARTIAL_CONTENT, headers, about, body).into_response()
}

#[derive(Debug, PartialEq)]
enum Asked {
    All,
    /// The first and the last byte.
    Part(u64, u64),
    Outside,
}

/// Reads a Range header. Anything unusual, such as several parts at once, may be answered with everything.
fn part(asked: Option<&str>, size: u64) -> Asked {
    let Some((first, last)) = asked.and_then(|asked| asked.trim().strip_prefix("bytes=")?.split_once('-')) else { return Asked::All };
    let number = |text: &str| text.trim().parse::<u64>().ok();
    let (first, last) = match (number(first), number(last)) {
        (Some(first), Some(last)) if first <= last => (first, last.min(size.saturating_sub(1))),
        (Some(first), None) if last.trim().is_empty() => (first, size.saturating_sub(1)),
        (None, Some(end)) if first.trim().is_empty() => {
            if end == 0 {
                return Asked::Outside;
            }
            (size.saturating_sub(end), size.saturating_sub(1))
        }
        _ => return Asked::All,
    };
    if first < size { Asked::Part(first, last) } else { Asked::Outside }
}

/// Reads on only when the phone has taken what was read, so a paused video costs nothing.
struct Sending {
    file: Option<File>,
    left: u64,
    reading: Option<JoinHandle<io::Result<(File, Bytes)>>>,
    /// With which the phone came. It ends with it.
    link: watch::Receiver<String>,
}

impl http_body::Body for Sending {
    type Data = Bytes;
    type Error = io::Error;

    fn poll_frame(mut self: Pin<&mut Self>, context: &mut Context) -> Poll<Option<io::Result<Frame<Bytes>>>> {
        let me = &mut *self;
        if me.link.has_changed().unwrap_or(true) {
            return Poll::Ready(Some(Err(io::ErrorKind::ConnectionAborted.into())));
        }
        if me.reading.is_none() {
            let Some(mut file) = me.file.take().filter(|_| me.left > 0) else { return Poll::Ready(None) };
            let most = me.left.min(PART as u64) as usize;
            me.reading = Some(spawn_blocking(move || {
                let mut bytes = vec![0; most];
                let length = file.read(&mut bytes)?;
                if length == 0 {
                    return Err(io::ErrorKind::UnexpectedEof.into()); // it was made shorter meanwhile
                }
                bytes.truncate(length);
                Ok((file, bytes.into()))
            }));
        }
        let read = ready!(Pin::new(me.reading.as_mut().unwrap()).poll(context));
        me.reading = None;
        Poll::Ready(Some(read.unwrap_or_else(|crashed| Err(io::Error::other(crashed))).map(|(file, bytes)| {
            me.left -= bytes.len() as u64;
            me.file = Some(file);
            Frame::data(bytes)
        })))
    }

    fn is_end_stream(&self) -> bool {
        self.left == 0
    }

    fn size_hint(&self) -> SizeHint {
        SizeHint::with_exact(self.left)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_videos_are_found_and_the_newest_come_first() {
        let home = std::env::temp_dir().join(format!("sidelap_videos_{}", std::process::id()));
        let _ = fs::remove_dir_all(&home);
        let write = |path: &str, days_ago: u64| {
            let path = home.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, "x").unwrap();
            let file = File::options().write(true).open(path).unwrap();
            file.set_modified(SystemTime::now() - Duration::from_secs(days_ago * 86400)).unwrap();
        };
        write("Videos/Old.mp4", 9);
        write("Videos/Trip/Day 1.MOV", 2);
        write("Videos/Trip/notes.txt", 0);
        write("Videos/a/b/c/Deep.mkv", 5);
        write("Videos/a/b/c/d/Too deep.mkv", 1);
        write("Videos/node_modules/demo.webm", 0);
        write("Videos/.trash/Gone.mp4", 0);
        fs::write(home.join("Videos/Empty.mp4"), "").unwrap();
        // A folder that is also inside another one counts once.
        let found = find(&[home.join("Videos"), home.join("Videos/Trip"), home.join("nowhere")]);
        let names: Vec<_> = found.iter().map(|video| (video.name.as_str(), video.place.as_str())).collect();
        assert_eq!(names, [("Day 1", "Trip"), ("Deep", "c"), ("Old", "Videos")]);
        assert!(found.iter().all(|video| video.id.len() == 16 && !video.id.contains("Videos")));
        fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn phones_can_ask_for_a_part() {
        for (asked, answer) in [
            (None, Asked::All),
            (Some("bytes=0-1"), Asked::Part(0, 1)),
            (Some("bytes=90-"), Asked::Part(90, 99)),
            (Some("bytes=-10"), Asked::Part(90, 99)),
            (Some("bytes=-1000"), Asked::Part(0, 99)),
            (Some("bytes=50-1000"), Asked::Part(50, 99)),
            (Some("bytes=100-"), Asked::Outside),
            (Some("bytes=-0"), Asked::Outside),
            (Some("bytes=5-2"), Asked::All),
            (Some("bytes=0-1,5-6"), Asked::All),
            (Some("bytes=-"), Asked::All),
            (Some("lines=1-2"), Asked::All),
        ] {
            assert_eq!(part(asked, 100), answer, "{asked:?}");
        }
        assert_eq!(part(Some("bytes=0-"), 0), Asked::Outside);
    }
}
