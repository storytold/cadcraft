use super::{Arc, Drawing, Handle, Session, Snapshot, lisp};
use crate::undoctl;

/// What [`Session::checkpoint`] kept of the active drawing: the drawing, its undo and redo steps,
/// UNDO's settings and markers and the selection, and what an edit of it moves along: the waiting
/// command's undo baseline and the running routine's own steps.
pub struct Checkpoint {
    uid: u64,
    doc: Arc<Drawing>,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    undo_ctl: undoctl::UndoCtl,
    selection: Vec<Handle>,
    baseline: Option<Arc<Drawing>>,
    routine: Option<lisp::KeptSteps>,
}

impl Session {
    /// Keep the active drawing as it is, to put back with [`Self::restore_checkpoint`] when what
    /// follows is refused. Putting it back is not an undo: it leaves no redo step behind, and a
    /// command's undo step (which may record nothing, with UNDO Control None) need not be known.
    /// `None` with no drawing.
    pub fn checkpoint(&self) -> Option<Checkpoint> {
        let st = self.state().ok()?;
        Some(Checkpoint {
            uid: st.uid,
            doc: Arc::clone(&st.doc),
            undo: st.undo.clone(),
            redo: st.redo.clone(),
            undo_ctl: st.undo_ctl.clone(),
            selection: st.selection.clone(),
            baseline: self.running.as_ref().filter(|run| run.doc_uid == st.uid).map(|run| Arc::clone(&run.before)),
            routine: self.lisp_keep_steps(),
        })
    }

    /// Put back what [`Self::checkpoint`] kept, exactly as it was. The drawing is shown as
    /// changed, so it is drawn again. A drawing closed meanwhile is left alone.
    pub fn restore_checkpoint(&mut self, kept: Checkpoint) {
        let Some(st) = self.docs.iter_mut().find(|d| d.uid == kept.uid) else { return };
        st.restore_drawing(kept.doc);
        st.undo = kept.undo;
        st.redo = kept.redo;
        st.undo_ctl = kept.undo_ctl;
        st.selection = kept.selection;
        st.revision += 1;
        if let Some(before) = kept.baseline
            && let Some(run) = self.running.as_mut().filter(|run| run.doc_uid == kept.uid)
        {
            run.before = before;
        }
        if let Some(steps) = kept.routine {
            self.lisp_restore_steps(steps);
        }
    }
}
