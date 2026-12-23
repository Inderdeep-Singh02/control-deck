//! What Task Manager shows, read cheaply.
//!
//! Asking Windows about apps one by one takes seconds, so they all come from the single call Task
//! Manager itself uses.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::mem::size_of;
use std::time::Instant;

use serde_json::{Value, json};
use windows::Win32::Foundation::FILETIME;
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIFactory1};
use windows::Win32::NetworkManagement::IpHelper::{FreeMibTable, GetIfTable2, MIB_IF_TABLE2};
use windows::Win32::System::Performance::*;
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::System::Threading::GetSystemTimes;
use windows::core::{HSTRING, PCWSTR};

use super::pc::{NtQuerySystemInformation, from_wide, processors};
use super::sound;
use crate::fault::{Done, Fault};

/// Apps by processor, and as many by memory.
const SHOWN: usize = 10;
/// Not programs, so they have no icon or description.
const WINDOWS: [&str; 4] = ["System", "Secure System", "Registry", "Memory Compression"];

// ------------------------------------------------------------------- apps

#[derive(Clone)]
struct Process {
    parent: u32,
    program: String,
    /// Processor time so far, in units of 100 ns.
    ticks: i64,
    /// What Task Manager calls memory: used by this program alone.
    memory: i64,
}

fn processes(buffer: &mut Vec<u64>) -> Done<HashMap<u32, Process>> {
    loop {
        let (size, mut needed) = ((buffer.len() * 8) as u32, 0);
        match unsafe { NtQuerySystemInformation(5, buffer.as_mut_ptr() as _, size, &mut needed) } as u32 {
            0 => break,
            0xC000_0004 => buffer.resize((needed as usize + (256 << 10)) / 8, 0), // needs more room
            status => return Err(Fault::Other(format!("NtQuerySystemInformation: {status:#x}"))),
        }
    }
    let (mut found, start) = (HashMap::new(), buffer.as_ptr() as *const u8);
    let mut at = 0;
    loop {
        // SYSTEM_PROCESS_INFORMATION, whose layout has been the same since Windows Vista.
        unsafe {
            let entry = start.add(at);
            let number = |offset: usize| (entry.add(offset) as *const i64).read_unaligned();
            let following = (entry as *const u32).read_unaligned();
            let pid = number(80) as u32;
            if pid != 0 {
                // 0 is the idle time
                let length = (entry.add(56) as *const u16).read_unaligned() as usize / 2;
                let text = number(64) as *const u16;
                let program = if text.is_null() {
                    "System".into()
                } else {
                    String::from_utf16_lossy(std::slice::from_raw_parts(text, length))
                };
                let ticks = number(40) + number(48);
                found.insert(pid, Process { parent: number(88) as u32, program, ticks, memory: number(8) });
            }
            if following == 0 {
                return Ok(found);
            }
            at += following as usize;
        }
    }
}

/// Apps built on web technology do their work in helpers, which count towards the app itself.
fn program_of(mut pid: u32, processes: &HashMap<u32, Process>) -> u32 {
    let mut seen = HashSet::new();
    while seen.insert(pid) {
        match processes.get(&pid) {
            Some(process)
                if process.program.eq_ignore_ascii_case("msedgewebview2.exe")
                    && processes.contains_key(&process.parent) =>
            {
                pid = process.parent
            }
            _ => break,
        }
    }
    pid
}

// --------------------------------------------------- Windows' performance counters

struct Counters {
    query: PDH_HQUERY,
    counters: HashMap<&'static str, PDH_HCOUNTER>,
}

impl Counters {
    const PATHS: [(&'static str, &'static str); 5] = [
        ("gpu", r"\GPU Engine(*)\Utilization Percentage"),
        ("gpu_own", r"\GPU Adapter Memory(*)\Dedicated Usage"),
        ("gpu_shared", r"\GPU Adapter Memory(*)\Shared Usage"),
        ("disk_idle", r"\PhysicalDisk(*)\% Idle Time"),
        ("disk_bytes", r"\PhysicalDisk(*)\Disk Bytes/sec"),
    ];

    fn new() -> Self {
        let (mut query, mut counters) = (PDH_HQUERY::default(), HashMap::new());
        unsafe {
            PdhOpenQueryW(PCWSTR::null(), 0, &mut query);
            for (name, path) in Self::PATHS {
                let mut counter = PDH_HCOUNTER::default();
                if PdhAddEnglishCounterW(query, &HSTRING::from(path), 0, &mut counter) == 0 {
                    counters.insert(name, counter);
                }
            }
        }
        Self { query, counters }
    }

    fn collect(&self) {
        unsafe { PdhCollectQueryData(self.query) };
    }

