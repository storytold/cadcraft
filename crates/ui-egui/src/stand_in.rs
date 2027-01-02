//! The blank drawing a start with a file opens on while the file is read in the background. Once
//! the file is open the blank has done its job and is closed, unless it was used meanwhile (#2148).

use std::path::{Path, PathBuf};

use cadcraft_engine::View;
use cadcraft_engine::doc::Space;
use serde_json::json;

use crate::CadApp;

/// A stand-in as it was made, to tell later whether anyone used it.
pub(crate) struct StandIn {
    uid: u64,
    view: View,
    commands_started: u64,
    /// Lines entered at the command line.
    entered: usize,
    /// The files it stands in for.
    files: Vec<PathBuf>,
}

impl CadApp {
    /// The active drawing, blank and just made, stands in for the files being read
    /// ([`Self::open_path`]). Nothing is marked when none is being read.
    pub fn mark_stand_in(&mut self) {
        let files = self.opening.paths();
        if files.is_empty() {
            return;
        }
        let commands_started = self.session.commands_started;
        let entered = self.cmd.history.len();
        self.stand_in = self.session.state().ok().map(|st| StandIn { uid: st.uid, view: st.view(), commands_started, entered, files });
        // Startup LISP waits, to load into the drawing that stays.
        self.session.hold_lisp_startup(self.stand_in.as_ref().map(|s| s.uid));
    }

    /// The stand-in's uid, when `opened` is one of its files and nothing has used it: no drawing,
    /// setting, selection or view change in it, no command started, nothing typed, no LISP run, no dialog up.
    pub(crate) fn unused_stand_in(&self, opened: &Path) -> Option<u64> {
        let stand_in = self.stand_in.as_ref().filter(|s| s.files.iter().any(|f| f == opened))?;
        let st = self.session.docs.iter().find(|d| d.uid == stand_in.uid)?;
        let untouched = !st.is_dirty()
            && st.path.is_none()
            && st.block_edit.is_none()
            && st.undo.is_empty()
            && st.redo.is_empty()
            && st.selection.is_empty()
            && st.previous_selection.is_empty()
            && st.space == Space::Model
            && st.mspace.is_none()
            && st.view_history.is_empty()
            && st.view() == stand_in.view;
        let idle = self.session.commands_started == stand_in.commands_started
            && !self.session.lisp_running()
            && !self.session.lisp_ran_in(stand_in.uid)
            && self.layout_template.is_none()
            && self.paste_special.is_none()
            && self.cmd.history.len() == stand_in.entered
            && self.cmd.buffer.is_empty()
            && self.ui.dialog.is_none()
            && self.pending_pick.is_none();
        (untouched && idle).then_some(stand_in.uid)
    }

    /// Close the stand-in `uid`, now that one of its files is open beside it.
    pub(crate) fn close_stand_in(&mut self, uid: u64) {
        let Some(index) = self.session.docs.iter().position(|d| d.uid == uid) else { return };
        self.stand_in = None;
        self.session.hold_lisp_startup(None);
        // As File > Close runs it once any question is answered. `run` reports a failure itself.
        let _ = self.run("close", json!({ "index": index }));
    }

    /// Once none of its files is still being read, the blank drawing is an ordinary one.
    pub(crate) fn forget_stand_in_once_read(&mut self) {
        let reading = self.opening.paths();
        if self.stand_in.as_ref().is_some_and(|s| !s.files.iter().any(|f| reading.contains(f))) {
            self.stand_in = None;
            self.session.hold_lisp_startup(None);
        }
    }
}
