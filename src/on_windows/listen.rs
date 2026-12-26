//! What the laptop plays, for a phone to play instead. Costs nothing until a phone listens.

use std::collections::HashMap;
use std::mem::ManuallyDrop;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::mpsc::{SyncSender, sync_channel};
use std::time::{Duration, Instant};

use tokio::sync::mpsc::Sender;
use tokio::sync::mpsc::error::TrySendError;
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::StructuredStorage::{PROPVARIANT, PROPVARIANT_0, PROPVARIANT_0_0, PROPVARIANT_0_0_0};
use windows::Win32::System::Com::{BLOB, CLSCTX_ALL, CoCreateInstance};
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows::Win32::System::Variant::VT_BLOB;
use windows::core::{IUnknown, Interface, Ref, implement};

use super::pc::{self, take_text};

pub const WORKS: bool = true;

const RATE: u32 = 48_000;
/// Left and right, 16 bits each.
const FRAME: usize = 4;
/// One piece is 20 ms.
const PIECE: usize = RATE as usize / 50 * FRAME;
/// After this much silence there is nothing to send until something plays again.
const SILENCE: usize = RATE as usize / 2 * FRAME;

/// Sends pieces until nobody takes them any more: when it was heard in seconds (f64), and then the sound.
/// Meanwhile the laptop itself is quiet, unless the person turns its sound on again.
pub fn start(to: Sender<Vec<u8>>) {
    std::thread::spawn(move || {
        pc::prepare_players_thread();
        while !to.is_closed() {
            // Comes back early only when Windows' sound service was restarted, for instance.
            if capture(&to).is_err() {
                pc::forget_sound_devices();
                std::thread::sleep(Duration::from_millis(300));
            }
        }
    });
}

fn capture(to: &Sender<Vec<u8>>) -> windows::core::Result<()> {
    let format = WAVEFORMATEX {
        wFormatTag: WAVE_FORMAT_PCM as u16,
        nChannels: 2,
        nSamplesPerSec: RATE,
        nAvgBytesPerSec: RATE * FRAME as u32,
        nBlockAlign: FRAME as u16,
        wBitsPerSample: 16,
        cbSize: 0,
    };
    let news = News::new()?;
    let client = programs()?;
    unsafe {
        let how = AUDCLNT_STREAMFLAGS_LOOPBACK | AUDCLNT_STREAMFLAGS_EVENTCALLBACK;
        client.Initialize(AUDCLNT_SHAREMODE_SHARED, how, 2_000_000, 0, &format, None)?;
        client.SetEventHandle(news.0)?;
        let packets: IAudioCaptureClient = client.GetService()?;
        client.Start()?;
        let mut quiet = Quiet::of(&output()?);
        let (mut pieces, mut looked) = (Pieces::default(), Instant::now());
        while !to.is_closed() {
            WaitForSingleObject(news.0, 200);
            while packets.GetNextPacketSize()? > 0 {
                let (mut data, mut frames, mut flags, mut at) = (std::ptr::null_mut(), 0, 0, 0);
                packets.GetBuffer(&mut data, &mut frames, &mut flags, None, Some(&mut at))?;
                let is = |flag: _AUDCLNT_BUFFERFLAGS| flags & flag.0 as u32 != 0;
                let at = if is(AUDCLNT_BUFFERFLAGS_TIMESTAMP_ERROR) || at == 0 { now() } else { at as f64 / 1e7 };
                let size = frames as usize * FRAME;
                if is(AUDCLNT_BUFFERFLAGS_SILENT) || data.is_null() {
                    pieces.add(at, &vec![0; size]);
                } else {
                    pieces.add(at, std::slice::from_raw_parts(data, size));
                }
                packets.ReleaseBuffer(frames)?;
            }
            for piece in pieces.done.drain(..) {
                // A phone that can't keep up misses some, so that it doesn't fall behind.
                if let Err(TrySendError::Closed(_)) = to.try_send(piece) {
                    return Ok(());
                }
            }
            // Headphones were plugged in, or the last output is gone.
            if looked.elapsed() > Duration::from_millis(400) {
                looked = Instant::now();
                if let Ok(output) = output()
                    && id_of(&output)? != quiet.id
                {
                    quiet = Quiet::of(&output);
                }
            }
        }
        client.Stop()
    }
}