    /// {instance: value}, empty if this laptop has no such counter.
    fn read(&self, name: &str) -> HashMap<String, f64> {
        let mut total = HashMap::new();
        let Some(&counter) = self.counters.get(name) else { return total };
        let format = PDH_FMT(0x8200); // a decimal number that may pass 100
        let (mut size, mut count) = (0, 0);
        unsafe {
            if PdhGetFormattedCounterArrayW(counter, format, &mut size, &mut count, None) != PDH_MORE_DATA {
                return total;
            }
            // The names follow the list in the same block. The block must be aligned like the list.
            let mut room = vec![0u64; (size as usize).div_ceil(8)];
            let list = room.as_mut_ptr() as *mut PDH_FMT_COUNTERVALUE_ITEM_W;
            if PdhGetFormattedCounterArrayW(counter, format, &mut size, &mut count, Some(list)) != 0 {
                return total;
            }
            for item in std::slice::from_raw_parts(list, count as usize) {
                if matches!(item.FmtValue.CStatus, 0 | 1) {
                    // Separate rows can share a name, such as two disks both called "0 C:".
                    let name = item.szName.to_string().unwrap_or_default();
                    *total.entry(name).or_default() += item.FmtValue.Anonymous.doubleValue;
                }
            }
        }
        total
    }
}

impl Drop for Counters {
    fn drop(&mut self) {
        unsafe { PdhCloseQuery(self.query) };
    }
}

// --------------------------------------------------------------- graphics cards

struct Card {
    /// What the counters call it, in lower case.
    id: String,
    name: String,
    own_memory: usize,
}

/// "NVIDIA GeForce RTX 4060 Laptop GPU" is "RTX 4060".
fn card_name(full: &str) -> String {
    let plain = full.replace("(TM)", " ").replace("(R)", " ").replace("Laptop GPU", " ");
    let brands = ["NVIDIA", "GeForce", "AMD", "Intel", "Graphics"];
    let short: Vec<_> = plain.split_whitespace().filter(|word| !brands.contains(word)).collect();
    if short.is_empty() { full.trim().to_string() } else { short.join(" ") }
}

fn graphics_cards() -> Vec<Card> {
    let mut cards = Vec::new();
    unsafe {
        let Ok(factory) = CreateDXGIFactory1::<IDXGIFactory1>() else { return cards };
        for index in 0..16 {
            let Ok(info) = factory.EnumAdapters1(index).and_then(|adapter| adapter.GetDesc1()) else { break };
            if info.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 == 0 {
                cards.push(Card {
                    id: format!("luid_0x{:08x}_0x{:08x}", info.AdapterLuid.HighPart, info.AdapterLuid.LowPart),
                    name: card_name(&from_wide(&info.Description)),
                    own_memory: info.DedicatedVideoMemory,
                });
            }
        }
    }
    cards
}

/// ("luid_…", "eng_3") from "pid_4_luid_0x00000000_0x0000ABCD_phys_0_eng_3_engtype_3D".
fn engine_of(instance: &str) -> Option<(String, String)> {
    let (_, rest) = instance.split_once("luid_")?;
    let (luid, rest) = rest.split_once("_phys_")?;
    let (_, engine) = rest.split_once("_eng_")?;
    Some((format!("luid_{}", luid.to_lowercase()), engine.split('_').next()?.to_string()))
}

// ------------------------------------------------------------------- readings

struct Moment {
    at: Instant,
    processes: HashMap<u32, Process>,
    /// {adapter: (received, sent)}
    network: HashMap<u64, (u64, u64)>,
    /// (idle, all) processor time.
    processor: (u64, u64),
}

struct Stats {
    counters: Counters,
    cards: Vec<Card>,
    buffer: Vec<u64>,
    before: Option<Moment>,
    /// {program: (icon ID, name)}
    names: HashMap<String, (Option<String>, String)>,
}

fn network() -> HashMap<u64, (u64, u64)> {
    let mut found = HashMap::new();
    unsafe {
        let mut table: *mut MIB_IF_TABLE2 = std::ptr::null_mut();
        if GetIfTable2(&mut table).is_err() || table.is_null() {
            return found;
        }
        let rows = std::slice::from_raw_parts((*table).Table.as_ptr(), (*table).NumEntries as usize);
        for row in rows {
            found.insert(row.InterfaceLuid.Value, (row.InOctets, row.OutOctets));
        }
        FreeMibTable(table as _);
    }
    found
}

fn processor_time() -> (u64, u64) {
    let (mut idle, mut kernel, mut user) = (FILETIME::default(), FILETIME::default(), FILETIME::default());
    if unsafe { GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)) }.is_err() {
        return (0, 0);
    }
    let of = |time: FILETIME| (time.dwHighDateTime as u64) << 32 | time.dwLowDateTime as u64;
    (of(idle), of(kernel) + of(user)) // kernel time includes the idle time
}

