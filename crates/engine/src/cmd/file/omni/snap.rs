//! OMNI-SNAP, and the version a save leaves behind.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Mutex, OnceLock};

use serde_json::{Value, json};

use crate::cmd::{bad, str_param};
use crate::{Accept, EngineError, Input, Interactive, Prompt, Result, Session, Step};

use super::super::{SaveAs, drawing_to_save, store, write_bytes};
use super::HISTORY_DIR;
use super::disk::{drawing_file, folder_of, gzip, history_dir, read_snap, size, snapshots};
use super::name::{COMPRESSED_EXT, DRAWING_EXTS, SAVE_DESCRIPTION, ext_of, slug, user, user_part_of};
use super::time::{iso, now, stamp};

/// OMNI-SNAP: write a snapshot of the drawing as it is now.
pub(super) fn run_snap(s: &mut Session, p: &Value) -> Result<Value> {
    // Saves queue their versions on a background writer: wait for what is queued so the
    // listing below (and the snapshot's place in it) is complete.
    echo_notes(s);
    let file = drawing_file(s, "omni-snap", p)?;
    let dir = history_dir(&folder_of(&file));
    std::fs::create_dir_all(&dir).map_err(|e| bad("omni-snap", format!("{}: {e}", dir.display())))?;
    let (stamp, secs, ms) = now();
    let word = |t: Option<&str>, default: &str| {
        let s = slug(t.unwrap_or(default), "-");
        if s.is_empty() { default.to_string() } else { s }
    };
    let description = word(str_param(p, "description"), "snapshot");
    let me = user_part_of(&user());
    let drawing = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    // The stamp's milliseconds keep two snapshots taken in the same second apart.
    let name = format!("{stamp}_{ms:03}_{me}_{description}_{drawing}");
    let name = format!("{name}.{COMPRESSED_EXT}");
    let target = dir.join(&name);
    let target = target.to_string_lossy().into_owned();
    // The snapshot is the drawing as it is now, unsaved changes included: it goes through the
    // same writer a save uses, never through a copy of the file on disk (which would be older).
    let plain = dir.join(name.strip_suffix(&format!(".{COMPRESSED_EXT}")).unwrap_or(&name));
    let d = drawing_to_save(s)?;
    let (bytes, _notes) = write_bytes(&d, "omni-snap", &plain.to_string_lossy(), &SaveAs::default())?;
    let packed = gzip("omni-snap", &bytes)?;
    store(&target, &packed)?;
    let (list, _) = snapshots(&dir, &drawing);
    s.echo(format!("[OMNI] Snapshot saved: {name} ({} in {HISTORY_DIR}).", list.len()));
    Ok(json!({
        "file": name,
        "path": target,
        "folder": dir.to_string_lossy(),
        "bytes": packed.len(),
        "size": bytes.len(),
        "compressed": true,
        "time": iso(secs, ms),
        "user": me,
        "description": description,
        "snapshots": list.len(),
    }))
}

// ---------------------------------------------------------------- the version a save leaves

/// The background writer that turns a changed save's bytes into a version file.
///
/// Compressing and writing the version used to happen on the save path, so a save waited for
/// gzip and for the history folder's disk before it returned. A save now hands its bytes to one
/// writer thread and returns at once; the writer takes the jobs one at a time, in the order the
/// saves happened, so two saves of one drawing never overtake each other. Everything that reads a
/// drawing's history first waits for what is queued ([`flush`]), so a version the save queued is
/// always listed, compared and restorable — and the history still fails nothing: a version that
/// cannot be written becomes a line on the command line, never a failed save.
struct Writer {
    jobs: Sender<Job>,
}

enum Job {
    /// Write this save's bytes as a version of `file`'s drawing.
    Save { file: PathBuf, bytes: Vec<u8> },
    /// Answer once everything queued before this point is done (the queue's flush barrier).
    Flush(Sender<()>),
}

/// Versions queued and not written yet: lets a flush with nothing pending return at once.
static PENDING: AtomicUsize = AtomicUsize::new(0);
/// What the background writes have to say on the command line (a version saved, or why one was
/// not), until the next explicit history command shows it.
static NOTES: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn note(msg: String) {
    if let Ok(mut notes) = NOTES.lock() {
        notes.push(msg);
    } else {
        log::warn!("{msg}");
    }
}

fn writer() -> &'static Writer {
    static WRITER: OnceLock<Writer> = OnceLock::new();
    WRITER.get_or_init(|| {
        let (jobs, queue) = mpsc::channel::<Job>();
        let spawned = std::thread::Builder::new().name("omni-history".into()).spawn(move || {
            // The moment the last version of this queue was stamped at: two saves written back to
            // back stay distinct and in save order even when they land in one millisecond.
            let mut last: (i64, u32) = (0, 0);
            for job in queue {
                match job {
                    Job::Save { file, bytes } => {
                        match write_version(&file, &bytes, &mut last) {
                            Ok(Some((name, was, now))) => note(format!("[OMNI] Version saved: {name} ({} → {}).", size(was), size(now))),
                            Ok(None) => {}
                            Err(msg) => note(format!("[OMNI] The save left no version: {msg}")),
                        }
                        PENDING.fetch_sub(1, Ordering::SeqCst);
                    }
                    Job::Flush(ack) => {
                        let _ = ack.send(());
                    }
                }
            }
        });
        if let Err(e) = spawned {
            note(format!("[OMNI] The drawing history writer could not start: {e}"));
        }
        Writer { jobs }
    })
}

