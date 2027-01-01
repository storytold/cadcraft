//! Drawing locks: who has a drawing open (WHOHAS), for drawings shared on a network folder (#540).
//!
//! While a drawing opened from a file is open, the app keeps a small lock file beside its resolved target,
//! `.<file name>.cadcraft-lock`, holding who opened it (user, computer, app instance, when).
//! When a drawing was opened through a symbolic link, a copy is kept beside that spelling too,
//! where an older window opening the link looks.
//! The file's modification time is its heartbeat: the app touches it every [`HEARTBEAT_SECS`],
//! and a lock not touched for [`STALE_SECS`] belongs to an app that is no longer running (a crash
//! leaves it behind, and it is then ignored and taken over).
//!
//! Opening a locked drawing warns and leaves the other instance's lock alone. A person at the
//! window can save with a warning. Automated saves require explicit permission to overwrite.
//! Only locks owned by this app instance are deleted. The lock file uses CADCraft's JSON format.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// How often a held lock is touched, in seconds.
pub const HEARTBEAT_SECS: u64 = 60;
/// A lock not touched for this long is stale, in seconds.
pub const STALE_SECS: u64 = 5 * 60;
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
    use std::collections::HashMap;
    use std::time::{Duration, Instant, SystemTime};

    use super::{HEARTBEAT_SECS, Holder, MAX_LOCK_BYTES, Path, PathBuf, STALE_SECS, lock_path, lockable};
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

    /// Choose the same drawing for a file and its symlinks. Never resolve a held path again
    /// to touch or release it, since the link can change while the drawing is open.
    pub(crate) fn target(drawing: &Path) -> PathBuf {
        checked_target(drawing).unwrap_or_else(|_| drawing.to_owned())
    }

    /// A dangling link cannot be canonicalized, but Save As can re-create its
    /// destination. Check the same path the writer uses for a surviving lock.
    fn checked_target(drawing: &Path) -> std::io::Result<PathBuf> {
        if let Ok(found) = std::fs::canonicalize(drawing) {
            return Ok(found);
        }
        Ok(crate::atomic_write::resolve_symlink(drawing)?.unwrap_or_else(|| drawing.to_owned()))
    }

    /// The fresh lock on the drawing, including locks an older window wrote beside an alias.
    pub fn holder(drawing: &Path) -> Option<Holder> {
        holder_seen_by(drawing, None).ok().flatten()
    }

    /// Another window's lock takes precedence over ours if both spellings have locks.
    pub(crate) fn holder_seen_by(drawing: &Path, own: Option<&str>) -> std::io::Result<Option<Holder>> {
        crate::file_access::check_read(drawing).map_err(std::io::Error::other)?;
        holder_for(&checked_target(drawing)?, [drawing], own)
    }

    fn holder_for<'a>(resolved: &'a Path, aliases: impl IntoIterator<Item = &'a Path>, own: Option<&str>) -> std::io::Result<Option<Holder>> {
        let paths = std::iter::once(resolved).chain(aliases.into_iter().filter(|p| *p != resolved));
        let mut result = Ok(None);
        for path in paths {
            match read_holder(path) {
                Ok(Some(h)) if Some(h.instance.as_str()) != own => return Ok(Some(h)),
                Ok(Some(h)) if result.is_ok() => result = Ok(Some(h)),
                Err(e) => result = Err(e),
                _ => {}
            }
        }
        result
    }

    fn holder_at(drawing: &Path) -> Option<Holder> {
        read_holder(drawing).ok().flatten()
    }

    /// Authorize the sidecar separately, as it can be a link. Report an unreadable
    /// lock separately so a caller can require explicit overwrite permission.
    fn read_holder(drawing: &Path) -> std::io::Result<Option<Holder>> {
        let lock = lock_path(drawing);
        crate::file_access::check_read(&lock).map_err(std::io::Error::other)?;
        let meta = match std::fs::metadata(&lock) {
            // A parent that is a file cannot contain a lock. Let Save As report
            // that the destination folder could not be created.
            Err(e) if matches!(e.kind(), std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory) => return Ok(None),
            other => other?,
        };
        // A time in the future (clock changes, another computer's clock) counts as fresh.
        let age = SystemTime::now().duration_since(meta.modified()?).unwrap_or_default();
        if age >= Duration::from_secs(STALE_SECS) {
            return Ok(None);
        }
        // A fresh file can still be in the middle of publication. Neither a reader
        // nor another window's lock maintenance can treat it as a free drawing.
        if !meta.is_file() || meta.len() > MAX_LOCK_BYTES {
            return Err(std::io::ErrorKind::InvalidData.into());
        }
        read_record(&std::fs::File::open(lock)?).map(Some)
    }

    fn read_record(file: &std::fs::File) -> std::io::Result<Holder> {
        use std::io::Read;
        let mut bytes = Vec::new();
        file.take(MAX_LOCK_BYTES + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > MAX_LOCK_BYTES {
            return Err(std::io::ErrorKind::InvalidData.into());
        }
        serde_json::from_slice(&bytes).map_err(|_| std::io::ErrorKind::InvalidData.into())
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
    /// over at once only the last one keeps it.
    fn claim(drawing: &Path, h: &Holder) -> std::io::Result<bool> {
        let lock = lock_path(drawing);
        if lock.exists() {
            // Taken meanwhile by another app (its lock is fresh again): leave it.
            if read_holder(drawing)?.is_some_and(|o| o.instance != h.instance) {
                return Ok(false);
            }
            write(drawing, h)?;
        } else {
            let tmp = stage(drawing, h)?;
            // A hard link appears with the whole lock written, or fails when the lock exists.
            let linked = std::fs::hard_link(&tmp, &lock);
            let _ = std::fs::remove_file(&tmp);
            match linked {
                Ok(()) => return Ok(true),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => return Ok(false),
                // No hard links on this file system: create it only if it isn't there.
                Err(_) => {
                    use std::io::Write;
                    match std::fs::OpenOptions::new().write(true).create_new(true).open(&lock) {
                        Ok(mut f) => f.write_all(&serde_json::to_vec(h).unwrap_or_default())?,
                        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => return Ok(false),
                        Err(e) => return Err(e),
                    }
                }
            }
        }
        Ok(read_record(&std::fs::File::open(lock)?)?.instance == h.instance)
    }

    /// Verify ownership and touch the same open file. If another window replaces it
    /// in between, its new lock is left alone. Never renew an undecodable record.
    fn touch(drawing: &Path, instance: &str) -> bool {
        let lock = lock_path(drawing);
        if crate::file_access::check_write(&lock).is_err() || !std::fs::symlink_metadata(&lock).is_ok_and(|m| m.is_file()) {
            return false;
        }
        let Ok(file) = std::fs::OpenOptions::new().read(true).write(true).open(lock) else { return false };
        read_record(&file).is_ok_and(|h| h.instance == instance) && file.set_modified(SystemTime::now()).is_ok()
    }

    /// Delete the lock on `drawing` if it is still `instance`'s.
    fn release(drawing: &Path, instance: &str) {
        let lock = lock_path(drawing);
        let ours = std::fs::File::open(&lock).and_then(|file| read_record(&file)).is_ok_and(|h| h.instance == instance);
        if ours {
            let _ = std::fs::remove_file(lock);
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

    /// Whether an older window opening `spelling` would look for its lock somewhere other than
    /// beside `resolved`: a link in another folder or under another name.
    fn has_own_sidecar(resolved: &Path, spelling: &Path) -> bool {
        let folder = |p: &Path| std::fs::canonicalize(p.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."))).ok();
        let here = folder(spelling);
        here.is_some() && !same_lock_file(resolved, spelling) && (spelling.file_name() != resolved.file_name() || here != folder(resolved))
    }

    /// Whether the lock files of `a` and `b` are one file, as when the names differ only in
    /// letter case on a file system that ignores case. Such a copy would be the main lock itself.
    fn same_lock_file(a: &Path, b: &Path) -> bool {
        match (std::fs::canonicalize(lock_path(a)), std::fs::canonicalize(lock_path(b))) {
            (Ok(x), Ok(y)) => x == y,
            _ => false,
        }
    }

    /// What this window keeps beside one spelling of a drawing's path.
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Mirror {
        /// Our lock is there, for an older window that opens the same spelling.
        Ours,
        /// Someone else's lock, or an error: retried at the next heartbeat.
        Declined,
        /// The spelling shares the resolved drawing's lock file, or is a drawing of its own.
        Unneeded,
    }

    struct Held {
        /// After a failed heartbeat only `pending` schedules a retry. Keep the path
        /// so closing the drawing can still release the lock if it is ours.
        touched: Option<Instant>,
        /// A closed tab can leave a lock to release after confinement ends.
        /// Keep ownership for cleanup without renewing it.
        open: bool,
        /// Other spellings of the drawing's path open here. An older window looks for a lock
        /// beside the spelling it opened, so a copy is kept there as well.
        mirrors: HashMap<PathBuf, Mirror>,
        /// When the copies were last renewed or retried.
        mirrors_at: Instant,
    }

    impl Held {
        fn new() -> Self {
            Held { touched: Some(Instant::now()), open: true, mirrors: HashMap::new(), mirrors_at: Instant::now() }
        }

        /// Bring the copies beside `spellings` in line with the tabs open: add one for a new
        /// spelling, renew them every `beat`, retry a declined one, drop one no tab needs.
        /// Only while the lock at `resolved` is ours, and only inside a confined routine's folders.
        fn sync_mirrors(
            &mut self,
            resolved: &Path,
            spellings: &[&str],
            open: &HashMap<&Path, Vec<&str>>,
            instance: &str,
            confined: bool,
            beat: Duration,
        ) {
            if self.touched.is_none() {
                return;
            }
            let writable = |spelling: &Path| !confined || crate::file_access::check_write(lock_path(spelling)).is_ok();
            self.mirrors.retain(|m, state| {
                if spellings.iter().any(|s| Path::new(s) == m.as_path()) || !writable(m) {
                    return true;
                }
                // A spelling that is a drawing of its own has its lock kept by that drawing.
                if *state == Mirror::Ours && !open.contains_key(m.as_path()) && !same_lock_file(resolved, m) {
                    release(m, instance);
                }
                false
            });
            let due = self.mirrors_at.elapsed() >= beat;
            for spelling in spellings.iter().map(Path::new) {
                let state = self.mirrors.get(spelling).copied();
                if state == Some(Mirror::Unneeded) {
                    continue;
                }
                if spelling == resolved || open.contains_key(spelling) {
                    self.mirrors.insert(spelling.to_owned(), Mirror::Unneeded);
                    continue;
                }
                if (state.is_some() && !due) || !writable(spelling) {
                    continue;
                }
                let next = if state.is_none() && !has_own_sidecar(resolved, spelling) {
                    Mirror::Unneeded
                } else if (state == Some(Mirror::Ours) && touch(spelling, instance)) || claim(spelling, &me(instance)).unwrap_or(false) {
                    Mirror::Ours
                } else {
                    Mirror::Declined
                };
                self.mirrors.insert(spelling.to_owned(), next);
            }
            if due {
                self.mirrors_at = Instant::now();
            }
        }

        /// Delete the copies that are ours, except those a drawing of its own keeps.
        fn release_mirrors(&self, instance: &str, confined: bool, open: &HashMap<&Path, Vec<&str>>) {
            for (m, state) in &self.mirrors {
                if *state == Mirror::Ours && !open.contains_key(m.as_path()) && (!confined || crate::file_access::check_write(lock_path(m)).is_ok()) {
                    release(m, instance);
                }
            }
        }
    }

    struct Pending {
        checked: Instant,
        /// A failed lookup must not suppress the warning when the lock becomes readable.
        foreign: bool,
    }

    /// The drawing locks of one running app.
    pub struct Locks {
        /// How often held locks are touched and others' locks looked at again.
        beat: Duration,
        /// Locks this app acquired and must check for cleanup on close.
        held: HashMap<PathBuf, Held>,
        /// Drawings to check again: held elsewhere or temporarily unavailable.
        pending: HashMap<PathBuf, Pending>,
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
            Locks { beat, held: HashMap::new(), pending: HashMap::new(), notes: Vec::new() }
        }

        /// Bring the locks in line with the drawings open in `s`: take the lock of a drawing just
        /// opened from a file (or note who else has it open), touch held locks every
        /// [`HEARTBEAT_SECS`], take over a lock its holder let go stale, and release the locks of
        /// drawings no longer open here (closed, or saved under another name).
        pub fn sync(&mut self, s: &Session, instance: &str) {
            // A frame processing queued agent input can be confined to just one folder.
            // Leave unrelated tabs and their sidecars for a normal window frame.
            let confined = crate::file_access::current().is_some();
            // Check every spelling for older locks, but claim and release once per target.
            let mut open: HashMap<&Path, Vec<&str>> = HashMap::new();
            for doc in &s.docs {
                let Some(p) = doc.path.as_deref().filter(|p| lockable(p)) else { continue };
                if confined && doc.lock_target.get().is_none() && crate::file_access::check_read(p).is_err() {
                    continue;
                }
                let resolved = doc.lock_target.get_or_init(|| target(Path::new(p)));
                open.entry(resolved).or_default().push(p);
            }
            self.held.retain(|p, held| {
                held.open = open.contains_key(p.as_path());
                let keep = held.open || (confined && crate::file_access::check_write(lock_path(p)).is_err());
                if !keep {
                    release(p, instance);
                    held.release_mirrors(instance, confined, &open);
                }
                keep
            });
            self.pending.retain(|p, _| open.contains_key(p.as_path()));
            let beat = self.beat;
            for (&path, aliases) in &open {
                if confined && crate::file_access::check_write(lock_path(path)).is_err() {
                    continue;
                }
                if let Some(held) = self.held.get_mut(path)
                    && let Some(touched) = held.touched
                {
                    if touched.elapsed() < beat {
                        continue;
                    }
                    if touch(path, instance) {
                        held.touched = Some(Instant::now());
                        continue;
                    }
                    // Removed, unreadable or taken over. Only claim again after a
                    // successful lookup: never touch an unidentified record.
                    held.touched = None;
                }
                if self.pending.get(path).is_some_and(|p| p.checked.elapsed() < beat) {
                    continue;
                }
                let Some(&original) = aliases.first() else { continue };
                let foreign = match holder_for(path, aliases.iter().map(Path::new), Some(instance)) {
                    Err(_) => None,
                    Ok(Some(h)) if h.instance != instance => Some(h),
                    _ => match claim(path, &me(instance)) {
                        Ok(true) => {
                            self.pending.remove(path);
                            self.held.insert(path.to_owned(), Held::new());
                            continue;
                        }
                        // Another app may have taken it between lookup and claim.
                        Ok(false) => holder_at(path).filter(|h| h.instance != instance),
                        Err(_) => None,
                    },
                };
                if let Some(h) = &foreign
                    && self.pending.get(path).is_none_or(|p| !p.foreign)
                {
                    self.notes.push(also_open(Path::new(original), original, h));
                }
                self.pending.insert(path.to_owned(), Pending { checked: Instant::now(), foreign: foreign.is_some() });
            }
            // An older window opening one of these spellings looks for the lock beside it.
            for (&path, spellings) in &open {
                if let Some(held) = self.held.get_mut(path)
                    && held.open
                {
                    held.sync_mirrors(path, spellings, &open, instance, confined, beat);
                }
            }
        }

        /// Keep an existing lease alive during a confined routine. Never claim a new lock,
        /// re-create a missing file or touch another owner's lock on behalf of the routine.
        pub(crate) fn refresh_held(&mut self, instance: &str) {
            for (path, held) in &mut self.held {
                if held.open && held.touched.is_some_and(|at| at.elapsed() >= self.beat) && touch(path, instance) {
                    held.touched = Some(Instant::now());
                    for (spelling, state) in &held.mirrors {
                        if *state == Mirror::Ours {
                            touch(spelling, instance);
                        }
                    }
                }
            }
        }

        /// How long until [`Locks::sync`] next has a lock to touch or look at again (the
        /// shortest wait over held locks and others'), so an idle host still wakes up for it;
        /// `None` when no drawing open here has a lock.
        pub fn next_beat(&self) -> Option<Duration> {
            self.held
                .iter()
                .filter(|(_, held)| held.open)
                .filter_map(|(path, held)| held.touched.as_ref().map(|at| (path, at)))
                .chain(self.pending.iter().map(|(path, pending)| (path, &pending.checked)))
                .filter_map(|(path, at)| {
                    let wait = self.beat.saturating_sub(at.elapsed());
                    // A normal frame will retry a denied path. A zero deadline here would
                    // otherwise force every confined frame to request another one.
                    (!wait.is_zero() || crate::file_access::check_write(lock_path(path)).is_ok()).then_some(wait)
                })
                .min()
        }

        /// The notes [`Locks::sync`] made since the last call.
        pub fn take_notes(&mut self) -> Vec<String> {
            std::mem::take(&mut self.notes)
        }

        /// The app is closing: release every lock it holds.
        pub fn release_all(&mut self, instance: &str) {
            for (p, held) in self.held.drain() {
                release(&p, instance);
                for (spelling, state) in &held.mirrors {
                    if *state == Mirror::Ours {
                        release(spelling, instance);
                    }
                }
            }
            self.pending.clear();
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn interrupted_heartbeat(dir: &crate::temp_dir::TempDir) -> (Session, Locks, PathBuf) {
            let share = dir.join("share");
            let offline = dir.join("offline");
            std::fs::create_dir(&share).unwrap();
            let path = dir.file("share/Plan.dxf", b"");
            let lock = lock_path(path.as_ref());
            let mut s = Session::new();
            s.docs[0].path = Some(path);
            let mut locks = Locks::default();
            locks.sync(&s, "ours");
            assert!(lock.exists());

            // Make the heartbeat due while the folder is unavailable, then restore it before the retry.
            locks.held.values_mut().next().unwrap().touched = (Instant::now() - locks.beat).into();
            std::fs::rename(&share, &offline).unwrap();
            locks.sync(&s, "ours");
            std::fs::rename(offline, share).unwrap();
            assert!(locks.next_beat().is_some_and(|delay| !delay.is_zero()));
            (s, locks, lock)
        }

        #[test]
        fn closing_before_the_retry_releases_our_lock() {
            let dir = crate::temp_dir::TempDir::new("close-before-retry");
            let (mut s, mut locks, lock) = interrupted_heartbeat(&dir);
            let old = SystemTime::now() - Duration::from_secs(30);
            std::fs::OpenOptions::new().write(true).open(&lock).unwrap().set_modified(old).unwrap();
            let before = std::fs::metadata(&lock).unwrap().modified().unwrap();
            locks.refresh_held("ours");
            assert_eq!(std::fs::metadata(&lock).unwrap().modified().unwrap(), before);
            s.docs[0].path = None;
            locks.sync(&s, "ours");
            assert!(!lock.exists());
            assert_eq!(locks.next_beat(), None);
        }

        #[test]
        fn shutdown_before_the_retry_releases_our_lock() {
            let dir = crate::temp_dir::TempDir::new("shutdown-before-retry");
            let (_, mut locks, lock) = interrupted_heartbeat(&dir);
            locks.release_all("ours");
            assert!(!lock.exists());
            assert_eq!(locks.next_beat(), None);
        }

        #[test]
        fn a_replacement_lock_is_left_alone_before_the_retry() {
            let dir = crate::temp_dir::TempDir::new("replacement-before-retry");
            let (s, mut locks, lock) = interrupted_heartbeat(&dir);
            let foreign = serde_json::to_vec(&me("foreign")).unwrap();
            std::fs::write(&lock, &foreign).unwrap();
            locks.sync(&s, "ours");
            assert!(locks.take_notes().is_empty(), "the next lookup is not due yet");
            locks.release_all("ours");
            assert_eq!(std::fs::read(&lock).unwrap(), foreign);
        }

        #[test]
        fn an_unavailable_lock_is_retried_without_spinning_or_losing_the_next_notification() {
            let dir = crate::temp_dir::TempDir::new("retry-lock");
            let path = dir.file("Other.dxf", b"");
            let lock = lock_path(path.as_ref());
            let mut s = Session::new();
            s.docs[0].path = Some(path);
            let mut locks = Locks::default();
            let foreign = serde_json::to_vec(&me("foreign")).unwrap();

            std::fs::write(&lock, b"").unwrap();
            locks.sync(&s, "ours");
            assert!(locks.next_beat().is_some_and(|delay| !delay.is_zero()));
            assert!(locks.take_notes().is_empty());
            assert!(std::fs::read(&lock).unwrap().is_empty());

            // Force a retry without sleeping. A failed lookup isn't a confirmed holder.
            locks.beat = Duration::ZERO;
            std::fs::write(&lock, &foreign).unwrap();
            locks.sync(&s, "ours");
            assert_eq!(locks.take_notes().len(), 1);
            locks.sync(&s, "ours");
            assert!(locks.take_notes().is_empty());
            locks.beat = Duration::from_secs(HEARTBEAT_SECS);
            locks.pending.values_mut().next().unwrap().checked -= locks.beat;
            std::fs::write(&lock, b"{").unwrap();
            locks.sync(&s, "ours");
            assert!(locks.next_beat().is_some_and(|delay| !delay.is_zero()));
            assert_eq!(std::fs::read(&lock).unwrap(), b"{");
            locks.release_all("ours");
            assert_eq!(locks.next_beat(), None);
        }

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
