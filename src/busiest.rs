//! Which apps to show on the Stats page.

/// Apps by processor, and as many by memory.
const SHOWN: usize = 10;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Usage {
    pub program: String,
    pub pid: u32,
    /// Percent of the whole processor.
    pub processor: f64,
    pub memory: i64,
}

/// The ones using the most of either, so the phone can sort by both.
pub fn pick(mut apps: Vec<Usage>) -> Vec<Usage> {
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

    #[test]
    fn the_busiest_of_both_kinds_are_picked_once() {
        let app = |pid: u32, processor: f64, memory: i64| Usage { program: pid.to_string(), pid, processor, memory };
        // 30 apps: the higher the number the busier, and the lower the more memory.
        let picked = pick((0..30).map(|pid| app(pid, pid as f64, 30 - pid as i64)).collect());
        let pids: Vec<_> = picked.iter().map(|app| app.pid).collect();
        assert_eq!(pids, (20..30).rev().chain(0..10).collect::<Vec<_>>());
        assert_eq!(pick(vec![app(1, 1.0, 1)]).len(), 1);
    }
}
