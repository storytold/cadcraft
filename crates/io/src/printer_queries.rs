//! Asking the system about each of its printers at once: a printer whose driver (or print server)
//! is slow or never answers holds up neither the others nor the listing. Each printer is asked on
//! a thread of its own; the listing takes the answers that came within its time and leaves the
//! rest out. A printer whose question from an earlier listing is still unanswered is not asked
//! again until it is answered, so listings never pile up threads blocked in one driver.

use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

/// The printers being asked about, by name: a question still unanswered (perhaps forever).
pub(crate) type Asking = Mutex<Vec<String>>;

/// Takes a printer's name off [`Asking`] when its question ends, answered or not (a panic too).
struct Asked {
    asking: &'static Asking,
    name: String,
}

impl Drop for Asked {
    fn drop(&mut self) {
        let mut a = self.asking.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(i) = a.iter().position(|n| *n == self.name) {
            a.swap_remove(i);
        }
    }
}

/// `query` asked about every printer of `items` (a name and what the query needs) at once, each
/// on a thread of its own: the answers that came within `time`, in the order of `items`. A
/// printer still being asked about since an earlier call (listed in `asking`) is left out, as
/// is one whose thread can't be started or whose query gives nothing.
pub(crate) fn ask_each<D, T, F>(asking: &'static Asking, items: Vec<(String, D)>, time: Duration, query: F) -> Vec<T>
where
    D: Send + 'static,
    T: Send + 'static,
    F: Fn(D) -> Option<T> + Send + Sync + 'static,
{
    let end = Instant::now() + time;
    let query = Arc::new(query);
    let (tx, rx) = mpsc::channel::<(usize, Option<T>)>();
    let mut started = 0usize;
    for (i, (name, item)) in items.into_iter().enumerate() {
        {
            let mut a = asking.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            if a.contains(&name) {
                continue;
            }
            a.push(name.clone());
        }
        let guard = Asked { asking, name };
        let (tx, query) = (tx.clone(), query.clone());
        let spawned = std::thread::Builder::new().name("printer-query".into()).spawn(move || {
            let _asked = guard;
            let _ = tx.send((i, query(item)));
        });
        // A thread that could not start dropped its guard: the printer is free to be asked again.
        if spawned.is_ok() {
            started += 1;
        }
    }
    drop(tx);
    let mut answers: Vec<(usize, T)> = Vec::new();
    for _ in 0..started {
        let left = end.saturating_duration_since(Instant::now());
        match rx.recv_timeout(left) {
            Ok((i, Some(t))) => answers.push((i, t)),
            Ok((_, None)) => {}
            // Out of time, or every thread still running ended without an answer (a panic).
            Err(_) => break,
        }
    }
    answers.sort_by_key(|(i, _)| *i);
    answers.into_iter().map(|(_, t)| t).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static ASKING: Asking = Mutex::new(Vec::new());
    static ASKED_SLOW: AtomicUsize = AtomicUsize::new(0);
    static RELEASE: Mutex<Option<mpsc::Receiver<()>>> = Mutex::new(None);

    /// `Slow` doesn't answer until the test lets it; the others answer at once.
    fn query(name: &'static str) -> Option<&'static str> {
        if name == "Slow" {
            ASKED_SLOW.fetch_add(1, Ordering::SeqCst);
            let held = RELEASE.lock().ok().and_then(|mut r| r.take());
            if let Some(rx) = held {
                let _ = rx.recv();
            }
        }
        Some(name)
    }

    fn items() -> Vec<(String, &'static str)> {
        ["Office", "Slow", "Plotter"].iter().map(|n| (n.to_string(), *n)).collect()
    }

    /// A printer that doesn't answer leaves the others listed, is not asked again while its
    /// question is unanswered, and is listed again once it answers (#2171 review).
    #[test]
    fn a_printer_that_does_not_answer_holds_up_none_of_the_others() {
        let (release, rx) = mpsc::channel();
        *RELEASE.lock().unwrap() = Some(rx);
        let first = ask_each(&ASKING, items(), Duration::from_millis(300), query);
        assert_eq!(first, ["Office", "Plotter"]);
        let second = ask_each(&ASKING, items(), Duration::from_millis(300), query);
        assert_eq!(second, ["Office", "Plotter"]);
        assert_eq!(ASKED_SLOW.load(Ordering::SeqCst), 1, "the unanswered printer is not asked again");
        release.send(()).unwrap();
        let start = Instant::now();
        while ASKING.lock().unwrap().contains(&"Slow".to_string()) && start.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(10));
        }
        let third = ask_each(&ASKING, items(), Duration::from_secs(5), query);
        assert_eq!(third, ["Office", "Slow", "Plotter"]);
    }
}
