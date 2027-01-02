//! Drawing locks: who has a drawing open (WHOHAS), for drawings shared on a network folder (#540).
//!
//! While a drawing opened from a file is open, the app keeps a small lock file beside it,
//! `.<file name>.cadcraft-lock`, holding who opened it (user, computer, app instance, when).
//! The file's modification time is its heartbeat: the app touches it every [`HEARTBEAT_SECS`],
//! and a lock not touched for [`STALE_SECS`] belongs to an app that is no longer running (a crash
//! leaves it behind, and it is then ignored and taken over).
//!
//! A lock only informs: opening a drawing someone else has open says so on the command line and
//! in the status bar, and the drawing opens anyway (their lock stays theirs). The only lock
//! files ever deleted are this app instance's own and stale ones it takes over. The format is CADCraft's own (JSON), not AutoCAD's `.dwl`.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// How often a held lock is touched, in seconds.
pub const HEARTBEAT_SECS: u64 = 60;
/// A lock not touched for this long is stale, in seconds.
pub const STALE_SECS: u64 = 5 * 60;
/// The first wait before a lock that could not be taken is tried again; it doubles each time, up to
/// the heartbeat.
#[cfg(not(target_arch = "wasm32"))]
const RETRY: std::time::Duration = std::time::Duration::from_secs(1);
/// Largest lock file read (bytes): anything bigger isn't ours.
#[cfg(not(target_arch = "wasm32"))]
const MAX_LOCK_BYTES: u64 = 4096;

/// Who holds a lock.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Holder {
    pub user: String,
    pub host: String,
    /// The app instance (see [`crate::autosave::Autosaver::instance`]).
    pub instance: String,
    /// When the drawing was opened, in seconds since 1970.
    pub opened: u64,
}

/// The lock file of the drawing at `drawing`.
pub fn lock_path(drawing: &Path) -> PathBuf {
    let name = drawing.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    drawing.with_file_name(format!(".{name}.cadcraft-lock"))
}

/// Whether drawings at `path` get a lock: drawing files only (not exports).
#[cfg(not(target_arch = "wasm32"))]
fn lockable(path: &str) -> bool {
    let ext = Path::new(path).extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    matches!(ext.as_str(), "dwg" | "dxf" | "dwt")
}

/// `secs` since 1970 as `YYYY-MM-DD HH:MM` (UTC).
pub fn utc(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let (h, m) = ((secs % 86_400) / 3600, (secs % 3600) / 60);
    // Civil date from days since 1970 (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let mo = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(mo <= 2);
    format!("{y:04}-{mo:02}-{d:02} {h:02}:{m:02} UTC")
}

