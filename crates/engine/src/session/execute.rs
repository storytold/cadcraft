use super::{Arc, DocState, Drawing, EngineError, Result, Running, Session, Snapshot, Value, cmd, find_command};

/// An independent edit would create an undo snapshot inside a still-open command's batch.
const FINISH_UNDO_BATCH: &str = "Finish the current command before editing the drawing.";

impl Session {
    fn has_exclusive_undo_batch(&self) -> bool {
        self.running.iter().chain(self.suspended.iter()).any(|run| run.machine.exclusive_undo_batch())
    }

    // ---------------- programmatic execution ----------------

    /// Run a command with JSON parameters (no dialogs). Records undo when the drawing changes.
    ///
    /// The command itself is guarded below, where its own panic can be told apart. This guard is
    /// for everything around it: the passes after a command (constraints, associativity, groups)
    /// are as able to panic as the command, and a panic there restores the drawing the same way.
    pub fn execute(&mut self, id: &str, params: &Value) -> Result<Value> {
        let before = self.state().ok().map(|s| (s.doc.clone(), s.selection.clone(), s.uid));
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.execute_guarded(id, params))) {
            Ok(r) => r,
            Err(p) => {
                if let Some((doc, sel, uid)) = before
                    && let Some(st) = self.docs.iter_mut().find(|d| d.uid == uid)
                {
                    st.restore_drawing(doc);
                    st.selection = sel;
                }
                Err(EngineError::Internal(id.into(), crate::guard::message(&*p)))
            }
        }
    }

    /// Run a command by id, unless the automation roots, its own state or the block editor refuse it.
    fn execute_guarded(&mut self, id: &str, params: &Value) -> Result<Value> {
        let spec = find_command(id).ok_or_else(|| EngineError::UnknownCommand(id.to_string()))?;
        if spec.undoable && self.has_exclusive_undo_batch() {
            return Err(EngineError::Disabled(spec.id.into(), FINISH_UNDO_BATCH.into()));
        }
        if let Some(why) = crate::file_access::commands::refusal(spec.id) {
            return Err(EngineError::Disabled(spec.id.into(), why));
        }
        (spec.enabled)(self).map_err(|m| EngineError::Disabled(spec.id.into(), m))?;
        if let Some(why) = cmd::blocks::bedit::refused_in_editor(self, spec.id) {
            return Err(EngineError::Disabled(spec.id.into(), why));
        }
        let before = self.state().ok().map(|s| (s.doc.clone(), s.selection.clone(), s.uid));
        let editing = self.state().is_ok_and(|s| s.block_edit.is_some());
        let run = spec.run;
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(self, params)));
        let result = match result {
            Ok(r) => r,
            Err(p) => {
                let msg = p
                    .downcast_ref::<&str>()
                    .map(ToString::to_string)
                    .or_else(|| p.downcast_ref::<String>().cloned())
                    .unwrap_or_else(|| "panic".into());
                // Restore the drawing as it was.
                if let Some((doc, sel, uid)) = &before
                    && let Some(st) = self.docs.iter_mut().find(|d| d.uid == *uid)
                {
                    st.restore_drawing(doc.clone());
                    st.selection = sel.clone();
                }
                return Err(EngineError::Internal(id.into(), msg));
            }
        };
        let violation = before.as_ref().and_then(|b| cmd::blocks::refedit::after_command(self, &b.0, spec.id));
        let result = match (violation, result) {
            (Some(m), Ok(_)) => Err(EngineError::Other(m)),
            (_, r) => r,
        };
        // Opening or closing the Block Editor swaps the whole drawing. OPTIONS changes only
        // header spacing, so it must not re-solve constraints or update geometry either.
        if spec.id != "options" && self.state().is_ok_and(|s| s.block_edit.is_some()) == editing {
            self.after_command(before.as_ref().map(|b| &b.0), before.as_ref().map(|b| b.2), spec.undoable && result.is_ok());
        }
        let result = match (result, &before) {
            (Ok(v), Some((doc, sel, uid))) if spec.undoable => self.refuse_non_finite(Some(*uid), doc, sel, spec.id).map(|()| v),
            (r, _) => r,
        };
        let grouped = self.lisp_groups_undo();
        let mut in_routine = None;
        // The drawing this edit started from, so a command that has not changed the drawing yet
        // does not later record this step as its own when it is cancelled.
        let started = before.as_ref().map(|(doc, _, uid)| (Arc::clone(doc), *uid));
        // This command already changed the drawing. Park that baseline under the new edit, or
        // finishing would undo both as one step.
        let parked = (!grouped && spec.undoable)
            .then(|| {
                let (doc, _, uid) = before.as_ref()?;
                let run = self.running.as_ref()?;
                // The command belongs to the drawing it started in. Another drawing's edit is its
                // own, and so is one in the Block Editor opened over that drawing.
                let shown = self.docs.iter().find(|d| d.uid == *uid)?.shown_drawing;
                if run.doc_uid != *uid || run.drawing != shown || !find_command(&run.id).is_some_and(|c| c.undoable) || Arc::ptr_eq(&run.before, doc)
                {
                    return None;
                }
                Some(Snapshot {
                    label: find_command(&run.id).map(|c| c.label).unwrap_or("Command").to_string(),
                    doc: Arc::clone(&run.before),
                    selection: run.selection_before.clone(),
                })
            })
            .flatten();
        let parked_baseline = parked.is_some();
        let mut recorded = false;
        if spec.undoable
            && let Some((doc, sel, uid)) = before
            && let Some(st) = self.docs.iter_mut().find(|d| d.uid == uid)
            && !Arc::ptr_eq(&doc, &st.doc)
        {
            if let Some(prior) = parked {
                st.push_undo(prior);
            }
            let snap = Snapshot { label: spec.label.to_string(), doc, selection: sel };
            // Inside a LISP routine the routine's single undo step records it, and the routine
            // keeps it for U inside it.
            if grouped {
                in_routine = Some(snap);
            } else {
                st.push_undo(snap);
            }
            st.revision += 1;
            recorded = true;
        }
        if recorded
            && let Some((doc, uid)) = started
            && let Some(run) = self.running.as_mut()
            && run.doc_uid == uid
            && (parked_baseline || Arc::ptr_eq(&run.before, &doc))
            && let Some(st) = self.docs.iter().find(|d| d.uid == uid)
            // The Block Editor can open on the very drawing a command waits in; an edit there is
            // not one of that drawing.
            && run.drawing == st.shown_drawing
        {
            // The undo baseline follows this edit. The drawing the command opened on stays put,
            // so the passes after it still see what it did before this edit.
            run.before = Arc::clone(&st.doc);
        }
        if let Some(snap) = in_routine {
            self.lisp_record_step(snap);
        }
        result
    }

    /// Save the block edited (`save`) into the drawing behind the Block Editor. What a command that
    /// waits has done in that drawing is recorded first, as before any other edit made meanwhile:
    /// the save is a step of its own, and the command goes on from the drawing it leaves.
    pub(crate) fn saving_block(&mut self, save: impl FnOnce(&mut DocState) -> Result<()>) -> Result<()> {
        let grouped = self.lisp_groups_undo();
        let uid = self.state()?.uid;
        let Some(st) = self.docs.iter_mut().find(|d| d.uid == uid) else { return Ok(()) };
        let mut waiting: Vec<&mut Running> = self.suspended.iter_mut().chain(self.running.iter_mut()).collect();
        let shown = st.block_edit.as_ref().map(|be| be.host.shown_drawing);
        waiting.retain(|run| !grouped && run.doc_uid == uid && Some(run.drawing) == shown && find_command(&run.id).is_some_and(|c| c.undoable));
        for run in &mut waiting {
            let label = find_command(&run.id).map_or("Command", |c| c.label).to_string();
            st.push_host_undo(run.drawing, Snapshot { label, doc: run.before.clone(), selection: run.selection_before.clone() });
        }
        let saved = save(st);
        if let Some(be) = &st.block_edit {
            waiting.into_iter().for_each(|run| run.before = be.host.doc.clone());
        }
        saved
    }

    /// Bump the revision without an undo step (view-only or settings changes that redraw).
    pub fn touch(&mut self) {
        if let Ok(st) = self.state_mut() {
            st.revision += 1;
        }
    }

    // ---------------- undo ----------------

    /// Take the last step back. Inside a LISP routine, the routine's last command first; past
    /// those, the drawing's step before the routine, which then starts from there.
    pub fn undo(&mut self) -> Result<Option<String>> {
        if self.has_exclusive_undo_batch() {
            return Err(EngineError::Other(FINISH_UNDO_BATCH.into()));
        }
        // A REFCLOSE Save that wrote an xref's file stops U inside a routine as it does outside.
        if let Some(why) = self.lisp_undo_barrier() {
            return Err(EngineError::Other(why));
        }
        let pre = self.state().ok().map(|st| Arc::clone(&st.doc));
        if let Some(label) = self.lisp_take_back(false) {
            if let Some(pre) = pre {
                self.follow_live_baseline(&pre);
            }
            return Ok(Some(label));
        }
        let (label, pre) = {
            let st = self.state_mut()?;
            if let Some(why) = st.undo.last().and_then(|snap| cmd::blocks::refedit::undo_barrier(&st.doc, &snap.doc)) {
                return Err(EngineError::Other(why));
            }
            let Some(snap) = st.undo.pop() else { return Ok(None) };
            let pre = Arc::clone(&st.doc);
            let cur = st.swap_in(snap);
            let label = cur.label.clone();
            st.redo.push(cur);
            (label, pre)
        };
        self.follow_live_baseline(&pre);
        self.lisp_rebase();
        Ok(Some(label))
    }

    /// Bring back what the last undo took back; inside a LISP routine, what U inside it took first.
    pub fn redo(&mut self) -> Result<Option<String>> {
        if self.has_exclusive_undo_batch() {
            return Err(EngineError::Other(FINISH_UNDO_BATCH.into()));
        }
        let pre = self.state().ok().map(|st| Arc::clone(&st.doc));
        if let Some(label) = self.lisp_take_back(true) {
            if let Some(pre) = pre {
                self.follow_live_baseline(&pre);
            }
            return Ok(Some(label));
        }
        let (label, pre) = {
            let st = self.state_mut()?;
            let Some(snap) = st.redo.pop() else { return Ok(None) };
            let pre = Arc::clone(&st.doc);
            let cur = st.swap_in(snap);
            let label = cur.label.clone();
            st.undo.push(cur);
            (label, pre)
        };
        self.follow_live_baseline(&pre);
        self.lisp_rebase();
        Ok(Some(label))
    }

    /// A command whose baseline still is the drawing on screen did not make the step just taken
    /// back or restored. Follow the drawing, or cancelling it would record that step again.
    fn follow_live_baseline(&mut self, pre: &Arc<Drawing>) {
        let Some((uid, shown)) = self.state().ok().map(|st| (st.uid, st.shown_drawing)) else { return };
        if !self.running.as_ref().is_some_and(|run| run.doc_uid == uid && run.drawing == shown && Arc::ptr_eq(&run.before, pre)) {
            return;
        }
        let Some(doc) = self.state().ok().map(|st| Arc::clone(&st.doc)) else { return };
        if let Some(run) = self.running.as_mut() {
            run.before = doc;
        }
    }
}
