//! What Activity Monitor shows.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;
use std::time::Instant;

use serde_json::{Value, json};
use sysinfo::{Gpus, Networks, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};

use super::{pc, sound};
use crate::busiest::{self, Usage};
use crate::fault::{Done, Fault};

struct Stats {
    system: System,
    networks: Networks,
    /// Not every Mac says how busy its graphics are.
    graphics: Option<Gpus>,
    read_at: Instant,
    /// {process ID: milliseconds of processor time so far}
    busy: HashMap<u32, u64>,
    /// {program: (icon ID, name)}
    names: HashMap<String, (Option<String>, String)>,
}

fn failed(error: impl std::fmt::Display) -> Fault {
    Fault::Other(error.to_string())
}

/// The app a program belongs to: apps keep their helpers inside themselves.
fn app_of(program: &str) -> &str {
    match program.find(".app/") {
        Some(end) => &program[..end + 4],
        None => program,
    }
}

impl Stats {
    /// Rates need a starting point: create this, wait a moment, then read.
    fn begin() -> Done<Self> {
        let mut stats = Self {
            system: System::new().map_err(failed)?,
            networks: Networks::new_with_refreshed_list().map_err(failed)?,
            graphics: Gpus::new_with_refreshed_list().ok(),
            read_at: Instant::now(),
            busy: HashMap::new(),
            names: HashMap::new(),
        };
        stats.measure();
        stats.busy = stats.processor_time();
        Ok(stats)
    }

    /// Returns how many seconds it has been since the last time.
    fn measure(&mut self) -> f64 {
        self.system.refresh_cpu_usage();
        self.system.refresh_memory();
        let wanted = ProcessRefreshKind::nothing().with_cpu().with_memory().with_exe(UpdateKind::OnlyIfNotSet);
        self.system.refresh_processes_specifics(ProcessesToUpdate::All, true, wanted);
        self.networks.refresh(true);
        if let Some(graphics) = &mut self.graphics {
            graphics.refresh(false);
        }
        std::mem::replace(&mut self.read_at, Instant::now()).elapsed().as_secs_f64().max(0.001)
    }

    fn processor_time(&self) -> HashMap<u32, u64> {
        self.system.processes().iter().map(|(pid, process)| (pid.as_u32(), process.accumulated_cpu_time())).collect()
    }

    fn read(&mut self) -> Done<Value> {
        let seconds = self.measure();
        // Bridges repeat the real one's traffic, so take the busiest instead of the sum.
        let real = self.networks.iter().filter(|(name, _)| !name.to_string_lossy().starts_with("lo"));
        let traffic = real.map(|(_, data)| (data.received(), data.transmitted()));
        let (down, up) = traffic.max_by_key(|(down, up)| down + up).unwrap_or_default();
        let rate = |bytes: u64| (bytes as f64 / seconds).round() as i64;
        Ok(json!({
            "processor": self.system.global_cpu_usage().clamp(0.0, 100.0).round() as i64,
            "processes": self.system.processes().len(),
            "memory": {"used": self.system.used_memory(), "total": self.system.total_memory()},
            "graphics": self.graphics(),
            "disk": null,
            "network": {"down": rate(down), "up": rate(up)},
            "apps": self.apps(seconds),
        }))
    }

    fn graphics(&self) -> Vec<Value> {
        let cards = self.graphics.iter().flat_map(|cards| cards.iter());
        let read = |card: &sysinfo::Gpu| {
            // It shares the laptop's memory, so there is no total of its own.
            Some(json!({
                "name": "Graphics", "busy": card.usage()?.clamp(0.0, 100.0).round() as i64,
                "used": card.used_memory().unwrap_or(0), "total": null,
            }))
        };
        cards.filter_map(read).take(1).collect()
    }

    fn apps(&mut self, seconds: f64) -> Vec<Value> {
        let busy = self.processor_time();
        let before = std::mem::replace(&mut self.busy, busy);
        let processors = std::thread::available_parallelism().map_or(1, |count| count.get()) as f64;
        let mut apps = HashMap::<String, Usage>::new();
        for (pid, process) in self.system.processes() {
            // Without a place it is one of macOS' own, known by its name.
            let program = process.exe().filter(|place| place.is_absolute()).map(|place| place.to_string_lossy().into_owned());
            let program = program.unwrap_or_else(|| process.name().to_string_lossy().into_owned());
            let program = app_of(&program).to_string();
            let app = apps.entry(program.clone()).or_insert_with(|| Usage { program, pid: pid.as_u32(), ..Default::default() });
            // Counted here, because sysinfo repeats its last figure for programs that do nothing.
            let pid = pid.as_u32();
            let milliseconds = before.get(&pid).map_or(0, |before| self.busy[&pid].saturating_sub(*before));
            app.processor += milliseconds as f64 / (seconds * 10.0) / processors;
            app.memory += process.memory() as i64;
        }
        for app in apps.values_mut() {
            app.processor = (app.processor * 10.0).round() / 10.0;
        }
        let shown = busiest::pick(apps.into_values().collect());
        shown
            .into_iter()
            .map(|app| {
                let (icon, name) = self.names.entry(app.program.clone()).or_insert_with(|| describe(&app.program));
                json!({
                    "id": app.program, "name": name, "icon": icon,
                    "processor": app.processor, "memory": app.memory,
                })
            })
            .collect()
    }
}

/// (icon ID, name)
fn describe(program: &str) -> (Option<String>, String) {
    if program.ends_with(".app") {
        return (Some(sound::offer_icon(program)), pc::name_of(program));
    }
    let name = Path::new(program).file_name().map(|name| name.to_string_lossy().into_owned());
    (None, name.unwrap_or_else(|| program.into()))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn helpers_count_towards_their_app() {
        let chrome = "/Applications/Google Chrome.app";
        assert_eq!(app_of(&format!("{chrome}/Contents/MacOS/Google Chrome")), chrome);
        let helper = "Contents/Frameworks/Google Chrome Helper.app/Contents/MacOS/Google Chrome Helper";
        assert_eq!(app_of(&format!("{chrome}/{helper}")), chrome);
        assert_eq!(app_of("/usr/sbin/coreaudiod"), "/usr/sbin/coreaudiod");
        assert_eq!(describe("/usr/sbin/coreaudiod"), (None, "coreaudiod".into()));
    }

    #[test]
    fn this_laptop_can_be_read() {
        start().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(400));
        let reading = read().unwrap();
        stop().unwrap();
        println!("{reading}");
        assert!(reading["processes"].as_u64().unwrap() > 20);
        assert!(reading["memory"]["used"].as_u64().unwrap() < reading["memory"]["total"].as_u64().unwrap());
        assert!(reading["apps"].as_array().unwrap().len() >= 10);
    }
}
