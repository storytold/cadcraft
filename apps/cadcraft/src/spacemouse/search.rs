//! When to look for a 3D mouse. On Linux one scan reads hundreds of sysfs files, so it is repeated
//! only while it may find something new.

use std::{
    collections::BTreeSet,
    path::PathBuf,
    time::{Duration, Instant},
};

const FIRST_WAIT: Duration = Duration::from_secs(2);
const LONGEST_WAIT: Duration = Duration::from_secs(16);

/// The HID devices the system lists, `None` if it has no list that is cheap to read.
pub type Nodes = Option<BTreeSet<PathBuf>>;

/// Each link's target has a number that is new for every connection, so a device that takes over the
/// name of another one still changes the list.
#[cfg(target_os = "linux")]
pub fn nodes() -> Nodes {
    let entries = std::fs::read_dir("/sys/class/hidraw").ok()?;
    Some(entries.flatten().map(|entry| entry.path()).map(|path| path.read_link().unwrap_or(path)).collect())
}

#[cfg(not(target_os = "linux"))]
pub fn nodes() -> Nodes {
    None
}

/// The scans that found nothing since the search began. Start a new one after a device was found.
#[derive(Default)]
pub struct Search {
    last: Option<Scan>,
}

struct Scan {
    at: Instant,
    nodes: Nodes,
    /// How long until the next scan if the list stays the same.
    wait: Duration,
}

impl Search {
    /// Whether to scan now. A change in the list asks for a scan at once. Otherwise the waits get
    /// longer, and with a list to watch the scans then stop: the few repeats are for a device that
    /// was listed before it was ready.
    pub fn due(&mut self, now: Instant, nodes: Nodes) -> bool {
        let wait = match &self.last {
            Some(last) if last.nodes == nodes => {
                let settled = nodes.is_some() && last.wait >= LONGEST_WAIT;
                if settled || now.saturating_duration_since(last.at) < last.wait {
                    return false;
                }
                (last.wait * 2).min(LONGEST_WAIT)
            }
            _ => FIRST_WAIT,
        };
        self.last = Some(Scan { at: now, nodes, wait });
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn listed(names: &[&str]) -> Nodes {
        Some(names.iter().map(PathBuf::from).collect())
    }

    /// The seconds at which a search scans when asked every second for ten minutes.
    fn scans(search: &mut Search, start: Instant, nodes: &Nodes) -> Vec<u64> {
        (0..600).filter(|&second| search.due(start + Duration::from_secs(second), nodes.clone())).collect()
    }

    #[test]
    fn scans_stop_until_the_device_list_changes() {
        let (mut search, start) = (Search::default(), Instant::now());
        let seconds = scans(&mut search, start, &listed(&["keyboard"]));
        assert_eq!(seconds.first(), Some(&0), "the first scan does not wait");
        assert!(seconds.len() > 1, "a device that was not ready gets another scan");
        assert!(seconds.iter().all(|&second| second < 60), "an unchanged list is left alone: {seconds:?}");

        let later = start + Duration::from_secs(600);
        assert!(search.due(later, listed(&["keyboard", "mouse"])), "a device plugged in is looked at, at once");
        assert!(!search.due(later, listed(&["keyboard", "mouse"])));
    }

    #[test]
    fn without_a_device_list_scans_get_rarer_but_go_on() {
        let seconds = scans(&mut Search::default(), Instant::now(), &None);
        let gaps: Vec<u64> = seconds.iter().zip(seconds.iter().skip(1)).map(|(a, b)| b - a).collect();
        assert!(gaps.is_sorted() && gaps.last() > gaps.first(), "{gaps:?}");
        assert!(seconds.last().is_some_and(|&second| second > 540), "a device plugged in late is still found: {seconds:?}");
    }
}