/// What all programs play, whatever they play it on. An output's own sound would do for some, but on others
/// (Realtek) it is silent as soon as the output is, and as soft as its volume.
fn programs() -> windows::core::Result<IAudioClient> {
    let (tell, told) = sync_channel(1);
    let mut wanted = AUDIOCLIENT_ACTIVATION_PARAMS {
        ActivationType: AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
        Anonymous: AUDIOCLIENT_ACTIVATION_PARAMS_0 { ProcessLoopbackParams: whose() },
    };
    // Points to what is on this stack, so nobody may free it.
    let wanted = ManuallyDrop::new(PROPVARIANT {
        Anonymous: PROPVARIANT_0 {
            Anonymous: ManuallyDrop::new(PROPVARIANT_0_0 {
                vt: VT_BLOB,
                Anonymous: PROPVARIANT_0_0_0 {
                    blob: BLOB { cbSize: size_of_val(&wanted) as u32, pBlobData: (&raw mut wanted).cast() },
                },
                ..Default::default()
            }),
        },
    });
    unsafe {
        let ready: IActivateAudioInterfaceCompletionHandler = Ready(tell).into();
        let kind = &IAudioClient::IID;
        let asked = ActivateAudioInterfaceAsync(VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK, kind, Some(&*wanted), &ready)?;
        let _ = told.recv_timeout(Duration::from_secs(5));
        let (mut worked, mut client) = (windows::Win32::Foundation::E_FAIL, None::<IUnknown>);
        asked.GetActivateResult(&mut worked, &mut client)?;
        worked.ok()?;
        client.ok_or_else(windows::core::Error::empty)?.cast()
    }
}

/// Everyone but us, or rather but Stereo Split if that is open: it plays what it hears once more.
fn whose() -> AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS {
    // Tests listen to a program of their own.
    #[cfg(debug_assertions)]
    if let Some(only) = std::env::var("SIDELAP_HEARS").ok().and_then(|id| id.parse().ok()) {
        let mode = PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE;
        return AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS { TargetProcessId: only, ProcessLoopbackMode: mode };
    }
    let not = super::open_apps::find_process("stereosplit.exe").unwrap_or_else(std::process::id);
    let mode = PROCESS_LOOPBACK_MODE_EXCLUDE_TARGET_PROCESS_TREE;
    AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS { TargetProcessId: not, ProcessLoopbackMode: mode }
}

#[implement(IActivateAudioInterfaceCompletionHandler)]
struct Ready(SyncSender<()>);

impl IActivateAudioInterfaceCompletionHandler_Impl for Ready_Impl {
    fn ActivateCompleted(&self, _asked: Ref<IActivateAudioInterfaceAsyncOperation>) -> windows::core::Result<()> {
        let _ = self.0.try_send(());
        Ok(())
    }
}

/// Windows' own count of time, which sound is stamped with.
fn now() -> f64 {
    let (mut count, mut second) = (0, 1);
    unsafe {
        let _ = QueryPerformanceCounter(&mut count);
        let _ = QueryPerformanceFrequency(&mut second);
    }
    count as f64 / second as f64
}

/// Cuts sound into pieces of one size, and leaves long silences out.
#[derive(Default)]
struct Pieces {
    at: f64,
    open: Vec<u8>,
    silent: usize,
    done: Vec<Vec<u8>>,
}

impl Pieces {
    fn add(&mut self, at: f64, mut sound: &[u8]) {
        let length = |bytes: usize| (bytes / FRAME) as f64 / RATE as f64;
        // A gap: what came before can't be made longer.
        if !self.open.is_empty() && (at - self.at - length(self.open.len())).abs() > 0.01 {
            self.open.clear();
        }
        let mut at = at;
        while !sound.is_empty() {
            if self.open.is_empty() {
                self.at = at;
            }
            let (now, later) = sound.split_at(sound.len().min(PIECE - self.open.len()));
            self.open.extend_from_slice(now);
            at += length(now.len());
            sound = later;
            if self.open.len() == PIECE {
                let piece = std::mem::take(&mut self.open);
                self.silent = if is_silent(&piece) { self.silent + PIECE } else { 0 };
                if self.silent <= SILENCE {
                    self.done.push([&self.at.to_le_bytes(), &piece[..]].concat());
                }
            }
        }
    }
}

/// Windows' silence is not quite zero: rounding leaves the faintest noise there is.
fn is_silent(piece: &[u8]) -> bool {
    piece.chunks_exact(2).all(|value| i16::from_le_bytes([value[0], value[1]]).unsigned_abs() <= 1)
}

struct News(HANDLE);

impl News {
    fn new() -> windows::core::Result<Self> {
        unsafe { CreateEventW(None, false, false, None) }.map(Self)
    }
}

impl Drop for News {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}

fn output() -> windows::core::Result<IMMDevice> {
    unsafe { pc::sound_devices()?.GetDefaultAudioEndpoint(eRender, eMultimedia) }
}

