//! Saving a large drawing without freezing the window (#1078). Writing out a large floor plan takes
//! seconds, and needs nothing but the drawing as it was when the save started: a worker thread
//! writes that copy while the user goes on, and [`Session::take_finished_save`] marks the drawing
//! saved once the file is in place. What was edited meanwhile stays unsaved.
//!
//! Only a host that keeps coming back for the result asks for it ([`Session::save_behind`]), and
//! only for a user's own save. Every other save (scripts, LISP, the control channel, the CLI)
//! returns when the file is written, as before. One file is written at a time: a command that needs
//! the file, or the drawing's saved state, first waits for the one under way
//! ([`Session::finish_save`]).

// No save starts one on the web.
#![cfg_attr(target_arch = "wasm32", allow(dead_code))]

use std::collections::{BTreeMap, VecDeque};
use std::sync::Arc;

use cadcraft_doc::Drawing;
use craft_dxf::Version;
use serde_json::Value;

use super::{
    SaveAs, bad, describe, drops_unknown, mark_saved, report_dwg_notes, report_fonts, report_lost, report_new_folder, report_not_saved, report_notes,
    saved,
};
use crate::disk_stamp::DiskStamp;
use crate::{Result, Session};

/// The objects from which a drawing is written on a worker thread. A smaller one is written
/// before the next frame is due, and gains nothing from it.
pub const BEHIND_FROM: usize = 5_000;

/// Commands that read or write drawing files, or drop a drawing: they wait for the save under way,
/// so each finds what it would have found when saving was one step; at their prompts too. (INSERT, MINSERT, NEW, REFCLOSE
/// and the prompts of LAYOUT wait only once they come to a file: most insert a block the drawing
/// has, start a blank drawing, or need no file.)
const WAITS: [&str; 21] = [
    "qsave",
    "saveas",
    "close",
    "closeall",
    "open",
    "recover",
    "attach",
    "xattach",
    "xref",
    "-xref",
    "xopen",
    "refedit",
    "wblock",
    "-wblock",
    "export",
    "blocklibrary",
    "blocklibimport",
    "compare",
    "script",
    "import",
    "layout.template",
];

/// The save written while the user goes on.
#[derive(Default)]
pub(crate) struct Behind {
    /// The host takes the result later: a save run now may go to a worker.
    allowed: bool,
    under_way: Option<UnderWay>,
    /// What those that are over came to, in their order, until the host takes them: a command can
    /// wait for one and the next start before the host comes back.
    done: VecDeque<Finished>,
}

/// A save that has finished.
pub struct Finished {
    /// The drawing ([`crate::DocState::uid`]); it may have been closed since.
    pub uid: u64,
    pub path: String,
    /// The save's result, as the command would have returned it.
    pub result: Result<Value>,
}

/// A save being written.
struct UnderWay {
    uid: u64,
    path: String,
    cmd: &'static str,
    opts: SaveAs,
    /// The open drawing as it was when the save started: what counts as saved afterwards.
    from: Arc<Drawing>,
    folder: Option<String>,
    version: Version,
    worker: Option<std::thread::JoinHandle<Result<Written>>>,
}

impl Drop for UnderWay {
    /// A file being written is finished also when the session goes.
    fn drop(&mut self) {
        if let Some(w) = self.worker.take() {
            let _ = w.join();
        }
    }
}

/// What the worker found out while writing.
struct Written {
    bytes: usize,
    stamp: DiskStamp,
    notes: Vec<String>,
    lost: BTreeMap<String, usize>,
    dwg_notes: Vec<String>,
}

/// Whether `d` has at least [`BEHIND_FROM`] objects.
fn is_large(d: &Drawing) -> bool {
    let mut left = BEHIND_FROM;
    let sizes = [d.model.len()].into_iter().chain(d.layouts.iter().map(|l| l.entities.len())).chain(d.blocks.values().map(|b| b.entities.len()));
    for n in sizes {
        if n >= left {
            return true;
        }
        left -= n;
    }
    false
}

impl Session {
    /// Run the save `id` for a user, letting it write a large drawing on a worker thread. The save
    /// then returns at once with `saving: true`, and the host asks
    /// [`Session::take_finished_save`] for the outcome.
    pub fn save_behind(&mut self, id: &str, params: &Value) -> Result<Value> {
        self.behind.allowed = true;
        let r = self.execute(id, params);
        self.behind.allowed = false;
        r
    }

    /// The drawing being written on a worker thread and its file.
    pub fn saving(&self) -> Option<(u64, &str)> {
        self.behind.under_way.as_ref().map(|u| (u.uid, u.path.as_str()))
    }

    /// Whether the save under way, if it is of the active drawing, has all its changes.
    pub fn saving_has_all(&self) -> bool {
        self.behind.under_way.as_ref().is_some_and(|u| self.try_state().is_some_and(|st| st.uid == u.uid && Arc::ptr_eq(st.drawing(), &u.from)))
    }

    /// What a save on a worker thread came to, once it is over. Marks the drawing saved. More than
    /// one can be over: the host asks until there is none.
    pub fn take_finished_save(&mut self) -> Option<Finished> {
        if self.behind.under_way.as_ref().is_some_and(|u| u.worker.as_ref().is_none_or(|w| w.is_finished())) {
            self.finish_save();
        }
        self.behind.done.pop_front()
    }

