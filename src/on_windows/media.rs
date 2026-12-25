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

use super::pc;
use super::youtube::{self, Tab, Video};
use crate::journal::log;
use crate::fault::{Done, Fault, say};

const BROWSERS: [&str; 5] = ["chrome", "edge", "brave", "opera", "vivaldi"];

/// Tells players apart even when they belong to the same app, such as two Chrome profiles.
pub type Id = usize;

/// Between 1601, where Windows starts counting, and 1970, where everyone else does.
const EPOCHS_APART: i64 = 11_644_473_600_000;
/// Longer than this is a live stream.
const LONGEST: i64 = 24 * 60 * 60 * 1000;
const LARGEST_COVER: u64 = 6 << 20;
/// How long to go by what a browser's tab said.
const TAB_IS_FRESH: Duration = Duration::from_secs(2);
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

/// Some players count on through a whole evening of songs, such as Apple Music in a browser, and so do
/// live streams. The length they give grows as they play and says nothing about the song. In ms.
#[derive(Default)]
struct Growth {
    position: i64,
    length: i64,
    /// How far both came in steps in which both grew, and how many those were.
    moved: i64,
    grown: i64,
    steps: u32,
    /// How far it came since the length last grew.
    steady: i64,
}

impl Growth {
    const SURE_AFTER: i64 = 20_000;
    const OVER_AFTER: i64 = 60_000;

    /// Takes the latest it said, and tells whether the length is such a one.
    fn goes_on(&mut self, position: i64, length: i64) -> bool {
        let (moved, grown) = (position - self.position, length - self.length);
        if self.length == 0 || moved < 0 || grown < 0 {
            *self = Self::default(); // another song, or someone went back
        } else if moved > 0 && grown > 0 {
            (self.moved, self.grown, self.steps, self.steady) = (self.moved + moved, self.grown + grown, self.steps + 1, 0);
        } else if moved > 0 {
            self.steady += moved;
            if self.steady > Self::OVER_AFTER {
                *self = Self::default();
            }
        }
        (self.position, self.length) = (position, length);
        self.steps > 1 && self.moved >= Self::SURE_AFTER && (6..=16).contains(&(self.grown * 10 / self.moved))
    }
}

/// What a player says it is on and what its browser shows can differ, see youtube.rs.
#[derive(Clone)]
enum Shown {
    /// The same video.
    Same(Tab),
    /// Another one, and that is the one that counts.
    Instead(Tab, Video),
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
    static GROWTH: RefCell<HashMap<Id, Growth>> = RefCell::default();
    static TABS: RefCell<HashMap<Id, Shown>> = RefCell::default();
    static LOOKED: RefCell<Option<(Tab, Instant, Option<Video>)>> = const { RefCell::new(None) };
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
            let (id, mut playing) = (session.as_raw() as Id, status == Status::Playing);
            if let Some(Shown::Instead(_, video)) = shown(id) {
                playing = video.playing;
            }
            players.push(Player { id, app: String::from_utf16_lossy(&app), playing, session });
        }
        players.sort_by_key(|player| Some(player.id) != current);
        Ok(players)
    };
    read().inspect_err(|_| MANAGER.set(None)) // start afresh next time
}

fn shown(id: Id) -> Option<Shown> {
    TABS.with_borrow(|tabs| tabs.get(&id).cloned())
}

fn is_browser(app: &str) -> bool {
    BROWSERS.iter().any(|browser| app.to_lowercase().contains(browser))
}

fn title(session: &Session) -> Done<String> {
    Ok(String::from_utf16_lossy(&finish(session.TryGetMediaPropertiesAsync()?)?.Title()?))
}