impl Holder {
    /// "user on host since …".
    pub fn describe(&self) -> String {
        let who = if self.user.is_empty() { "someone" } else { self.user.as_str() };
        let host = if self.host.is_empty() { String::new() } else { format!(" on {}", self.host) };
        format!("{who}{host}, since {}", utc(self.opened))
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub use native::*;

#[cfg(not(target_arch = "wasm32"))]
mod native {
    use std::collections::{HashMap, HashSet};
    use std::time::{Duration, Instant, SystemTime};

    use super::{HEARTBEAT_SECS, Holder, MAX_LOCK_BYTES, Path, PathBuf, RETRY, STALE_SECS, lock_path, lockable};
    use crate::Session;

    /// This user's name, from the environment.
    fn user() -> String {
        ["USER", "USERNAME", "LOGNAME"].iter().find_map(|k| std::env::var(k).ok().filter(|v| !v.trim().is_empty())).unwrap_or_default()
    }

    /// This computer's name (looked up once).
    fn host() -> String {
        static HOST: std::sync::OnceLock<String> = std::sync::OnceLock::new();
        HOST.get_or_init(|| {
            if let Some(h) = ["COMPUTERNAME", "HOSTNAME"].iter().find_map(|k| std::env::var(k).ok().filter(|v| !v.trim().is_empty())) {
                return h;
            }
            std::process::Command::new("hostname")
                .stdin(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .output()
                .ok()
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().chars().take(255).collect())
                .unwrap_or_default()
        })
        .clone()
    }

    fn now_secs() -> u64 {
        SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
    }

    /// The holder of the lock on `drawing` while its lock is fresh (touched within
    /// [`STALE_SECS`]); `None` when there is no lock, it is stale, it can't be read or it isn't one
    /// of ours.
    pub fn holder(drawing: &Path) -> Option<Holder> {
        fresh(drawing).ok().flatten()
    }

    /// [`holder`], with an error when there is a lock that can't be read: it may be another app's.
    pub(crate) fn fresh(drawing: &Path) -> std::io::Result<Option<Holder>> {
        let lock = lock_path(drawing);
        let gone = |e: std::io::Error| if e.kind() == std::io::ErrorKind::NotFound { Ok(None) } else { Err(e) };
        let meta = match std::fs::metadata(&lock) {
            Ok(meta) if meta.is_file() => meta,
            Ok(_) => return Ok(None),
            Err(e) => return gone(e),
        };
        // A time in the future (clock changes, another computer's clock) counts as fresh.
        let Ok(age) = meta.modified().map(|m| SystemTime::now().duration_since(m).unwrap_or_default()) else { return Ok(None) };
        if age >= Duration::from_secs(STALE_SECS) {
            return Ok(None);
        }
        read(&lock).or_else(gone)
    }

    /// Who the lock file `lock` names, however old it is; `None` when it isn't one of ours. At most
    /// [`MAX_LOCK_BYTES`] are read: anyone who can write to a shared folder can put a large file there.
    fn read(lock: &Path) -> std::io::Result<Option<Holder>> {
        use std::io::Read;
        if !std::fs::metadata(lock)?.is_file() {
            return Ok(None);
        }
        let mut bytes = Vec::new();
        std::fs::File::open(lock)?.take(MAX_LOCK_BYTES + 1).read_to_end(&mut bytes)?;
        Ok(if bytes.len() as u64 > MAX_LOCK_BYTES { None } else { serde_json::from_slice(&bytes).ok() })
    }

    /// This instance's lock contents for `drawing`, staged next to its lock file.
    fn stage(drawing: &Path, h: &Holder) -> std::io::Result<PathBuf> {
        let lock = lock_path(drawing);
        let tmp = lock.with_file_name(format!(
            "{}.{}.tmp",
            lock.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(),
            std::process::id()
        ));
        let bytes = serde_json::to_vec(h).unwrap_or_default();
        match create_new_with(&tmp, &bytes) {
            // The name is taken (a leftover of a crashed run with the same pid, or an entry planted
            // in the shared folder): remove that entry itself (a symlink is removed, not followed)
            // and create the file again.
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                std::fs::remove_file(&tmp)?;
                create_new_with(&tmp, &bytes)?;
            }
            r => r?,
        }
        Ok(tmp)
    }

    /// Create `path` (which must not exist, so no symlink there is followed) holding `bytes`.
    fn create_new_with(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
        use std::io::Write;
        std::fs::OpenOptions::new().write(true).create_new(true).open(path)?.write_all(bytes)
    }

    /// Write this instance's lock on `drawing` (staged, then renamed over any stale one).
    fn write(drawing: &Path, h: &Holder) -> std::io::Result<()> {
        let tmp = stage(drawing, h)?;
        std::fs::rename(&tmp, lock_path(drawing)).inspect_err(|_| {
            let _ = std::fs::remove_file(&tmp);
        })
    }

    /// Take the lock on `drawing` when there is none or it is stale: whether it is now this
    /// instance's. With no lock file it is created atomically (two apps opening the drawing at
    /// once can't both get it); a stale one is replaced and read back, so of two apps taking it
    /// over at once only the last one keeps it. An error when it could not be taken, or when the
    /// lock there can't be read and so may be another app's.
    fn claim(drawing: &Path, h: &Holder) -> std::io::Result<bool> {
        let lock = lock_path(drawing);
        // Taken meanwhile by another app (its lock is fresh again): leave it.
        let taken = || fresh(drawing).map(|o| o.is_some_and(|o| o.instance != h.instance));
        if !lock.exists() {
            return create(drawing, h);
        }
        if taken()? {
            return Ok(false);
        }
        let tmp = stage(drawing, h)?;
        if std::fs::rename(&tmp, &lock).is_ok() {
            return owned(drawing, &h.instance);
        }
        let _ = std::fs::remove_file(&tmp);
        // Windows can refuse for many seconds to rename over a lock that was made as a hard link, as
        // earlier versions made them, though no program has it open (#4836). Deleting it works then.
        if taken()? {
            return Ok(false);
        }
        std::fs::remove_file(&lock)?;
        create(drawing, h)
    }

    /// Create the lock on `drawing`, which has none: whether it is now this instance's. Others see
    /// it with all its contents or not at all.
    fn create(drawing: &Path, h: &Holder) -> std::io::Result<bool> {
        let lock = lock_path(drawing);
        // Not on Windows, see [`claim`]: there the file can't be opened by others until it is whole.
        if !cfg!(windows) {
            let tmp = stage(drawing, h)?;
            // A hard link appears with the whole lock written, or fails when the lock exists.
            let linked = std::fs::hard_link(&tmp, &lock);
            let _ = std::fs::remove_file(&tmp);
            match linked {
                Ok(()) => return Ok(true),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => return Ok(false),
                // No hard links on this file system.
                Err(_) => {}
            }
        }
        // Only if it isn't there, a symlink included.
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(windows)]
        std::os::windows::fs::OpenOptionsExt::share_mode(&mut options, 0);
        let mut file = match options.open(&lock) {
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => return Ok(false),
            r => r?,
        };
        let written = std::io::Write::write_all(&mut file, &serde_json::to_vec(h).unwrap_or_default());
        drop(file);
        if let Err(e) = written {
            let _ = std::fs::remove_file(&lock);
            return Err(e);
        }
        owned(drawing, &h.instance)
    }

