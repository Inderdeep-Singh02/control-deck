//! What is playing, and play, pause and skip by asking the players themselves, through Windows' own
//! media controls.
//!
//! A simulated media key is not enough: Windows gives it to one app of its choosing, and browsers can
//! ignore it. Call everything from the deck's one media thread.

use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use windows::Foundation::{AsyncStatus, IAsyncOperation};
use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession as Session,
    GlobalSystemMediaTransportControlsSessionManager as Manager,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status,
};
use windows::Media::MediaPlaybackAutoRepeatMode as Repeat;
use windows::Storage::Streams::DataReader;
use windows::core::{Interface, RuntimeType};

use super::{pc, youtube};
use crate::fault::{Done, Fault, say};

const BROWSERS: [&str; 5] = ["chrome", "edge", "brave", "opera", "vivaldi"];

/// Tells players apart even when they belong to the same app, such as two Chrome profiles.
pub type Id = usize;

/// Between 1601, where Windows starts counting, and 1970, where everyone else does.
const EPOCHS_APART: i64 = 11_644_473_600_000;
/// Longer than this is a live stream.
const LONGEST: i64 = 24 * 60 * 60 * 1000;
const LARGEST_COVER: u64 = 6 << 20;
/// Covers often arrive a little after the song's name.
const COVER_MAY_CHANGE: Duration = Duration::from_secs(6);

pub struct Cover {
    /// Made from the picture itself, so the same cover always has the same name.
    pub name: String,
    pub kind: &'static str,
    pub bytes: Vec<u8>,
}

/// The song a player is on, kept because its cover takes a while to read.
struct Song {
    name: [String; 3],
    since: Instant,
    cover: Option<String>,
}

struct Player {
    id: Id,
    app: String,
    playing: bool,
    session: Session,
}

thread_local! {
    static MANAGER: RefCell<Option<Manager>> = const { RefCell::new(None) };
    /// What was playing most recently, which is what Play should bring back.
    static LAST: RefCell<HashMap<Id, String>> = RefCell::default();
    static SONGS: RefCell<HashMap<Id, Song>> = RefCell::default();
    /// {app ID: its name}
    static NAMES: RefCell<HashMap<String, String>> = RefCell::default();
}

/// Waits for a Windows async operation and returns its result.
fn finish<T: RuntimeType + 'static>(operation: IAsyncOperation<T>) -> Done<T> {
    let end = Instant::now() + Duration::from_secs(3);
    loop {
        match operation.Status()? {
            AsyncStatus::Completed => return Ok(operation.GetResults()?),
            AsyncStatus::Started if Instant::now() < end => std::thread::sleep(Duration::from_millis(4)),
            AsyncStatus::Started => return Err(Fault::Other("the player did not answer".into())),
            _ => return Err(Fault::Other("the player refused".into())),
        }
    }
}

/// Every player, with the one Windows considers current first.
fn players() -> Done<Vec<Player>> {
    let read = || {
        let kept = MANAGER.with_borrow(|manager| manager.clone());
        let manager = match kept {
            Some(manager) => manager,
            None => {
                let manager = finish(Manager::RequestAsync()?)?;
                MANAGER.set(Some(manager.clone()));
                manager
            }
        };
        let current = manager.GetCurrentSession().ok().map(|session| session.as_raw() as Id);
        let mut players = Vec::new();
        for session in manager.GetSessions()? {
            // Without an answer the player is just opening or closing.
            let Ok(info) = session.GetPlaybackInfo() else { continue };
            let (Ok(status), Ok(app)) = (info.PlaybackStatus(), session.SourceAppUserModelId()) else { continue };
            let (id, playing) = (session.as_raw() as Id, status == Status::Playing);
            players.push(Player { id, app: String::from_utf16_lossy(&app), playing, session });
        }
        players.sort_by_key(|player| Some(player.id) != current);
        Ok(players)
    };
    read().inspect_err(|_| MANAGER.set(None)) // start afresh next time
}

fn name(app: &str) -> String {
    if let Some(name) = NAMES.with_borrow(|names| names.get(app).cloned()) {
        return name;
    }
    let plain = || app.strip_suffix(".exe").unwrap_or(app).to_string();
    let name = pc::shell_name(&format!("shell:AppsFolder\\{app}")).unwrap_or_else(plain);
    NAMES.with_borrow_mut(|names| names.insert(app.into(), name.clone()));
    name
}