    /// Wait for the save under way, if any, and take it in.
    pub fn finish_save(&mut self) {
        let Some(mut u) = self.behind.under_way.take() else { return };
        let stopped = || Err(bad(u.cmd, format!("{}: writing the file stopped unexpectedly", u.path)));
        let written = u.worker.take().map_or_else(stopped, |w| w.join().unwrap_or_else(|_| stopped()));
        let result = written.map(|w| self.take_in(&u, w));
        if let Err(e) = &result {
            self.echo(e.to_string());
        }
        self.behind.done.push_back(Finished { uid: u.uid, path: u.path.clone(), result });
    }

    /// Mark the drawing saved and report what the save came to, as [`save_reporting`] does.
    fn take_in(&mut self, u: &UnderWay, w: Written) -> Value {
        if let Some(st) = self.docs.iter_mut().find(|d| d.uid == u.uid) {
            mark_saved(st, &u.path, u.from.clone(), w.stamp);
            st.binary_dxf = u.opts.binary;
        }
        let mut r = saved(&u.path, w.bytes);
        report_notes(self, &mut r, w.notes);
        if u.cmd == "saveas" {
            describe(&mut r, u.version, &u.opts);
        }
        report_new_folder(self, &mut r, u.folder.clone());
        if drops_unknown(&u.path) {
            report_not_saved(self, &mut r, &w.lost);
            report_dwg_notes(self, &mut r, w.dwg_notes);
        } else {
            report_lost(self, &mut r, "drawing.dxf", u.version, &w.lost);
        }
        report_fonts(self, &mut r, u.uid, &u.from);
        r
    }
}

/// Before the command `id` runs: wait for the save under way where the command needs it done.
pub(crate) fn before_command(s: &mut Session, id: &str) {
    if s.behind.under_way.is_some() && WAITS.contains(&id) {
        s.finish_save();
    }
}

/// Start writing the active drawing to `path` on a worker thread, everything a save checks and
/// updates first being done. `None`: this save is written here and now (nobody will ask for the
/// result, the drawing is small, there is no thread to be had, or the save also changes the
/// drawing's version, which can't wait: a command running meanwhile would take it back).
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn start(s: &mut Session, cmd: &'static str, path: &str, opts: &SaveAs, overwrite: bool) -> Result<Option<Value>> {
    let st = s.state()?;
    let version_stays = opts.version.is_none_or(|v| super::acadver(st.drawing()) == Some(v));
    if !s.behind.allowed || !super::is_drawing_file(path) || !is_large(st.drawing()) || !version_stays {
        return Ok(None);
    }
    super::prepare(s, cmd, path, overwrite)?;
    let (uid, from) = (s.state()?.uid, s.state()?.drawing().clone());
    let version = opts.version.unwrap_or_else(|| super::drawing_version(s, path));
    // The file is compared again once the new one is ready to replace it.
    let expected = if overwrite { None } else { super::own_stamp(s, path) };
    let job = Job { cmd, path: path.to_string(), opts: *opts, from: from.clone(), write: super::drawing_to_save(s)?, version, expected };
    let folder = super::new_folder(path);
    let roots = crate::file_access::current();
    let worker = std::thread::Builder::new().name("cadcraft-save".into()).spawn(move || crate::file_access::confine(roots.as_ref(), || job.write()));
    let Ok(worker) = worker else { return Ok(None) };
    // A BEgin group still open when the drawing is saved ends there.
    s.state_mut()?.end_undo_group();
    s.behind.under_way = Some(UnderWay { uid, path: path.to_string(), cmd, opts: *opts, from, folder, version, worker: Some(worker) });
    Ok(Some(serde_json::json!({ "path": path, "saving": true })))
}

/// The web build has no threads: every save is written here and now.
#[cfg(target_arch = "wasm32")]
pub(super) fn start(_: &mut Session, _: &'static str, _: &str, _: &SaveAs, _: bool) -> Result<Option<Value>> {
    Ok(None)
}

/// What the worker needs to write the file.
#[cfg(not(target_arch = "wasm32"))]
struct Job {
    cmd: &'static str,
    path: String,
    opts: SaveAs,
    from: Arc<Drawing>,
    /// `from` with the view it is saved at ([`super::drawing_to_save`]).
    write: Arc<Drawing>,
    version: Version,
    /// What the drawing's own file still has to hold when it is replaced.
    expected: Option<DiskStamp>,
}

#[cfg(not(target_arch = "wasm32"))]
impl Job {
    fn write(self) -> Result<Written> {
        let (bytes, notes) = super::write_bytes(&self.write, self.cmd, &self.path, &self.opts)?;
        let (lost, dwg_notes) = if drops_unknown(&self.path) {
            (super::not_saved_as(&self.from, self.version), super::dwg_notes(&self.from, self.version))
        } else {
            (super::dxf_lost(&self.from, self.version), Vec::new())
        };
        if let Some(stamp) = self.expected {
            let found = crate::disk_stamp::compare(std::path::Path::new(&self.path), stamp, super::MAX_DRAWING_BYTES);
            super::unchanged(self.cmd, &self.path, found)?;
        }
        super::store(&self.path, &bytes)?;
        Ok(Written { bytes: bytes.len(), stamp: DiskStamp::of(&bytes), notes, lost, dwg_notes })
    }
}