/// Compares what browsers say with the YouTube videos in front, and changes what the players say if
/// that is wrong. `now` doesn't settle for what was seen a moment ago.
fn check_tabs(players: &mut [Player], now: bool) {
    let mut found = HashMap::new();
    let mut tabs = youtube::tabs();
    if !tabs.is_empty() {
        let mut loose = Vec::new();
        for player in players.iter().filter(|player| is_browser(&player.app)) {
            let title = title(&player.session).unwrap_or_default();
            match tabs.iter().position(|tab| tab.shows(&title) && tab.is_of(&player.app)) {
                Some(at) => drop(found.insert(player.id, Shown::Same(tabs.remove(at)))),
                None => loose.push(player),
            }
        }
        for player in loose {
            let Some(at) = tabs.iter().position(|tab| tab.is_of(&player.app)) else { continue };
            let tab = tabs.remove(at);
            let Some(video) = look_at(&tab, now) else { continue };
            // Something can play in a tab behind this one.
            let playing = player.session.GetPlaybackInfo().and_then(|info| info.PlaybackStatus()).is_ok_and(|status| status == Status::Playing);
            if video.playing || !playing {
                found.insert(player.id, Shown::Instead(tab, video));
            }
        }
    }
    for player in players {
        if let Some(Shown::Instead(_, video)) = found.get(&player.id) {
            player.playing = video.playing;
        }
    }
    TABS.set(found);
}

fn look_at(tab: &Tab, now: bool) -> Option<Video> {
    let kept = LOOKED.with_borrow(|looked| looked.clone()).filter(|(before, at, _)| before == tab && at.elapsed() < TAB_IS_FRESH);
    if let Some((.., video)) = kept.filter(|_| !now) {
        return video;
    }
    let patience = if now { Duration::from_millis(1500) } else { Duration::ZERO };
    let video = tab.look(patience).ok().flatten();
    LOOKED.set(Some((tab.clone(), Instant::now(), video.clone())));
    video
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
    check_tabs(&mut players, false);
    if players.iter().any(|player| player.playing) {
        LAST.set(players.iter().filter(|player| player.playing).map(|player| (player.id, player.app.clone())).collect());
    }
    let resumable = resumable_now(&players);
    players.sort_by_key(|player| (!player.playing, !resumable.contains(&player.id)));
    let is_there = |id: &Id| players.iter().any(|player| player.id == *id);
    SONGS.with_borrow_mut(|songs| songs.retain(|id, _| is_there(id)));
    GROWTH.with_borrow_mut(|growth| growth.retain(|id, _| is_there(id)));
    let mut covers = Vec::new();
    // One that doesn't answer is just opening or closing.
    let songs = players.iter().filter_map(|player| song(player, &mut covers).ok()).collect();
    Ok((songs, covers))
}

fn song(player: &Player, covers: &mut Vec<Cover>) -> Done<Value> {
    let tab = shown(player.id);
    if let Some(Shown::Instead(_, video)) = tab {
        let cover = youtube::picture(&video.id).and_then(cover);
        let name = cover.as_ref().map(|cover| cover.name.clone());
        covers.extend(cover);
        return Ok(json!({
            "id": player.id.to_string(), "app": name_of(player), "playing": video.playing,
            "title": video.title, "artist": video.by, "album": "", "cover": name,
            // While it plays the page doesn't say where it is.
            "position": if video.playing { 0 } else { video.position }, "at": 0, "speed": 1.0,
            "length": video.length.filter(|_| !video.playing), "seek": false, "next": true, "previous": false,
            "shuffle": null, "repeat": null, "movable": true,
        }));
    }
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
    let (position, length) = ((time.Position()?.duration - start) / 10_000, (end - start) / 10_000);
    let goes_on = GROWTH.with_borrow_mut(|growth| growth.entry(player.id).or_default().goes_on(position, length));
    let length = Some(length).filter(|length| (1..LONGEST).contains(length) && !goes_on);
    let can = |answer: windows::core::Result<bool>| answer.unwrap_or(false);
    let shuffle = info.IsShuffleActive().and_then(|on| on.Value()).ok().filter(|_| can(controls.IsShuffleEnabled()));
    let repeat = info.AutoRepeatMode().and_then(|mode| mode.Value()).ok().filter(|_| can(controls.IsRepeatEnabled()));
    let [title, artist, album] = song;
    Ok(json!({
        "id": player.id.to_string(), "app": name_of(player), "playing": player.playing,
        "title": title, "artist": artist, "album": album, "cover": cover,
        // Where it was at that moment. It has moved on since if it is playing.
        "position": position,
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
        // Whether a phone could go on with it.
        "movable": tab.is_some(),
    }))
}