/// Every player with its song, the one that matters most first, and covers that may be new.
/// Also keeps track of what plays.
pub fn read() -> Done<(Vec<Value>, Vec<Cover>)> {
    let mut players = players()?;
    if players.iter().any(|player| player.playing) {
        LAST.set(players.iter().filter(|player| player.playing).map(|player| (player.id, player.app.clone())).collect());
    }
    let resumable = resumable_now(&players);
    players.sort_by_key(|player| (!player.playing, !resumable.contains(&player.id)));
    SONGS.with_borrow_mut(|songs| songs.retain(|id, _| players.iter().any(|player| player.id == *id)));
    let mut covers = Vec::new();
    // One that doesn't answer is just opening or closing.
    let songs = players.iter().filter_map(|player| song(player, &mut covers).ok()).collect();
    Ok((songs, covers))
}

fn song(player: &Player, covers: &mut Vec<Cover>) -> Done<Value> {
    let (session, info) = (&player.session, player.session.GetPlaybackInfo()?);
    let about = finish(session.TryGetMediaPropertiesAsync()?)?;
    let text = |text: windows::core::Result<windows::core::HSTRING>| text.map(|text| String::from_utf16_lossy(&text)).unwrap_or_default();
    let song = [text(about.Title()), text(about.Artist()), text(about.AlbumTitle())];

    let known = SONGS.with_borrow(|songs| {
        songs.get(&player.id).filter(|known| known.name == song).map(|known| (known.since, known.cover.clone()))
    });
    let (since, mut cover) = known.unwrap_or((Instant::now(), None));
    if since.elapsed() < COVER_MAY_CHANGE {
        if let Some(found) = about.Thumbnail().ok().and_then(|picture| read_cover(&picture).ok().flatten()) {
            cover = Some(found.name.clone());
            covers.push(found);
        }
        let kept = Song { name: song.clone(), since, cover: cover.clone() };
        SONGS.with_borrow_mut(|songs| songs.insert(player.id, kept));
    }

    let (controls, time) = (info.Controls()?, session.GetTimelineProperties()?);
    let (start, end) = (time.StartTime()?.duration, time.EndTime()?.duration);
    let length = Some((end - start) / 10_000).filter(|length| (1..LONGEST).contains(length));
    let can = |answer: windows::core::Result<bool>| answer.unwrap_or(false);
    let shuffle = info.IsShuffleActive().and_then(|on| on.Value()).ok().filter(|_| can(controls.IsShuffleEnabled()));
    let repeat = info.AutoRepeatMode().and_then(|mode| mode.Value()).ok().filter(|_| can(controls.IsRepeatEnabled()));
    let [title, artist, album] = song;
    Ok(json!({
        "id": player.id.to_string(), "app": name(&player.app), "playing": player.playing,
        "title": title, "artist": artist, "album": album, "cover": cover,
        // Where it was at that moment. It has moved on since if it is playing.
        "position": (time.Position()?.duration - start) / 10_000,
        "at": (time.LastUpdatedTime()?.universal_time / 10_000 - EPOCHS_APART).max(0),
        "speed": info.PlaybackRate().and_then(|rate| rate.Value()).unwrap_or(1.0),
        "length": length,
        "seek": length.is_some() && can(controls.IsPlaybackPositionEnabled()),
        "next": can(controls.IsNextEnabled()), "previous": can(controls.IsPreviousEnabled()),
        "shuffle": shuffle,
        "repeat": repeat.map(|mode| match mode {
            Repeat::Track => "song",
            Repeat::List => "all",
            _ => "off",
        }),
    }))
}

fn read_cover(picture: &windows::Storage::Streams::IRandomAccessStreamReference) -> Done<Option<Cover>> {
    let stream = finish(picture.OpenReadAsync()?)?;
    let size = stream.Size()?;
    if size == 0 || size > LARGEST_COVER {
        return Ok(None);
    }
    let reader = DataReader::CreateDataReader(&stream)?;
    let length = finish(reader.LoadAsync(size as u32)?.cast::<IAsyncOperation<u32>>()?)?;
    let mut bytes = vec![0; length as usize];
    reader.ReadBytes(&mut bytes)?;
    let mut hasher = DefaultHasher::new();
    bytes.hash(&mut hasher);
    let name = format!("{:016x}", hasher.finish());
    Ok(picture_kind(&bytes).map(|kind| Cover { name, kind, bytes }))
}

/// The bytes come from whatever is playing, so only what is plainly a picture goes to the phone.
fn picture_kind(bytes: &[u8]) -> Option<&'static str> {
    match bytes {
        [0x89, b'P', b'N', b'G', ..] => Some("image/png"),
        [0xff, 0xd8, 0xff, ..] => Some("image/jpeg"),
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => Some("image/webp"),
        [b'B', b'M', ..] => Some("image/bmp"),
        _ => None,
    }
}