impl Stats {
    /// Rates need a starting point: create this, wait a moment, then read.
    fn begin() -> Done<Self> {
        let mut stats = Self {
            counters: Counters::new(),
            cards: graphics_cards(),
            buffer: vec![0; (1 << 20) / 8],
            before: None,
            names: HashMap::new(),
        };
        stats.before = Some(stats.measure()?);
        Ok(stats)
    }

    fn measure(&mut self) -> Done<Moment> {
        self.counters.collect();
        Ok(Moment {
            at: Instant::now(),
            processes: processes(&mut self.buffer)?,
            network: network(),
            processor: processor_time(),
        })
    }

    /// What happened since the last time. Names of apps need COM on this thread.
    fn read(&mut self) -> Done<Value> {
        let now = self.measure()?;
        let before = self.before.take();
        let before = before.as_ref().unwrap_or(&now);
        let seconds = (now.at - before.at).as_secs_f64().max(0.001);

        // Virtual adapters repeat the real one's traffic, so take the busiest instead of the sum.
        let traffic = now.network.iter().filter_map(|(adapter, (down, up))| {
            let (down0, up0) = before.network.get(adapter)?;
            Some((down.saturating_sub(*down0), up.saturating_sub(*up0)))
        });
        let (down, up) = traffic.max_by_key(|(down, up)| down + up).unwrap_or_default();

        let (idle, all) = (now.processor.0 - before.processor.0, now.processor.1 - before.processor.1);
        let processor = if all == 0 { 0.0 } else { 100.0 * (1.0 - idle as f64 / all as f64) };
        let mut memory = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
        unsafe { GlobalMemoryStatusEx(&mut memory)? };

        let idle_disks = self.counters.read("disk_idle");
        let busiest = idle_disks.iter().filter(|(disk, _)| *disk != "_Total").map(|(_, idle)| *idle).reduce(f64::min);
        let disk = busiest.map(|idle| {
            let rate = self.counters.read("disk_bytes").get("_Total").copied().unwrap_or(0.0);
            json!({"busy": (100.0 - idle).clamp(0.0, 100.0).round() as i64, "rate": rate.round() as i64})
        });
        let reading = json!({
            "processor": processor.clamp(0.0, 100.0).round() as i64,
            "processes": now.processes.len(),
            "memory": {"used": memory.ullTotalPhys - memory.ullAvailPhys, "total": memory.ullTotalPhys},
            "graphics": self.graphics(),
            "disk": disk,
            "network": {"down": (down as f64 / seconds).round() as i64, "up": (up as f64 / seconds).round() as i64},
            "apps": self.apps(&before.processes, &now.processes, seconds),
        });
        self.before = Some(now);
        Ok(reading)
    }

    fn graphics(&self) -> Vec<Value> {
        let mut engines = HashMap::<(String, String), f64>::new();
        for (instance, value) in self.counters.read("gpu") {
            if let Some(engine) = engine_of(&instance) {
                *engines.entry(engine).or_default() += value;
            }
        }
        let (own, shared) = (self.counters.read("gpu_own"), self.counters.read("gpu_shared"));
        let of = |values: &HashMap<String, f64>, card: &Card| -> f64 {
            values.iter().filter(|(name, _)| name.to_lowercase().starts_with(&card.id)).map(|(_, value)| value).sum()
        };
        let read = |card: &Card| {
            // A card does several jobs at once; like Task Manager, show the busiest.
            let busy = engines.iter().filter(|((id, _), _)| *id == card.id).map(|(_, value)| *value).fold(0.0, f64::max);
            json!({
                "name": card.name,
                "busy": busy.min(100.0).round() as i64,
                "used": (of(&own, card) + of(&shared, card)).round() as i64,
                "total": (card.own_memory > 1 << 30).then_some(card.own_memory),
            })
        };
        self.cards.iter().map(read).collect()
    }

    fn apps(&mut self, before: &HashMap<u32, Process>, now: &HashMap<u32, Process>, seconds: f64) -> Vec<Value> {
        let apps = busiest_apps(before, now, seconds);
        apps.into_iter()
            .map(|app| {
                let (icon, name) = self.names.entry(app.program.clone()).or_insert_with(|| {
                    let known = if WINDOWS.contains(&app.program.as_str()) { None } else { sound::identify(app.pid) };
                    match known {
                        Some(known) => (Some(known.id), known.name),
                        None => (None, app.program.trim_end_matches(".exe").to_string()),
                    }
                });
                json!({
                    "id": app.program, "name": name, "icon": icon,
                    "processor": app.processor, "memory": app.memory,
                })
            })
            .collect()
    }
}

thread_local! {
    static CURRENT: RefCell<Option<Stats>> = const { RefCell::new(None) };
}

