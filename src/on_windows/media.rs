//! Play, pause and skip by asking the players themselves, through Windows' own media controls.
//!
//! A simulated media key is not enough: Windows gives it to one app of its choosing, and browsers can
//! ignore it. Call everything from the deck's one media thread.

use std::cell::RefCell;
use std::collections::HashMap;
use std::time::{Duration, Instant};

use windows::Foundation::{AsyncStatus, IAsyncOperation};
use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession as Session,
    GlobalSystemMediaTransportControlsSessionManager as Manager,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status,
};
use windows::core::{Interface, RuntimeType};

use super::{pc, youtube};
use crate::fault::{Done, Fault, say};

const BROWSERS: [&str; 5] = ["chrome", "edge", "brave", "opera", "vivaldi"];

/// Tells players apart even when they belong to the same app, such as two Chrome profiles.
pub type Id = usize;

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
    pc::shell_name(&format!("shell:AppsFolder\\{app}")).unwrap_or_else(|| app.to_string())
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
    let controls = player.session.GetPlaybackInfo()?.Controls()?;
    if !(if forward { controls.IsNextEnabled()? } else { controls.IsPreviousEnabled()? }) {
        return say(format!("{} has nothing to skip to.", name(&player.app)));
    }
    finish(if forward { player.session.TrySkipNextAsync()? } else { player.session.TrySkipPreviousAsync()? })?;
    Ok("sent".into())
}

#[cfg(test)]
mod tests {
    use super::*;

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