    /// Touch a held lock (its modification time is the heartbeat).
    fn touch(drawing: &Path) -> std::io::Result<()> {
        std::fs::OpenOptions::new().write(true).open(lock_path(drawing))?.set_modified(SystemTime::now())
    }

    /// Whether the lock on `drawing` names `instance`, however long ago it was touched.
    fn owned(drawing: &Path, instance: &str) -> std::io::Result<bool> {
        Ok(read(&lock_path(drawing))?.is_some_and(|h| h.instance == instance))
    }

    /// Delete the lock on `drawing` if it is still `instance`'s.
    fn release(drawing: &Path, instance: &str) {
        if owned(drawing, instance).unwrap_or(false) {
            let _ = std::fs::remove_file(lock_path(drawing));
        }
    }

    /// The note that `h` also has the drawing at `path` (named `p`) open.
    fn also_open(path: &Path, p: &str, h: &Holder) -> String {
        let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| p.to_string());
        format!("{name} is also open by {}. Saving it here can overwrite their changes (or theirs yours).", h.describe())
    }

    /// This instance's lock contents.
    fn me(instance: &str) -> Holder {
        Holder { user: user(), host: host(), instance: instance.to_string(), opened: now_secs() }
    }

    /// [`me`] for the lock on `drawing`, with the time of the one there when it is this instance's:
    /// the drawing has been open since then.
    fn mine(drawing: &Path, instance: &str) -> Holder {
        let there = read(&lock_path(drawing)).ok().flatten().filter(|h| h.instance == instance);
        Holder { opened: there.map_or_else(now_secs, |h| h.opened), ..me(instance) }
    }

    /// The drawing locks of one running app.
    pub struct Locks {
        /// How often held locks are touched and others' locks looked at again.
        beat: Duration,
        /// Drawings this app holds the lock of, with when it was last touched.
        held: HashMap<String, Instant>,
        /// Drawings open here that someone else holds, with when that was last checked.
        others: HashMap<String, Instant>,
        /// Drawings whose lock could not be taken (another program has the file open, or the folder
        /// can't be written to), with when that was last tried and how long to wait.
        failed: HashMap<String, (Instant, Duration)>,
        /// What to tell the user (someone else has a drawing open), taken by [`Locks::take_notes`].
        notes: Vec<String>,
    }

    impl Default for Locks {
        fn default() -> Self {
            Locks::with_heartbeat(Duration::from_secs(HEARTBEAT_SECS))
        }
    }

    impl Locks {
        /// Locks touched (and others' looked at again) every `beat` instead of [`HEARTBEAT_SECS`].
        pub fn with_heartbeat(beat: Duration) -> Self {
            Locks { beat, held: HashMap::new(), others: HashMap::new(), failed: HashMap::new(), notes: Vec::new() }
        }

        /// Bring the locks in line with the drawings open in `s`: take the lock of a drawing just
        /// opened from a file (or note who else has it open), touch held locks every
        /// [`HEARTBEAT_SECS`], take over a lock its holder let go stale, and release the locks of
        /// drawings no longer open here (closed, or saved under another name). A lock that can't be
        /// taken isn't held, and is tried again soon.
        pub fn sync(&mut self, s: &Session, instance: &str) {
            let open: HashSet<String> = s.docs.iter().filter_map(|d| d.path.clone()).filter(|p| lockable(p)).collect();
            // A lock that could not be taken may still be this app's, from before its folder could
            // not be reached: released as well.
            let gone: Vec<String> = self.held.keys().chain(self.failed.keys()).filter(|p| !open.contains(*p)).cloned().collect();
            for p in gone {
                release(Path::new(&p), instance);
                self.held.remove(&p);
                self.failed.remove(&p);
            }
            self.others.retain(|p, _| open.contains(p));
            let beat = self.beat;
            for p in open {
                let path = Path::new(&p);
                if let Some(at) = self.held.get(&p) {
                    if at.elapsed() < beat {
                        continue;
                    }
                    // Still ours? Another app may have taken it over (this one was asleep past
                    // STALE_SECS): then it is theirs, and noted below. A lock removed meanwhile (by
                    // hand, a sync tool) is taken again below, as is one that names an app that is
                    // gone: touching that one would bring it back to life.
                    let ours = match owned(path, instance) {
                        // Out of reach (the folder is offline, or can't be written to now): tried
                        // again soon.
                        Ok(true) => touch(path).is_ok() || write(path, &mine(path, instance)).is_ok(),
                        // It can't be read now, but no app takes over a lock touched this recently:
                        // left untouched it would go stale with the drawing still open here.
                        Err(_) => at.elapsed() < Duration::from_secs(STALE_SECS) && touch(path).is_ok(),
                        Ok(false) => false,
                    };
                    if ours {
                        self.held.insert(p, Instant::now());
                        continue;
                    }
                    self.held.remove(&p);
                }
                if let Some((at, wait)) = self.failed.get(&p)
                    && at.elapsed() < *wait
                {
                    continue;
                }
                if let Some(at) = self.others.get(&p)
                    && at.elapsed() < beat
                {
                    continue;
                }
                match holder(path) {
                    Some(h) if h.instance != instance => {
                        if !self.others.contains_key(&p) {
                            self.notes.push(also_open(path, &p, &h));
                        }
                        self.failed.remove(&p);
                        self.others.insert(p, Instant::now());
                    }
                    _ => {
                        let claimed = claim(path, &mine(path, instance));
                        self.claimed(p, claimed, instance);
                    }
                }
            }
        }

        /// Record what [`claim`] answered for the drawing at `p`.
        fn claimed(&mut self, p: String, claimed: std::io::Result<bool>, instance: &str) {
            let path = Path::new(&p);
            match (claimed, holder(path).filter(|h| h.instance != instance)) {
                // No lock, a stale one or our own: now ours.
                (Ok(true), _) => {
                    self.others.remove(&p);
                    self.failed.remove(&p);
                    self.held.insert(p, Instant::now());
                }
                // Another app took it first: tell the user as for a lock found.
                (Ok(false), Some(h)) => {
                    self.notes.push(also_open(path, &p, &h));
                    self.failed.remove(&p);
                    self.others.insert(p, Instant::now());
                }
                // Not ours, so not held. A folder we can't write to just gets no lock: the waits
                // grow to the heartbeat, and nothing is said. Tried again soon as well when another
                // app took it first but can't be named yet: it may still be writing it.
                _ => {
                    self.others.remove(&p);
                    let wait = self.failed.get(&p).map_or(RETRY, |(_, wait)| wait.saturating_mul(2)).min(self.beat);
                    self.failed.insert(p, (Instant::now(), wait));
                }
            }
        }

        /// How long until [`Locks::sync`] next has a lock to touch, look at again or try to take
        /// again (the shortest wait over held locks, others' and those that failed), so an idle
        /// host still wakes up for it; `None` when no drawing open here can have a lock.
        pub fn next_beat(&self) -> Option<Duration> {
            let beats = self.held.values().chain(self.others.values()).map(|at| self.beat.saturating_sub(at.elapsed()));
            beats.chain(self.failed.values().map(|(at, wait)| wait.saturating_sub(at.elapsed()))).min()
        }

        /// The notes [`Locks::sync`] made since the last call.
        pub fn take_notes(&mut self) -> Vec<String> {
            std::mem::take(&mut self.notes)
        }

        /// The app is closing: release every lock that is this app's.
        pub fn release_all(&mut self, instance: &str) {
            for p in self.held.drain().map(|(p, _)| p).chain(self.failed.drain().map(|(p, _)| p)) {
                release(Path::new(&p), instance);
            }
            self.others.clear();
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        /// Of two apps claiming a drawing that has no lock, only the first gets it: the second
        /// finds it taken and leaves it. A stale lock is taken over.
        #[test]
        fn only_one_app_claims_a_free_lock() {
            let dir = std::env::temp_dir().join(format!("cadcraft-claim-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let file = dir.join("Plan.dxf");
            std::fs::write(&file, b"").unwrap();
            assert!(claim(&file, &me("1-a")).unwrap());
            assert!(!claim(&file, &me("2-b")).unwrap(), "a fresh lock stays the first app's");
            assert_eq!(holder(&file).map(|h| h.instance), Some("1-a".to_string()));
            assert!(claim(&file, &me("1-a")).unwrap(), "its own lock is still its own");
            let stale = SystemTime::now() - Duration::from_secs(STALE_SECS + 60);
            std::fs::OpenOptions::new().write(true).open(lock_path(&file)).unwrap().set_modified(stale).unwrap();
            assert!(claim(&file, &me("2-b")).unwrap(), "a stale lock is taken over");
            assert_eq!(holder(&file).map(|h| h.instance), Some("2-b".to_string()));
            let _ = std::fs::remove_dir_all(&dir);
        }

        /// A lock that can't be read may be a running app's: it is left alone, and taking it is an
        /// error, so it is tried again.
        #[test]
        fn a_lock_that_cannot_be_read_is_left_alone() {
            let dir = std::env::temp_dir().join(format!("cadcraft-unread-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let file = dir.join("Plan.dxf");
            let lock = lock_path(&file);
            assert!(claim(&file, &me("1-a")).unwrap());
            // Reading is refused while deleting and renaming aren't.
            #[cfg(windows)]
            let block = {
                use std::os::windows::fs::OpenOptionsExt;
                const FILE_SHARE_DELETE: u32 = 4;
                std::fs::OpenOptions::new().read(true).share_mode(FILE_SHARE_DELETE).open(&lock).unwrap()
            };
            #[cfg(unix)]
            std::fs::set_permissions(&lock, std::os::unix::fs::PermissionsExt::from_mode(0o000)).unwrap();
            // Root reads it all the same.
            if std::fs::read(&lock).is_err() {
                assert!(claim(&file, &me("2-b")).is_err());
                // WHOHAS doesn't say that nobody has the drawing open.
                let asked = Session::new().execute("whohas", &serde_json::json!({ "path": file.to_string_lossy() }));
                assert!(asked.is_err_and(|e| e.to_string().contains("can't be read")));
            }
            #[cfg(windows)]
            drop(block);
            #[cfg(unix)]
            std::fs::set_permissions(&lock, std::os::unix::fs::PermissionsExt::from_mode(0o600)).unwrap();
            assert_eq!(holder(&file).map(|h| h.instance), Some("1-a".to_string()));
            let _ = std::fs::remove_dir_all(&dir);
        }

        /// A held lock that can't be read for a while is still touched, so that it doesn't go stale
        /// while the drawing is open; not when it was last touched long enough ago for another app to
        /// have taken it over.
        #[test]
        fn a_held_lock_that_cannot_be_read_stays_fresh() {
            let dir = std::env::temp_dir().join(format!("cadcraft-unread-held-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let file = dir.join("Plan.dxf");
            let lock = lock_path(&file);
            let path = file.to_string_lossy().to_string();
            let mut s = Session::empty();
            s.open_drawing(cadcraft_doc::Drawing::new_metric(), "Plan", Some(path.clone()));
            let mut locks = Locks::with_heartbeat(Duration::ZERO);
            locks.sync(&s, "1-a");
            assert!(locks.held.contains_key(&path));
            let old = SystemTime::now() - Duration::from_secs(STALE_SECS - 60);
            std::fs::OpenOptions::new().write(true).open(&lock).unwrap().set_modified(old).unwrap();
            // Reading is refused while writing isn't.
            #[cfg(windows)]
            let block = {
                use std::os::windows::fs::OpenOptionsExt;
                const FILE_SHARE_WRITE: u32 = 2;
                std::fs::OpenOptions::new().read(true).share_mode(FILE_SHARE_WRITE).open(&lock).unwrap()
            };
            #[cfg(unix)]
            std::fs::set_permissions(&lock, std::os::unix::fs::PermissionsExt::from_mode(0o200)).unwrap();
            let age = || std::fs::metadata(&lock).unwrap().modified().unwrap().elapsed().unwrap_or_default();
            // Root reads it all the same.
            if std::fs::read(&lock).is_err() {
                // The clock of a computer just started can't go back that far.
                if let Some(long_ago) = Instant::now().checked_sub(Duration::from_secs(STALE_SECS)) {
                    let mut asleep = Locks::with_heartbeat(Duration::ZERO);
                    asleep.held.insert(path.clone(), long_ago);
                    asleep.sync(&s, "1-a");
                    assert!(!asleep.held.contains_key(&path) && age() > Duration::from_secs(60));
                }
                locks.sync(&s, "1-a");
                assert!(locks.held.contains_key(&path) && age() < Duration::from_secs(60));
            }
            #[cfg(windows)]
            drop(block);
            let _ = std::fs::remove_dir_all(&dir);
        }

        /// A held lock that can neither be touched nor written again is not held any more, so it is
        /// tried again soon, not only at the next heartbeat; it is held again once that works.
        #[test]
        fn a_held_lock_that_cannot_be_refreshed_is_tried_again() {
            let dir = std::env::temp_dir().join(format!("cadcraft-unwritten-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let file = dir.join("Plan.dxf");
            let lock = lock_path(&file);
            let path = file.to_string_lossy().to_string();
            let mut s = Session::empty();
            s.open_drawing(cadcraft_doc::Drawing::new_metric(), "Plan", Some(path.clone()));
            let mut locks = Locks::with_heartbeat(Duration::ZERO);
            locks.sync(&s, "1-a");
            assert!(locks.held.contains_key(&path));
            write(&file, &Holder { opened: 1234, ..me("1-a") }).unwrap();
            // Writing, renaming and deleting are refused while reading isn't.
            #[cfg(windows)]
            let block = {
                use std::os::windows::fs::OpenOptionsExt;
                const FILE_SHARE_READ: u32 = 1;
                std::fs::OpenOptions::new().read(true).share_mode(FILE_SHARE_READ).open(&lock).unwrap()
            };
            #[cfg(unix)]
            let allow = |file: u32, folder: u32| {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&lock, PermissionsExt::from_mode(file)).unwrap();
                std::fs::set_permissions(&dir, PermissionsExt::from_mode(folder)).unwrap();
            };
            #[cfg(unix)]
            allow(0o400, 0o500);
            // Root writes it all the same.
            if touch(&file).is_err() {
                locks.sync(&s, "1-a");
                assert!(!locks.held.contains_key(&path) && locks.failed.contains_key(&path));
                assert!(locks.take_notes().is_empty(), "nobody else has it open");
            }
            #[cfg(windows)]
            drop(block);
            #[cfg(unix)]
            allow(0o600, 0o700);
            locks.sync(&s, "1-a");
            assert!(locks.held.contains_key(&path) && locks.failed.is_empty());
            assert_eq!(holder(&file).map(|h| h.opened), Some(1234), "the drawing has been open since then");
            let _ = std::fs::remove_dir_all(&dir);
        }

        /// A lock that is just being made is not taken for a file that isn't one, which could be
        /// replaced: whoever reads it finds all of it or can't read it.
        #[test]
        fn a_lock_is_never_seen_half_written() {
            let dir = std::env::temp_dir().join(format!("cadcraft-whole-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let file = dir.join("Plan.dxf");
            // Without hard links a lock can only be made in place outside Windows, where others can
            // read it before it is whole.
            let (probe, linked) = (dir.join("probe"), dir.join("linked"));
            std::fs::write(&probe, b"").unwrap();
            if !cfg!(windows) && std::fs::hard_link(&probe, &linked).is_err() {
                let _ = std::fs::remove_dir_all(&dir);
                return;
            }
            let done = std::sync::atomic::AtomicBool::new(false);
            std::thread::scope(|threads| {
                threads.spawn(|| {
                    for _ in 0..2000 {
                        let _ = create(&file, &me("1-a"));
                        let _ = std::fs::remove_file(lock_path(&file));
                    }
                    done.store(true, std::sync::atomic::Ordering::Relaxed);
                });
                while !done.load(std::sync::atomic::Ordering::Relaxed) {
                    if let Ok(seen) = read(&lock_path(&file)) {
                        assert_eq!(seen.map(|h| h.instance), Some("1-a".to_string()));
                    }
                }
            });
            let _ = std::fs::remove_dir_all(&dir);
        }

        /// An app that takes the lock first may still be writing it, and can't be named yet: the user
        /// is told as soon as it can be.
        #[test]
        fn an_app_that_took_the_lock_first_is_named_once_it_can_be() {
            let dir = std::env::temp_dir().join(format!("cadcraft-first-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let file = dir.join("Plan.dxf");
            let path = file.to_string_lossy().to_string();
            let mut s = Session::empty();
            s.open_drawing(cadcraft_doc::Drawing::new_metric(), "Plan", Some(path.clone()));
            let mut locks = Locks::with_heartbeat(Duration::ZERO);
            std::fs::write(lock_path(&file), b"").unwrap();
            locks.claimed(path, Ok(false), "2-b");
            assert!(locks.take_notes().is_empty());
            std::fs::write(lock_path(&file), serde_json::to_vec(&me("1-a")).unwrap()).unwrap();
            locks.sync(&s, "2-b");
            assert_eq!(locks.take_notes().len(), 1);
            locks.sync(&s, "2-b");
            assert!(locks.take_notes().is_empty(), "said once");
            let _ = std::fs::remove_dir_all(&dir);
        }

        /// A file larger than any lock is not read as one, not even to see whether it is ours.
        #[test]
        fn a_file_too_large_for_a_lock_is_not_ours() {
            let dir = std::env::temp_dir().join(format!("cadcraft-large-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let file = dir.join("Plan.dxf");
            let mut bytes = serde_json::to_vec(&me("1-a")).unwrap();
            std::fs::write(lock_path(&file), &bytes).unwrap();
            assert!(owned(&file, "1-a").unwrap());
            bytes.resize(MAX_LOCK_BYTES as usize + 1, b' ');
            std::fs::write(lock_path(&file), &bytes).unwrap();
            assert!(!owned(&file, "1-a").unwrap());
            assert!(holder(&file).is_none());
            let _ = std::fs::remove_dir_all(&dir);
        }

        /// A symlink planted at the staging name must not be written through.
        #[cfg(unix)]
        #[test]
        fn staging_does_not_follow_a_planted_symlink() {
            let dir = std::env::temp_dir().join(format!("cadcraft-stage-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let file = dir.join("Plan.dxf");
            std::fs::write(&file, b"").unwrap();
            let victim = dir.join("victim.txt");
            std::fs::write(&victim, b"keep me").unwrap();
            let lock = lock_path(&file);
            let planted = lock.with_file_name(format!("{}.{}.tmp", lock.file_name().unwrap().to_string_lossy(), std::process::id()));
            std::os::unix::fs::symlink(&victim, &planted).unwrap();
            let tmp = stage(&file, &me("1-a")).unwrap();
            assert_eq!(std::fs::read(&victim).unwrap(), b"keep me");
            assert!(!std::fs::symlink_metadata(&tmp).unwrap().file_type().is_symlink());
            assert!(std::fs::read(&tmp).unwrap().starts_with(b"{"));
            let _ = std::fs::remove_dir_all(&dir);
        }
    }
}