/// Also keeps track of what plays, so call it regularly.
pub fn is_playing() -> Done<bool> {
    let playing: HashMap<Id, String> =
        players()?.into_iter().filter(|player| player.playing).map(|player| (player.id, player.app)).collect();
    if playing.is_empty() {
        return Ok(false);
    }
    LAST.set(playing);
    Ok(true)
}

/// Which to act on when nothing is playing, from [(id, app)]. Windows' own idea of the current player
/// is no guide: pausing one app makes it point at another that was paused long ago.
fn resumable(players: &[(Id, &str)], last: &HashMap<Id, String>) -> Vec<Id> {
    let same: Vec<Id> = players.iter().filter(|(id, _)| last.contains_key(id)).map(|(id, _)| *id).collect();
    if !same.is_empty() {
        return same;
    }
    // It may have been reopened.
    let reopened = players.iter().find(|(_, app)| last.values().any(|other| other == app));
    reopened.or(players.first()).map(|(id, _)| *id).into_iter().collect()
}

fn resumable_now(players: &[Player]) -> Vec<Id> {
    let pairs: Vec<_> = players.iter().map(|player| (player.id, player.app.as_str())).collect();
    LAST.with_borrow(|last| resumable(&pairs, last))
}

/// Gets players to play or pause. Returns the ones that never did, and what worked for the last one.
///
/// A player saying yes proves nothing: some YouTube tabs accept a command and carry on, so watch what
/// they do. Their own button always works, and works best when no command came just before it.
fn change(which: HashMap<Id, String>, play: bool) -> Done<(Vec<Id>, &'static str)> {
    let mut left = which;
    if left.is_empty() {
        return Ok((Vec::new(), "nothing"));
    }
    // Normally done in under 0.1 s.
    for (how, patience) in [("button", 600), ("command", 400), ("button", 600), ("command", 600)] {
        if how == "command" {
            for player in players()? {
                if left.contains_key(&player.id) && player.playing != play {
                    let asked = if play { player.session.TryPlayAsync() } else { player.session.TryPauseAsync() };
                    // One that refuses stays in the list, which is what counts.
                    let _ = asked.map_err(Fault::from).and_then(finish);
                }
            }
        } else {
            let is_browser = |app: &String| BROWSERS.iter().any(|browser| app.to_lowercase().contains(browser));
            // An error means the tab closed or the browser is busy.
            if !left.values().any(is_browser) || !youtube::press(play).unwrap_or(false) {
                continue;
            }
        }
        let end = Instant::now() + Duration::from_millis(patience);
        loop {
            let unchanged: Vec<Id> = players()?.iter().filter(|p| p.playing != play).map(|p| p.id).collect();
            left.retain(|id, _| unchanged.contains(id));
            if left.is_empty() {
                return Ok((Vec::new(), how));
            }
            if Instant::now() > end {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    Ok((left.into_keys().collect(), "nothing"))
}

/// Pauses everything that is playing. Returns what paused, for resume, and the names of any that wouldn't.
pub fn pause() -> Done<(Vec<Id>, Vec<String>)> {
    let playing: HashMap<Id, String> =
        players()?.into_iter().filter(|player| player.playing).map(|player| (player.id, player.app)).collect();
    let (stuck, _) = change(playing.clone(), false)?;
    let paused = playing.keys().copied().filter(|id| !stuck.contains(id)).collect();
    Ok((paused, stuck.iter().map(|id| name(&playing[id])).collect()))
}

pub fn resume(paused: &[Id]) -> Done {
    let wanted = players()?.into_iter().filter(|player| paused.contains(&player.id));
    change(wanted.map(|player| (player.id, player.app)).collect(), true).map(|_| ())
}

/// Returns a line for the log.
pub fn play_pause() -> Done<String> {
    let players = players()?;
    if players.is_empty() {
        pc::press("playpause")?; // an old player that only knows the media key
        return Ok("no player found, pressed the media key".into());
    }
    let playing: Vec<Id> = players.iter().filter(|player| player.playing).map(|player| player.id).collect();
    let play = playing.is_empty();
    let ids = if play { resumable_now(&players) } else { playing };
    let wanted: HashMap<Id, String> =
        players.into_iter().filter(|player| ids.contains(&player.id)).map(|player| (player.id, player.app)).collect();
    LAST.set(wanted.clone());
    let word = if play { "play" } else { "pause" };
    let (stuck, how) = change(wanted.clone(), play)?;
    if let Some(id) = stuck.first() {
        return say(format!("{} ignored the {word}. Bring its tab to the front and try again.", name(&wanted[id])));
    }
    let names: Vec<_> = wanted.values().map(|app| name(app)).collect();
    Ok(format!("{word} by {how}: {}", names.join(", ")))
}

pub fn skip(forward: bool) -> Done<String> {
    let players = players()?;
    if players.is_empty() {
        pc::press(if forward { "nexttrack" } else { "previoustrack" })?;
        return Ok("no player found, pressed the media key".into());
    }
    let wanted = resumable_now(&players);
    let playing = players.iter().find(|player| player.playing);
    let Some(player) = playing.or_else(|| players.iter().find(|player| wanted.contains(&player.id))) else {
        return Err(Fault::Other("lost the player".into()));
    };
    skip_in(player, forward)
}

fn skip_in(player: &Player, forward: bool) -> Done<String> {
    let controls = player.session.GetPlaybackInfo()?.Controls()?;
    if !(if forward { controls.IsNextEnabled()? } else { controls.IsPreviousEnabled()? }) {
        return say(format!("{} has nothing to skip to.", name(&player.app)));
    }
    finish(if forward { player.session.TrySkipNextAsync()? } else { player.session.TrySkipPreviousAsync()? })?;
    Ok("sent".into())
}

/// Something for one player: play, next, previous, seek (to a time in ms), shuffle or repeat.
pub fn act(id: &str, what: &str, value: i64) -> Done<String> {
    let players = players()?;
    let Some(player) = players.iter().find(|player| player.id.to_string() == id) else {
        return say("That player was closed.");
    };
    let info = player.session.GetPlaybackInfo()?;
    let accepted = match what {
        "next" | "previous" => return skip_in(player, what == "next"),
        "play" => {
            let wanted = HashMap::from([(player.id, player.app.clone())]);
            LAST.set(wanted.clone());
            let (stuck, how) = change(wanted, !player.playing)?;
            if stuck.is_empty() {
                return Ok(format!("by {how}: {}", name(&player.app)));
            }
            return say(format!("{} ignored that. Bring its tab to the front and try again.", name(&player.app)));
        }
        "seek" => {
            let start = player.session.GetTimelineProperties()?.StartTime()?.duration;
            finish(player.session.TryChangePlaybackPositionAsync(start + value.clamp(0, LONGEST) * 10_000)?)?
        }
        "shuffle" => {
            let on = info.IsShuffleActive()?.Value()?;
            finish(player.session.TryChangeShuffleActiveAsync(!on)?)?
        }
        "repeat" => {
            let next = match info.AutoRepeatMode()?.Value()? {
                Repeat::None => Repeat::List,
                Repeat::List => Repeat::Track,
                _ => Repeat::None,
            };
            finish(player.session.TryChangeAutoRepeatModeAsync(next)?)?
        }
        _ => return Err(Fault::Other(format!("players don't know \"{what}\""))),
    };
    if accepted { Ok("sent".into()) } else { say(format!("{} can't do that right now.", name(&player.app))) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_pictures_reach_the_phone() {
        assert_eq!(picture_kind(b"\x89PNG\r\n"), Some("image/png"));
        assert_eq!(picture_kind(b"\xff\xd8\xff\xe0"), Some("image/jpeg"));
        assert_eq!(picture_kind(b"RIFF1234WEBPVP8 "), Some("image/webp"));
        for other in [&b""[..], b"<svg onload=x>", b"<html>", b"RIFF1234WAVE"] {
            assert_eq!(picture_kind(other), None);
        }
    }

    #[test]
    fn reading_the_players_works() {
        pc::prepare_players_thread();
        let began = Instant::now();
        let (songs, covers) = read().unwrap();
        println!("{} players and {} covers in {:?}", songs.len(), covers.len(), began.elapsed());
        let began = Instant::now();
        (0..20).for_each(|_| drop(read().unwrap()));
        println!("then {:?} each", began.elapsed() / 20);
    }

    fn last(entries: &[(Id, &str)]) -> HashMap<Id, String> {
        entries.iter().map(|(id, app)| (*id, app.to_string())).collect()
    }

    #[test]
    fn play_brings_back_what_played_last() {
        // Spotify was paused, and Windows now says Chrome is the current player.
        let players = [(1, "Chrome"), (2, "Spotify")];
        assert_eq!(resumable(&players, &last(&[(2, "Spotify")])), [2]);
        // Two played together, so both come back.
        assert_eq!(resumable(&players, &last(&[(1, "Chrome"), (2, "Spotify")])), [1, 2]);
        // Spotify was closed and opened again.
        assert_eq!(resumable(&[(1, "Chrome"), (9, "Spotify")], &last(&[(2, "Spotify")])), [9]);
        // Nothing known: whatever Windows considers current.
        assert_eq!(resumable(&players, &last(&[])), [1]);
        assert_eq!(resumable(&players, &last(&[(7, "Gone")])), [1]);
        assert!(resumable(&[], &last(&[(7, "Gone")])).is_empty());
    }
}