/// Starts measuring on this thread, for `read` a moment later and `stop` at the end.
pub fn start() -> Done {
    CURRENT.set(Some(Stats::begin()?));
    Ok(())
}

pub fn read() -> Done<Value> {
    CURRENT.with_borrow_mut(|stats| stats.as_mut().ok_or(Fault::Other("not measuring".into()))?.read())
}

pub fn stop() -> Done {
    CURRENT.set(None);
    Ok(())
}

#[derive(Clone, Debug, PartialEq)]
struct Usage {
    program: String,
    pid: u32,
    /// Percent of the whole processor.
    processor: f64,
    memory: i64,
}

fn busiest_apps(before: &HashMap<u32, Process>, now: &HashMap<u32, Process>, seconds: f64) -> Vec<Usage> {
    let mut apps = HashMap::<&str, Usage>::new();
    let mut pids: Vec<_> = now.keys().copied().collect();
    pids.sort_unstable(); // so an app is always known by the same process
    for pid in pids {
        let (process, main) = (&now[&pid], program_of(pid, now));
        let program = &now[&main].program;
        let app = apps
            .entry(program)
            .or_insert_with(|| Usage { program: program.clone(), pid: main, processor: 0.0, memory: 0 });
        // Unless it is a new process under an old number.
        if let Some(old) = before.get(&pid).filter(|old| old.program == process.program) {
            app.processor += (process.ticks - old.ticks).max(0) as f64;
        }
        app.memory += process.memory;
    }
    let mut apps: Vec<_> = apps.into_values().collect();
    for app in &mut apps {
        app.processor = (app.processor / 1e5 / seconds / processors() as f64 * 10.0).round() / 10.0;
    }
    apps.sort_by(|a, b| b.memory.cmp(&a.memory));
    let by_memory: Vec<_> = apps.iter().take(SHOWN).cloned().collect();
    apps.sort_by(|a, b| b.processor.total_cmp(&a.processor));
    apps.truncate(SHOWN);
    let more: Vec<_> = by_memory.into_iter().filter(|app| !apps.contains(app)).collect();
    apps.extend(more);
    apps
}

#[cfg(test)]
mod tests {
    use super::*;

    fn process(parent: u32, program: &str, ticks: i64, memory: i64) -> Process {
        Process { parent, program: program.into(), ticks, memory }
    }

    #[test]
    fn helpers_count_towards_their_app() {
        let before = HashMap::from([
            (1, process(0, "WhatsApp.exe", 0, 10)),
            (2, process(1, "msedgewebview2.exe", 0, 20)),
            (3, process(2, "msedgewebview2.exe", 0, 30)),
            (4, process(99, "msedgewebview2.exe", 0, 5)), // its app has closed
            (5, process(0, "old.exe", 900, 1)),
        ]);
        let mut now = before.clone();
        now.get_mut(&3).unwrap().ticks = 10_000_000 * processors() as i64; // one second of everything
        now.insert(5, process(0, "new.exe", 100, 1)); // the number was used again
        let apps = busiest_apps(&before, &now, 2.0);
        assert_eq!(apps[0], Usage { program: "WhatsApp.exe".into(), pid: 1, processor: 50.0, memory: 60 });
        assert_eq!(apps.iter().find(|app| app.program == "new.exe").unwrap().processor, 0.0);
        assert_eq!(apps.len(), 3);
    }

    #[test]
    fn a_loop_of_parents_ends() {
        let processes =
            HashMap::from([(1, process(2, "msedgewebview2.exe", 0, 0)), (2, process(1, "msedgewebview2.exe", 0, 0))]);
        program_of(1, &processes);
    }

    #[test]
    fn graphics_cards_are_recognised() {
        assert_eq!(card_name("NVIDIA GeForce RTX 4060 Laptop GPU"), "RTX 4060");
        assert_eq!(card_name("AMD Radeon(TM) 780M Graphics"), "Radeon 780M");
        assert_eq!(card_name("Intel(R) Graphics"), "Intel(R) Graphics");
        assert_eq!(
            engine_of("pid_4_luid_0x00000000_0x0000ABCD_phys_0_eng_3_engtype_VideoDecode"),
            Some(("luid_0x00000000_0x0000abcd".into(), "3".into()))
        );
        assert_eq!(engine_of("_Total"), None);
    }

    #[test]
    fn this_laptop_can_be_read() {
        let mut stats = Stats::begin().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(300));
        let reading = stats.read().unwrap();
        assert!(reading["processes"].as_u64().unwrap() > 20);
        assert!(reading["memory"]["used"].as_u64().unwrap() < reading["memory"]["total"].as_u64().unwrap());
        assert!(reading["apps"].as_array().unwrap().len() >= SHOWN);
    }
}