/// Queue the version a changed save leaves behind. Returns at once: no compression and no history
/// I/O happens here, only handing the bytes to the writer thread.
///
/// The caller has already written the drawing's own file; nothing here may fail that save.
pub fn after_save(_s: &mut Session, path: &str, bytes: &[u8]) -> Option<Value> {
    let file = Path::new(path);
    if !DRAWING_EXTS.contains(&ext_of(file).as_str()) {
        return None;
    }
    PENDING.fetch_add(1, Ordering::SeqCst);
    if writer().jobs.send(Job::Save { file: file.to_path_buf(), bytes: bytes.to_vec() }).is_err() {
        PENDING.fetch_sub(1, Ordering::SeqCst);
        note("[OMNI] The save left no version: the drawing history writer is not running".to_string());
    }
    None
}

/// Wait until every version queued so far is written. A flush with nothing pending is one atomic
/// load; otherwise a barrier goes through the same queue, so it is answered only after the writes
/// before it have finished, in order.
pub(super) fn flush() {
    if PENDING.load(Ordering::SeqCst) == 0 {
        return;
    }
    let (ack, done) = mpsc::channel();
    if writer().jobs.send(Job::Flush(ack)).is_ok() {
        let _ = done.recv();
    }
}

/// Wait for the queue, then show what the background writes have reported since the last look.
/// The palette's `omni-versions` only flushes (it never echoes); the explicit commands call this
/// first so the line about the last save's version is not lost.
pub(super) fn echo_notes(s: &mut Session) {
    flush();
    let notes = NOTES.lock().map(|mut n| std::mem::take(&mut *n)).unwrap_or_default();
    notes.into_iter().for_each(|m| s.echo(m));
}

/// The stamp for a version written now, moved one millisecond past `last` when two versions of
/// the same drawing would be stamped in one millisecond — the queue writes saves back to back,
/// and the name's milliseconds are what keeps them apart and ordered.
fn next_time(last: &mut (i64, u32)) -> (String, i64, u32) {
    let (_, secs, ms) = now();
    let (secs, ms) = if (secs, ms) <= *last {
        let total = last.0 * 1000 + i64::from(last.1) + 1;
        (total / 1000, (total % 1000) as u32)
    } else {
        (secs, ms)
    };
    *last = (secs, ms);
    (stamp(secs), secs, ms)
}

/// The version file a save writes — the writer thread's half of [`after_save`]: the drawing's
/// bytes are gzipped and stored under its own history in `_OMNI_HISTORY`, unless they repeat the
/// newest version of that drawing. Returns the file name and the unpacked/packed sizes, or `None`
/// when there was nothing new to store.
fn write_version(file: &Path, bytes: &[u8], last: &mut (i64, u32)) -> std::result::Result<Option<(String, u64, u64)>, String> {
    let dir = history_dir(&folder_of(file));
    let drawing = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let (list, _) = snapshots(&dir, &drawing);
    let packed = gzip("omni-snap", bytes).map_err(|e| e.to_string())?;
    // An edit and its undo, or a restore of the newest version, come back to what the history
    // already holds: that is not a change the user made since the last save, so it leaves no
    // version behind. A compressed version is compared as it is stored (gzip is deterministic),
    // a plain one left by an older build as it is.
    if let Some(newest) = list.first() {
        let same = if newest.compressed {
            newest.bytes as usize == packed.len() && std::fs::read(&newest.path).is_ok_and(|b| b == packed)
        } else {
            read_snap(newest, "omni-snap").is_ok_and(|b| b == bytes)
        };
        if same {
            return Ok(None);
        }
    }
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let (stamp, _secs, ms) = next_time(last);
    let name = format!("{stamp}_{ms:03}_{}_{}_{}.{COMPRESSED_EXT}", user_part_of(&user()), SAVE_DESCRIPTION, drawing);
    let target = dir.join(&name);
    store(&target.to_string_lossy(), &packed).map_err(|e| e.to_string())?;
    Ok(Some((name, bytes.len() as u64, packed.len() as u64)))
}

/// OMNI-SNAP typed at the command line: the description, then the snapshot.
pub(super) struct SnapM;

impl Interactive for SnapM {
    fn name(&self) -> &'static str {
        "OMNI-SNAP"
    }
    fn prompt(&self, _s: &Session) -> Prompt {
        Prompt::new("Enter a description for this snapshot", Accept::TEXT).default("snapshot")
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        let description = match &i {
            Input::Text(t) => t.trim().to_string(),
            Input::Enter => "snapshot".to_string(),
            Input::Cancel => return Ok(Step::Cancel),
            _ => return Ok(Step::Continue),
        };
        match run_snap(s, &json!({ "description": description })) {
            Ok(_) => Ok(Step::Done),
            Err(EngineError::BadParams { msg, .. }) => {
                s.echo(msg);
                Ok(Step::Done)
            }
            Err(e) => Err(e),
        }
    }
}