fn name_of(player: &Player) -> String {
    name(&player.app)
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
    Ok(cover(bytes))
}

fn cover(bytes: Vec<u8>) -> Option<Cover> {
    let mut hasher = DefaultHasher::new();
    bytes.hash(&mut hasher);
    let name = format!("{:016x}", hasher.finish());
    picture_kind(&bytes).map(|kind| Cover { name, kind, bytes })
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
    // For those only the button counts. A command would reach the other video.
    let mut stuck = Vec::new();
    left.retain(|id, _| {
        let Some(Shown::Instead(tab, mut video)) = shown(*id) else { return true };
        LOOKED.set(None);
        if tab.press_surely(play).unwrap_or(false) {
            video.playing = play;
            TABS.with_borrow_mut(|tabs| tabs.insert(*id, Shown::Instead(tab, video)));
        } else {
            stuck.push(*id);
        }
        false
    });
    if left.is_empty() {
        return Ok((stuck, "button"));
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
            let mut pressed = false;
            for id in left.keys() {
                if let Some(Shown::Same(tab)) = shown(*id) {
                    pressed |= tab.press(play).unwrap_or(false); // an error means the tab closed or the browser is busy
                }
            }
            if !pressed {
                continue;
            }
        }
        let end = Instant::now() + Duration::from_millis(patience);
        loop {
            let unchanged: Vec<Id> = players()?.iter().filter(|p| p.playing != play).map(|p| p.id).collect();
            left.retain(|id, _| unchanged.contains(id));
            if left.is_empty() {
                return Ok((stuck, how));
            }
            if Instant::now() > end {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    stuck.extend(left.into_keys());
    Ok((stuck, "nothing"))
}

/// Pauses everything that is playing. Returns what paused, for resume, and the names of any that wouldn't.
pub fn pause() -> Done<(Vec<Id>, Vec<String>)> {
    let mut players = players()?;
    check_tabs(&mut players, true);
    let playing: HashMap<Id, String> =
        players.into_iter().filter(|player| player.playing).map(|player| (player.id, player.app)).collect();
    let (stuck, _) = change(playing.clone(), false)?;
    let paused = playing.keys().copied().filter(|id| !stuck.contains(id)).collect();
    Ok((paused, stuck.iter().map(|id| name(&playing[id])).collect()))
}

pub fn resume(paused: &[Id]) -> Done {
    let mut players = players()?;
    check_tabs(&mut players, true);
    let wanted = players.into_iter().filter(|player| paused.contains(&player.id));
    change(wanted.map(|player| (player.id, player.app)).collect(), true).map(|_| ())
}

/// Returns a line for the log.
pub fn play_pause() -> Done<String> {
    let mut players = players()?;
    check_tabs(&mut players, true);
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
    if let Some(Shown::Instead(tab, _)) = shown(player.id) {
        return if forward && tab.next()? { Ok("by button".into()) } else { say("There is nothing to skip to.") };
    }
    let controls = player.session.GetPlaybackInfo()?.Controls()?;
    if !(if forward { controls.IsNextEnabled()? } else { controls.IsPreviousEnabled()? }) {
        return say(format!("{} has nothing to skip to.", name(&player.app)));
    }
    finish(if forward { player.session.TrySkipNextAsync()? } else { player.session.TrySkipPreviousAsync()? })?;
    Ok("sent".into())
}

/// Something for one player: play, next, previous, seek (to a time in ms), shuffle or repeat.
pub fn act(id: &str, what: &str, value: i64) -> Done<String> {
    let mut players = players()?;
    check_tabs(&mut players, what == "play");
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

/// Stops a video here, and says what a phone needs to go on with it.
pub fn hand_over(id: &str) -> Done<Value> {
    const LOST: &str = "Bring the video's tab to the front on the laptop, then try again.";
    let mut players = players()?;
    check_tabs(&mut players, true);
    let Some(player) = players.iter().find(|player| player.id.to_string() == id) else { return say(LOST) };
    let Some(Shown::Same(tab) | Shown::Instead(tab, _)) = shown(player.id) else { return say(LOST) };
    let Some(mut video) = tab.look(Duration::from_millis(2500))? else { return say(LOST) };
    if player.playing {
        // If it ignores that, it can still be stopped by hand.
        let (stuck, how) = change(HashMap::from([(player.id, player.app.clone())]), false)?;
        log(format!("a phone took over, stopped here by {}", if stuck.is_empty() { how } else { "nothing" }));
        std::thread::sleep(Duration::from_millis(350)); // the page shows its controls again, and with them the time
        video = tab.look(Duration::ZERO)?.unwrap_or(video);
    }
    if let Some(Shown::Same(_)) = shown(player.id) {
        let time = player.session.GetTimelineProperties()?;
        video.position = (time.Position()?.duration - time.StartTime()?.duration) / 10_000;
    }
    Ok(json!({"id": id, "video": video.id, "title": video.title, "at": video.length.map(|length| video.position.clamp(0, length))}))
}

/// Goes on with it here again, from where the phone was.
pub fn take_back(id: &str, at: i64) -> Done<String> {
    let mut players = players()?;
    check_tabs(&mut players, true);
    let Some(player) = players.iter().find(|player| player.id.to_string() == id) else {
        return say("That video was closed on the laptop.");
    };
    if !matches!(shown(player.id), Some(Shown::Instead(..))) {
        let start = player.session.GetTimelineProperties()?.StartTime()?.duration;
        // Not every video can be moved, a live one for example. Then it just goes on.
        let _ = player.session.TryChangePlaybackPositionAsync(start + at.clamp(0, LONGEST) * 10_000).map_err(Fault::from).and_then(finish);
    }
    if !player.playing { act(id, "play", 0) } else { Ok("already playing".into()) }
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
    fn a_length_that_grows_is_none() {
        let play = |growth: &mut Growth, steps: &[(i64, i64)]| -> Vec<bool> {
            steps.iter().map(|(position, length)| growth.goes_on(position * 100, length * 100)).collect()
        };
        // Apple Music in Chrome, as measured in https://github.com/ersinkoc/phonebox/issues/2307
        let mut growth = Growth::default();
        let evening = [(21601, 24463), (21804, 24663), (22203, 25005), (22203, 25005), (23152, 26003), (25014, 27824)];
        assert_eq!(play(&mut growth, &evening), [false, false, true, true, true, true]);
        // A video in the same browser afterwards.
        assert_eq!(play(&mut growth, &[(0, 6000), (100, 6000), (300, 6000)]), [false; 3]);

        // An album: every song starts again and has its own length.
        let album = [(0, 2000), (1000, 2000), (1990, 2000), (0, 3100), (1500, 3100), (3090, 3100), (10, 3200), (900, 3200)];
        assert_eq!(play(&mut Growth::default(), &album), [false; 8]);
        // Skipping fast through ever longer songs, and one that goes on where it was left.
        assert_eq!(play(&mut Growth::default(), &[(0, 100), (0, 900), (0, 1900), (10, 2900), (700, 9000), (800, 9000)]), [false; 6]);
        // A live stream that ended and can now be watched from the start.
        let mut growth = Growth::default();
        assert_eq!(play(&mut growth, &[(100, 110), (200, 210), (320, 330)]), [false, false, true]);
        assert_eq!(play(&mut growth, &[(700, 330), (1000, 330)]), [true, false]);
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