fn id_of(device: &IMMDevice) -> windows::core::Result<String> {
    unsafe { device.GetId() }.map(take_text)
}

/// Outputs that are quiet because of us, and for how many phones.
static QUIET: Mutex<Option<HashMap<String, usize>>> = Mutex::new(None);
/// Where they are written down, in case this program is ended before it can give them their sound back.
static NOTE: Mutex<Option<PathBuf>> = Mutex::new(None);

fn note(known: &HashMap<String, usize>) {
    let Some(file) = NOTE.lock().unwrap().clone() else { return };
    let _ = if known.is_empty() {
        std::fs::remove_file(file)
    } else {
        std::fs::write(file, known.keys().map(String::as_str).collect::<Vec<_>>().join("\n"))
    };
}

/// Call when the program starts: last time it may have been ended while a phone was listening.
pub fn recover(data: &Path) {
    let file = data.join("quiet.txt");
    *NOTE.lock().unwrap() = Some(file.clone());
    if let Ok(ids) = std::fs::read_to_string(&file) {
        let _ = std::fs::remove_file(file);
        make_loud(ids.lines().map(String::from).collect());
    }
}

fn make_loud(ids: Vec<String>) {
    let _ = std::thread::spawn(move || {
        pc::prepare_players_thread();
        ids.iter().for_each(|id| drop(unmute(id)));
    })
    .join();
}

/// An output that is quiet for as long as this lives.
struct Quiet {
    id: String,
    /// One that was off before stays off afterwards.
    ours: bool,
}

impl Quiet {
    fn of(device: &IMMDevice) -> Self {
        let id = id_of(device).unwrap_or_default();
        let mut known = QUIET.lock().unwrap();
        let known = known.get_or_insert_default();
        let is_first = !known.contains_key(&id);
        let silence = || -> windows::core::Result<bool> {
            let volume: IAudioEndpointVolume = unsafe { device.Activate(CLSCTX_ALL, None) }?;
            let was_off = unsafe { volume.GetMute() }?.as_bool();
            unsafe { volume.SetMute(true, std::ptr::null()) }?;
            Ok(!(is_first && was_off))
        };
        let ours = silence().unwrap_or(false);
        if ours {
            *known.entry(id.clone()).or_default() += 1;
            note(known);
        }
        Self { id, ours }
    }
}

impl Drop for Quiet {
    fn drop(&mut self) {
        if !self.ours {
            return;
        }
        let mut known = QUIET.lock().unwrap();
        let Some(known) = known.as_mut() else { return };
        let Some(phones) = known.get_mut(&self.id) else { return };
        *phones -= 1;
        if *phones == 0 {
            known.remove(&self.id);
            let _ = unmute(&self.id);
            note(known);
        }
    }
}

fn unmute(id: &str) -> windows::core::Result<()> {
    unsafe {
        let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let device = devices.GetDevice(&windows::core::HSTRING::from(id))?;
        device.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None)?.SetMute(false, std::ptr::null())
    }
}

/// Call before the program ends: the laptop must not stay quiet.
pub fn finish() {
    let known = QUIET.lock().unwrap().take().unwrap_or_default();
    if !known.is_empty() {
        make_loud(known.into_keys().collect());
        note(&HashMap::new());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sound_is_cut_into_pieces() {
        let mut pieces = Pieces::default();
        let time = |piece: &Vec<u8>| f64::from_le_bytes(piece[..8].try_into().unwrap());
        pieces.add(5.0, &vec![1; PIECE / 2]);
        assert!(pieces.done.is_empty());
        pieces.add(5.01, &vec![2; PIECE * 2]);
        assert_eq!(pieces.done.iter().map(Vec::len).collect::<Vec<_>>(), [PIECE + 8; 2]);
        assert_eq!((time(&pieces.done[0]), pieces.done[0][8], pieces.done[0][PIECE + 7]), (5.0, 1, 2));
        assert!((time(&pieces.done[1]) - 5.02).abs() < 1e-9);
        // After a gap a new piece begins, with a time of its own.
        pieces.done.clear();
        pieces.add(9.0, &vec![3; PIECE]);
        assert_eq!((pieces.done.len(), time(&pieces.done[0]), pieces.done[0][8]), (1, 9.0, 3));
    }

    #[test]
    fn long_silences_are_left_out() {
        let mut pieces = Pieces::default();
        pieces.add(1.0, &[1, 0, 255, 255].repeat(SILENCE));
        assert_eq!(pieces.done.len(), SILENCE / PIECE);
        pieces.add(3.0, &[vec![0; PIECE - 1], vec![7]].concat());
        assert_eq!(pieces.done.len(), SILENCE / PIECE + 1, "and it goes on with the first sound");
    }
}
