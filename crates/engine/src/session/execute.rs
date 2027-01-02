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
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.execute_guarded(id, params)));
        let left_out = std::mem::take(&mut self.groups_left_out);
        match r {
            Ok(Ok(mut v)) => {
                cmd::file::report_notes(self, &mut v, cmd::groups::left_out_note(left_out).into_iter().collect());
                Ok(v)
            }
            Ok(Err(e)) => {
                // Copies made before the error stay in the drawing unless it was put back as it was: the groups they
                // went without are said too, on the command line.
                let kept = before
                    .as_ref()
                    .is_some_and(|(doc, _, uid)| self.docs.iter().find(|d| d.uid == *uid).is_some_and(|st| !Arc::ptr_eq(&st.doc, doc)));
                if kept && let Some(note) = cmd::groups::left_out_note(left_out) {
                    self.echo(note);
                }
                Err(e)
            }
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
        // A paused LISP routine can have stale live labels even if the command made no edit.
        // Drawing bytes refresh a snapshot and must not run the live refresh in that case.
        let drawing_snapshot = self.lisp_groups_undo() && spec.id == "document.bytes" && cmd::file::bytes_for_drawing(params);
        if spec.id != "options" && !drawing_snapshot && self.state().is_ok_and(|s| s.block_edit.is_some()) == editing {
            self.after_command(before.as_ref().map(|b| &b.0), before.as_ref().map(|b| b.2), spec.undoable && result.is_ok(), spec.id);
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
        let started_for_outer = started.clone();
        let edited_uid = started.as_ref().map(|(_, uid)| *uid);
        // This command already changed the drawing. Park that baseline under the new edit, or
        // finishing would undo both as one step.
        let parked = (!grouped && spec.undoable)
            .then(|| {
                let (doc, _, uid) = before.as_ref()?;
                let run = self.running.as_ref()?;
                // The command belongs to the drawing it started in. Another drawing's edit is its
                // own, and so is one in the Block Editor opened over that drawing.
                let shown = self.docs.iter().find(|d| d.uid == *uid)?.shown_drawing_id;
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
            && run.drawing == st.shown_drawing_id
        {
            // The undo baseline follows this edit. The drawing the command opened on stays put,
            // so the passes after it still see what it did before this edit.
            run.before = Arc::clone(&st.doc);
        }
        // A command a transparent one interrupts has not changed the drawing either, when its
        // baseline is the drawing this edit started from: the edit is not its own.
        if recorded
            && let Some((doc, uid)) = started_for_outer
            && let Some(outer) = self.suspended.as_mut()
            && outer.doc_uid == uid
            && Arc::ptr_eq(&outer.before, &doc)
            && let Some(st) = self.docs.iter().find(|d| d.uid == uid)
        {
            outer.before = Arc::clone(&st.doc);
        }
        if recorded && let Some(uid) = edited_uid {
            self.notify_doc_edited(uid);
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
        let shown = st.block_edit.as_ref().map(|be| be.host.shown_drawing_id);
        waiting.retain(|run| !grouped && run.doc_uid == uid && Some(run.drawing) == shown && find_command(&run.id).is_some_and(|c| c.undoable));
        // A save that is refused changes nothing: the host's undo list stays as it was, and so do
        // the baselines of the commands that wait.
        let kept =
            st.block_edit.as_ref().filter(|_| !waiting.is_empty()).map(|be| (be.host.undo.clone(), be.host.redo.clone(), be.host.undo_ctl.clone()));
        for run in &mut waiting {
            let label = find_command(&run.id).map_or("Command", |c| c.label).to_string();
            st.push_host_undo(run.drawing, Snapshot { label, doc: run.before.clone(), selection: run.selection_before.clone() });
        }
        let saved = save(st);
        match (&saved, st.block_edit.as_mut(), kept) {
            (Ok(()), Some(be), _) => waiting.into_iter().for_each(|run| run.before = be.host.doc.clone()),
            (Err(_), Some(be), Some((undo, redo, undo_ctl))) => {
                be.host.undo = undo;
                be.host.redo = redo;
                be.host.undo_ctl = undo_ctl;
            }
            _ => {}
        }
        if saved.is_ok() {
            self.lisp_after_save();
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

    /// Most times [`Session::end_running_command`] cancels a running command before giving up,
    /// in case a paused LISP routine's `*error*` handler starts another command.
    const MAX_END_RUNNING_PASSES: usize = 8;

    /// End a running interactive command the way Esc does before undo or redo swaps the drawing,
    /// matching [`Session::start`] for Cmd+Z, the menu and the command line. Otherwise swapping
    /// the drawing under a waiting command would pop the previous step and leave `run.before`
    /// stale, so ending the command later would record a spurious undo step and clear redo.
    /// Any pending LISP expression answers its prompt first so the command it ends is the step
    /// to take back. Repeats if cancelling a paused LISP routine triggers a `*error*` handler
    /// that starts another command, stopping at a finite bound so undo/redo never swaps the
    /// drawing underneath a running command.
    pub(crate) fn end_running_command(&mut self) -> Result<()> {
        for _ in 0..Self::MAX_END_RUNNING_PASSES {
            self.lisp_settle_answer();
            if self.running.is_none() {
                return Ok(());
            }
            self.cancel();
        }
        self.lisp_settle_answer();
        if self.running.is_some() {
            return Err(EngineError::Other("the running command could not be cancelled".into()));
        }
        Ok(())
    }

    /// Whether `undo` would be refused by a REFCLOSE Save barrier, checked before cancelling any
    /// running interactive command or waiting LISP routine so a refused undo leaves them intact.
    pub(crate) fn undo_barrier_before_cancel(&mut self) -> Result<Option<String>> {
        self.lisp_settle_answer();
        let st = self.state()?;
        // When a waiting LISP routine is cancelled by `end_running_command`, `cancel()` aborts
        // the routine and folds its steps back to its starting snapshot into one drawing undo
        // step. Refuse up front if any step inside the routine (or its starting snapshot) crosses
        // a REFCLOSE Save barrier, or if the routine made no drawing edits and the drawing's top
        // undo step hits the barrier.
        if self.running.is_some() && self.lisp_waiting() {
            if let Some(why) = self.lisp_cancel_undo_barrier() {
                return Ok(Some(why));
            }
            if !self.lisp_has_host_command() {
                if !self.lisp_cancel_records_step() {
                    return Ok(st.undo.last().and_then(|snap| cmd::blocks::refedit::undo_barrier(&st.doc, &snap.doc)));
                }
                return Ok(None);
            }
        }
        // If cancelling the running command records an undo step, that snapshot is what `undo`
        // will take back.
        if let Some(before) = self.cancel_step_baseline()? {
            return Ok(cmd::blocks::refedit::undo_barrier(&st.doc, before));
        }
        // Otherwise no new undo step will be recorded: `undo` will take back the routine's last
        // step (when inside an active routine) or the drawing's top undo step.
        if let Some(why) = self.lisp_undo_barrier() {
            return Ok(Some(why));
        }
        if self.lisp_has_undo_step() {
            return Ok(None);
        }
        Ok(st.undo.last().and_then(|snap| cmd::blocks::refedit::undo_barrier(&st.doc, &snap.doc)))
    }

    /// The drawing that cancelling the running interactive command (with any suspended outer
    /// command) would record as an undo step of the active drawing; `None` when it records none.
    pub(crate) fn cancel_step_baseline(&self) -> Result<Option<&Arc<Drawing>>> {
        let st = self.state()?;
        let Some(outer) = self.suspended.as_ref().or(self.running.as_ref()) else { return Ok(None) };
        let undoable = find_command(&outer.id).is_none_or(|c| c.undoable) || cmd::view::dview::will_record_viewport_edit(self, outer);
        let records = undoable
            && outer.doc_uid == st.uid
            && outer.drawing == st.shown_drawing_id
            && !Arc::ptr_eq(&outer.before, &st.doc)
            && st.undo_ctl.control != crate::undoctl::Control::None;
        Ok(records.then_some(&outer.before))
    }

    /// Refuse a history operation when cancellation switched the active drawing, so Undo or Redo
    /// cannot read or change another open drawing's stack.
    pub(crate) fn require_history_target(&self, target: u64, action: &str) -> Result<()> {
        if self.state()?.uid != target {
            return Err(EngineError::Other(format!(
                "the active drawing changed during cancellation; {action} refused so it cannot act on another drawing"
            )));
        }
        Ok(())
    }

    /// Take the last step back. Checks REFCLOSE Save undo barriers before ending any running
    /// interactive command or waiting LISP routine so a refused undo leaves them intact; otherwise
    /// ends any running command first so undo never swaps the drawing underneath it. Inside a LISP
    /// routine, the routine's last command first; past those, the drawing's step before the
    /// routine, which then starts from there.
    pub fn undo(&mut self) -> Result<Option<String>> {
        if self.has_exclusive_undo_batch() {
            return Err(EngineError::Other(FINISH_UNDO_BATCH.into()));
        }
        let target = self.state()?.uid;
        let refused = self.undo_barrier_before_cancel()?;
        self.require_history_target(target, "undo")?;
        if let Some(why) = refused {
            return Err(EngineError::Other(why));
        }
        self.end_running_command()?;
        self.require_history_target(target, "undo")?;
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

    /// Bring back what the last undo took back. Ends any running interactive command first so
    /// redo never swaps the drawing underneath it. Inside a LISP routine, what U inside it took
    /// first.
    pub fn redo(&mut self) -> Result<Option<String>> {
        if self.has_exclusive_undo_batch() {
            return Err(EngineError::Other(FINISH_UNDO_BATCH.into()));
        }
        let target = self.state()?.uid;
        self.end_running_command()?;
        self.require_history_target(target, "redo")?;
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
        let Some((uid, shown)) = self.state().ok().map(|st| (st.uid, st.shown_drawing_id)) else { return };
        if !self.running.as_ref().is_some_and(|run| run.doc_uid == uid && run.drawing == shown && Arc::ptr_eq(&run.before, pre)) {
            return;
        }
        let Some(doc) = self.state().ok().map(|st| Arc::clone(&st.doc)) else { return };
        if let Some(run) = self.running.as_mut() {
            run.before = doc;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn start_copy_at_base_point(s: &mut Session) {
        s.cmdline("copy L ").unwrap();
        assert!(s.running.is_some() && s.prompt_text().contains("Specify base point"), "COPY waits for base point: {}", s.prompt_text());
    }

    /// Put a REFCLOSE Save barrier on top of the active undo stack (the drawing's, or the running
    /// LISP routine's), matching a saved xref edit whose source file was written and reloaded.
    fn push_refclose_save_barrier(s: &mut Session) {
        let t0 = std::time::UNIX_EPOCH + std::time::Duration::from_secs(100);
        let t1 = std::time::UNIX_EPOCH + std::time::Duration::from_secs(200);
        let mut blk = cadcraft_doc::Block::new("site");
        blk.xref_path = Some("site.dxf".into());
        blk.xref_stamp = Some((10, t0));
        let mut before = (*s.doc().unwrap()).clone();
        before.blocks.insert("site".into(), Arc::new(blk.clone()));
        let mut edit =
            cadcraft_doc::RefEdit::begin(&before, 1, "site".into(), cadcraft_doc::Handle(1), crate::Space::Model, cadcraft_geom::Mat3::IDENTITY);
        edit.xref = Some(cadcraft_doc::XrefSource {
            xref: "site".into(),
            file: "site.dxf".into(),
            real: "site.dxf".into(),
            version: None,
            binary: false,
            block: None,
            stamp: Some((10, t0)),
            sources: Vec::new(),
        });
        before.refedit = Some(edit);
        let snap = Snapshot { label: "Save Reference Edits".into(), doc: Arc::new(before), selection: Vec::new() };
        blk.xref_stamp = Some((20, t1));
        {
            let doc = s.doc_mut().unwrap();
            doc.blocks.insert("site".into(), Arc::new(blk));
            doc.refedit = None;
        }
        if s.lisp_groups_undo() {
            s.lisp_record_step(snap);
        } else {
            s.state_mut().unwrap().push_undo(snap);
        }
    }

    #[test]
    fn undo_while_command_waits_cancels_it_and_preserves_redo() {
        let mut s = Session::new();
        s.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).unwrap();
        s.execute("layer.new", &json!({ "name": "B" })).unwrap();
        start_copy_at_base_point(&mut s);

        assert!(s.undo().unwrap().is_some());
        assert!(s.running.is_none(), "undo ended the waiting command");
        assert!(s.doc().unwrap().layer("B").is_none());

        s.cancel();
        assert!(s.redo().unwrap().is_some(), "redo must still restore layer B");
        assert!(s.doc().unwrap().layer("B").is_some());
    }

    #[test]
    fn undo_while_command_waits_with_partial_edits_undoes_that_command() {
        let mut s = Session::new();
        s.execute("circle", &json!({ "center": [0, 0], "radius": 5 })).unwrap();
        s.cmdline("line 0,0 10,0").unwrap();
        assert!(s.running.is_some());
        assert_eq!(s.doc().unwrap().model.len(), 2);

        assert!(s.undo().unwrap().is_some());
        assert!(s.running.is_none());
        assert_eq!(s.doc().unwrap().model.len(), 1, "undo removes LINE's segment, not the earlier circle");
        assert!(s.redo().unwrap().is_some());
        assert_eq!(s.doc().unwrap().model.len(), 2);
    }

    #[test]
    fn undo_while_command_waits_then_new_edit_records_normal_undo_step() {
        let mut s = Session::new();
        s.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).unwrap();
        s.execute("layer.new", &json!({ "name": "B" })).unwrap();
        start_copy_at_base_point(&mut s);

        assert!(s.undo().unwrap().is_some());
        assert!(s.running.is_none());
        assert!(s.doc().unwrap().layer("B").is_none());

        // A real edit after Undo clears Redo and records its own Undo step back to the post-Undo state.
        s.cmdline("copy L  0,0 5,0 ").unwrap();
        assert!(s.running.is_none(), "{}", s.prompt_text());
        assert_eq!(s.doc().unwrap().model.len(), 2);
        assert!(s.redo().unwrap().is_none(), "a new edit clears Redo");

        assert!(s.undo().unwrap().is_some());
        assert_eq!(s.doc().unwrap().model.len(), 1);
        assert!(s.doc().unwrap().layer("B").is_none());
        assert!(s.redo().unwrap().is_some());
        assert_eq!(s.doc().unwrap().model.len(), 2);
    }

    #[test]
    fn redo_while_no_edit_command_waits_cancels_it_and_preserves_history() {
        let mut s = Session::new();
        s.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).unwrap();
        s.execute("layer.new", &json!({ "name": "B" })).unwrap();
        assert!(s.undo().unwrap().is_some());
        assert!(s.doc().unwrap().layer("B").is_none());
        start_copy_at_base_point(&mut s);

        assert!(s.redo().unwrap().is_some());
        assert!(s.running.is_none());
        assert!(s.doc().unwrap().layer("B").is_some());
        s.cancel();
        assert!(s.undo().unwrap().is_some());
        assert!(s.doc().unwrap().layer("B").is_none(), "no spurious undo step between redo and B");
    }

    #[test]
    fn redo_while_edited_command_waits_commits_it_and_clears_redo() {
        let mut s = Session::new();
        s.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).unwrap();
        s.execute("layer.new", &json!({ "name": "B" })).unwrap();
        assert!(s.undo().unwrap().is_some());
        s.cmdline("line 0,10 10,10").unwrap();
        assert!(s.running.is_some());
        assert_eq!(s.doc().unwrap().model.len(), 2);

        assert!(s.redo().unwrap().is_none());
        assert!(s.running.is_none());
        assert!(s.doc().unwrap().layer("B").is_none());
        assert_eq!(s.doc().unwrap().model.len(), 2);
        assert!(s.undo().unwrap().is_some());
        assert_eq!(s.doc().unwrap().model.len(), 1);
    }

    #[test]
    fn undo_during_transparent_command_cancels_both_and_preserves_redo() {
        let mut s = Session::new();
        s.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).unwrap();
        s.execute("layer.new", &json!({ "name": "B" })).unwrap();
        start_copy_at_base_point(&mut s);
        s.cmdline("'zoom").unwrap();
        assert!(s.running.is_some() && s.suspended.is_some());

        assert!(s.undo().unwrap().is_some());
        assert!(s.running.is_none() && s.suspended.is_none());
        assert!(s.doc().unwrap().layer("B").is_none());
        assert!(s.redo().unwrap().is_some());
        assert!(s.doc().unwrap().layer("B").is_some());
    }

    #[test]
    fn undo_refused_by_refclose_barrier_keeps_no_edit_command_running() {
        let mut s = Session::new();
        s.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).unwrap();
        push_refclose_save_barrier(&mut s);
        start_copy_at_base_point(&mut s);

        let err = s.undo().unwrap_err().to_string();
        assert!(err.contains("saved to") && err.contains("site.dxf"), "{err}");
        assert!(s.running.is_some(), "refused undo must leave COPY waiting");

        // The waiting COPY command can still complete normally.
        s.cmdline("0,0 5,0 ").unwrap();
        assert!(s.running.is_none(), "COPY completed: {}", s.prompt_text());
        assert_eq!(s.doc().unwrap().model.len(), 2);
    }

    #[test]
    fn undo_refused_by_refclose_barrier_keeps_transparent_and_outer_command_running() {
        let mut s = Session::new();
        s.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).unwrap();
        push_refclose_save_barrier(&mut s);
        start_copy_at_base_point(&mut s);
        s.cmdline("'zoom").unwrap();
        assert!(s.running.is_some() && s.suspended.is_some());

        let err = s.undo().unwrap_err().to_string();
        assert!(err.contains("saved to") && err.contains("site.dxf"), "{err}");
        assert!(s.running.is_some() && s.suspended.is_some(), "refused undo must keep both commands waiting");
    }

    #[test]
    fn undo_after_refclose_barrier_still_undoes_partial_edits_of_waiting_command() {
        let mut s = Session::new();
        s.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).unwrap();
        push_refclose_save_barrier(&mut s);
        s.cmdline("line 0,10 10,10").unwrap();
        assert!(s.running.is_some());
        assert_eq!(s.doc().unwrap().model.len(), 2);

        assert!(s.undo().unwrap().is_some(), "partial edit happened after REFCLOSE Save and can be undone");
        assert!(s.running.is_none());
        assert_eq!(s.doc().unwrap().model.len(), 1);

        // The next undo hits the REFCLOSE Save barrier.
        let err = s.undo().unwrap_err().to_string();
        assert!(err.contains("saved to") && err.contains("site.dxf"), "{err}");
    }

    #[test]
    fn undo_cancels_command_restarted_by_lisp_error_handler() {
        let mut s = Session::new();
        s.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).unwrap();
        s.execute("layer.new", &json!({ "name": "B" })).unwrap();
        s.lisp_eval(r#"(defun *error* (msg) (command "LINE"))"#, false, true, Vec::new()).unwrap();
        s.lisp_eval(r#"(command "COPY" "L" "" pause)"#, false, false, Vec::new()).unwrap();
        assert!(s.running.is_some() && s.lisp_waiting());

        assert!(s.undo().unwrap().is_some());
        assert!(s.running.is_none(), "undo must cancel LINE restarted by *error* before swapping the drawing");
        assert!(s.doc().unwrap().layer("B").is_none());
        assert!(s.redo().unwrap().is_some());
        assert!(s.doc().unwrap().layer("B").is_some());
    }

    #[test]
    fn undo_cancels_paused_command_restarted_by_lisp_error_handler() {
        let mut s = Session::new();
        s.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).unwrap();
        s.execute("layer.new", &json!({ "name": "B" })).unwrap();
        s.lisp_eval(r#"(defun *error* (msg) (command "LINE" "0,0" pause))"#, false, true, Vec::new()).unwrap();
        s.lisp_eval(r#"(command "COPY" "L" "" pause)"#, false, false, Vec::new()).unwrap();
        assert!(s.running.is_some() && s.lisp_waiting());

        assert!(s.undo().unwrap().is_some());
        assert!(s.running.is_none(), "undo must cancel paused LINE restarted by *error*");
        assert!(!s.lisp_waiting(), "error handler routine must also be ended");
        assert!(s.doc().unwrap().layer("B").is_none());
        assert!(s.redo().unwrap().is_some());
        assert!(s.doc().unwrap().layer("B").is_some());
    }

    #[test]
    fn redo_cancels_command_restarted_by_lisp_error_handler() {
        let mut s = Session::new();
        s.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).unwrap();
        s.execute("layer.new", &json!({ "name": "B" })).unwrap();
        assert!(s.undo().unwrap().is_some());
        assert!(s.doc().unwrap().layer("B").is_none());

        s.lisp_eval(r#"(defun *error* (msg) (command "LINE"))"#, false, true, Vec::new()).unwrap();
        s.lisp_eval(r#"(command "COPY" "L" "" pause)"#, false, false, Vec::new()).unwrap();
        assert!(s.running.is_some() && s.lisp_waiting());

        assert!(s.redo().unwrap().is_some());
        assert!(s.running.is_none(), "redo must cancel LINE restarted by *error* before swapping the drawing");
        assert!(s.doc().unwrap().layer("B").is_some());
    }

    /// Two open drawings: A active with a paused command whose LISP `*error*` handler switches
    /// to B, and B with one history entry of its own (`redo` picks an undone one).
    fn two_drawings_with_switching_error_handler(redo: bool) -> (Session, usize) {
        let mut s = Session::new();
        s.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).unwrap();
        let b = s.new_drawing(false);
        s.execute("line", &json!({ "points": [[0, 100], [10, 100]] })).unwrap();
        if redo {
            assert!(s.undo().unwrap().is_some());
        }
        s.execute("document.switch", &json!({ "index": 0 })).unwrap();
        s.lisp_eval(r#"(defun *error* (msg) (command "document.next"))"#, false, true, Vec::new()).unwrap();
        s.lisp_eval(r#"(command "COPY" "L" "" pause)"#, false, false, Vec::new()).unwrap();
        assert!(s.running.is_some() && s.lisp_waiting(), "COPY waits in A: {}", s.prompt_text());
        (s, b)
    }

    fn assert_command_refuses_drawing_switch(command: &str, params: Value, redo: bool) {
        let (mut s, b) = two_drawings_with_switching_error_handler(redo);
        let b_doc = s.docs[b].doc.clone();
        let b_undo = s.docs[b].undo.len();
        let b_redo = s.docs[b].redo.len();
        assert!(if redo { b_redo > 0 } else { b_undo > 0 });

        let err = s.execute(command, &params).unwrap_err().to_string();
        assert!(err.contains("drawing changed") && err.contains("refused"), "{err}");
        assert_eq!(s.active, b, "the *error* handler switched the active drawing");
        assert_eq!(s.docs[b].undo.len(), b_undo, "{command} must leave drawing B's undo stack alone");
        assert_eq!(s.docs[b].redo.len(), b_redo, "{command} must leave drawing B's redo stack alone");
        assert_eq!(&*s.docs[b].doc, &*b_doc, "{command} must leave drawing B as it was");
    }

    #[test]
    fn u_command_refuses_when_error_handler_switches_drawing_during_cancellation() {
        assert_command_refuses_drawing_switch("u", json!({}), false);
    }

    #[test]
    fn undo_command_refuses_when_error_handler_switches_drawing_during_cancellation() {
        assert_command_refuses_drawing_switch("undo", json!({}), false);
    }

    #[test]
    fn redo_command_refuses_when_error_handler_switches_drawing_during_cancellation() {
        assert_command_refuses_drawing_switch("redo", json!({}), true);
    }

    #[test]
    fn mredo_command_refuses_when_error_handler_switches_drawing_during_cancellation() {
        assert_command_refuses_drawing_switch("mredo", json!({ "all": true }), true);
    }

    #[test]
    fn undo_refuses_when_error_handler_switches_drawing_during_cancellation() {
        let (mut s, b) = two_drawings_with_switching_error_handler(false);
        let b_doc = s.docs[b].doc.clone();
        let b_undo = s.docs[b].undo.len();
        assert!(b_undo > 0);

        let err = s.undo().unwrap_err().to_string();
        assert!(err.contains("drawing changed") && err.contains("refused"), "{err}");
        assert_eq!(s.active, b, "the *error* handler switched the active drawing");
        assert_eq!(s.docs[b].undo.len(), b_undo, "undo must leave drawing B's undo stack alone");
        assert_eq!(&*s.docs[b].doc, &*b_doc, "undo must leave drawing B as it was");
    }

    #[test]
    fn redo_refuses_when_error_handler_switches_drawing_during_cancellation() {
        let (mut s, b) = two_drawings_with_switching_error_handler(true);
        let b_doc = s.docs[b].doc.clone();
        let b_redo = s.docs[b].redo.len();
        assert!(b_redo > 0);

        let err = s.redo().unwrap_err().to_string();
        assert!(err.contains("drawing changed") && err.contains("refused"), "{err}");
        assert_eq!(s.active, b, "the *error* handler switched the active drawing");
        assert_eq!(s.docs[b].redo.len(), b_redo, "redo must leave drawing B's redo stack alone");
        assert_eq!(&*s.docs[b].doc, &*b_doc, "redo must leave drawing B as it was");
    }

    #[test]
    fn undo_refused_by_refclose_barrier_keeps_noundo_command_running() {
        let mut s = Session::new();
        s.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).unwrap();
        push_refclose_save_barrier(&mut s);
        s.cmdline("select").unwrap();
        assert!(s.running.is_some());

        let err = s.undo().unwrap_err().to_string();
        assert!(err.contains("saved to") && err.contains("site.dxf"), "{err}");
        assert!(s.running.is_some(), "refused undo must keep noundo command SELECT waiting");

        let err = s.execute("u", &json!({})).unwrap_err().to_string();
        assert!(err.contains("saved to") && err.contains("site.dxf"), "{err}");
        assert!(s.running.is_some(), "programmatic U must also leave SELECT waiting when refused");
    }

    #[test]
    fn undo_refused_by_lisp_refclose_barrier_keeps_paused_routine_and_partial_command_running() {
        let mut s = Session::new();
        s.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).unwrap();
        // Start a LISP routine paused inside LINE with a partial segment, with a REFCLOSE Save
        // barrier recorded in the routine's earlier undo steps.
        s.lisp_eval(r#"(command "LINE" "0,10" "10,10" pause)"#, false, false, Vec::new()).unwrap();
        assert!(s.running.is_some() && s.lisp_waiting());
        push_refclose_save_barrier(&mut s);

        let err = s.undo().unwrap_err().to_string();
        assert!(err.contains("saved to") && err.contains("site.dxf"), "{err}");
        assert!(s.running.is_some(), "refused undo must keep paused LINE running");
        assert!(s.lisp_waiting(), "refused undo must not abort the paused LISP routine");
    }

    #[test]
    fn undo_cancels_error_handler_line_without_duplicate_undo_snapshot() {
        let mut s = Session::new();
        s.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).unwrap();
        s.execute("layer.new", &json!({ "name": "B" })).unwrap();
        let before_undo_len = s.state().unwrap().undo.len();
        s.lisp_eval(r#"(defun *error* (msg) (command "LINE" "0,0" "10,0"))"#, false, true, Vec::new()).unwrap();
        s.lisp_eval(r#"(command "COPY" "L" "" pause)"#, false, false, Vec::new()).unwrap();
        assert!(s.running.is_some() && s.lisp_waiting());

        assert!(s.undo().unwrap().is_some());
        assert!(s.running.is_none());
        assert!(!s.lisp_running());
        let st = s.state().unwrap();
        assert_eq!(st.undo.len(), before_undo_len, "no duplicate undo snapshot after cancelling *error* LINE");
        assert!(
            !st.undo.windows(2).any(|w| Arc::ptr_eq(&w[0].doc, &w[1].doc) && w[0].selection == w[1].selection),
            "undo stack must not contain duplicate consecutive snapshots"
        );
    }

    #[test]
    fn undo_after_refclose_barrier_with_dview_twist_change_cancels_and_undoes_twist() {
        let mut s = Session::new();
        s.viewport_px = (1200.0, 800.0);
        s.execute("line", &json!({ "points": [[0, 0], [100, 50]] })).unwrap();
        s.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
        let r = s.execute("mview", &json!({ "p1": [20, 20], "p2": [220, 120] })).unwrap();
        let vp_h = cadcraft_doc::Handle::parse_hex(r["viewports"][0].as_str().unwrap()).unwrap();
        s.execute("mspace", &json!({ "handle": vp_h.hex() })).unwrap();
        push_refclose_save_barrier(&mut s);

        let twist = |s: &Session| match &s.doc().unwrap().entity(vp_h).unwrap().kind {
            cadcraft_doc::EntityKind::Viewport(v) => v.view_twist(),
            _ => panic!("expected viewport"),
        };

        // DVIEW without a twist change records no undo step, so undo must refuse at the barrier.
        s.cmdline("dview").unwrap();
        s.cmdline("").unwrap();
        assert!(s.running.is_some());
        let err = s.undo().unwrap_err().to_string();
        assert!(err.contains("saved to") && err.contains("site.dxf"), "{err}");
        assert!(s.running.is_some(), "refused undo must keep untwisted DVIEW running");

        // Changing the viewport twist makes ending DVIEW record an undo step; undo must cancel
        // DVIEW and revert the twist instead of falsely refusing at the earlier barrier.
        s.cmdline("tw").unwrap();
        s.cmdline("30").unwrap();
        assert!(s.running.is_some());
        assert!((twist(&s).to_degrees() - 30.0).abs() < 1e-9);

        assert!(s.undo().unwrap().is_some());
        assert!(s.running.is_none());
        assert!(twist(&s).abs() < 1e-9, "undo must revert the viewport twist to 0");

        // A second undo hits the REFCLOSE Save barrier.
        let err = s.undo().unwrap_err().to_string();
        assert!(err.contains("saved to") && err.contains("site.dxf"), "{err}");
    }

    #[test]
    fn undo_back_refused_by_refclose_barrier_keeps_paused_routine_without_error_side_effects() {
        let mut s = Session::new();
        s.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).unwrap();
        s.lisp_eval(r#"(defun *error* (msg) (command "LINE" "0,5" "10,5" ""))"#, false, true, Vec::new()).unwrap();
        push_refclose_save_barrier(&mut s);
        let entities_before = s.doc().unwrap().model.len();
        s.lisp_eval(r#"(command "COPY" "L" "" pause)"#, false, false, Vec::new()).unwrap();
        assert!(s.running.is_some() && s.lisp_running());

        let err = s.execute("undo", &json!({ "mode": "back" })).unwrap_err().to_string();
        assert!(err.contains("saved to") && err.contains("site.dxf"), "{err}");
        assert!(s.running.is_some(), "refused UNDO Back must keep COPY waiting");
        assert!(s.lisp_running(), "refused UNDO Back must not abort the paused LISP routine");
        assert_eq!(s.doc().unwrap().model.len(), entities_before, "refused UNDO Back must not run *error* side effects");
    }

    #[test]
    fn undo_back_without_mark_or_confirm_still_guards_cancellation_at_barrier() {
        let mut s = Session::new();
        s.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).unwrap();
        s.lisp_eval(r#"(defun *error* (msg) (command "LINE" "0,5" "10,5" ""))"#, false, true, Vec::new()).unwrap();
        push_refclose_save_barrier(&mut s);
        let entities_before = s.doc().unwrap().model.len();
        s.lisp_eval(r#"(command "COPY" "L" "" pause)"#, false, false, Vec::new()).unwrap();
        assert!(s.running.is_some() && s.lisp_running());

        let err = s.execute("undo", &json!({ "mode": "back", "confirm": false })).unwrap_err().to_string();
        assert!(err.contains("saved to") && err.contains("site.dxf"), "{err}");
        assert!(s.running.is_some(), "refused UNDO Back must keep COPY waiting");
        assert!(s.lisp_running(), "refused UNDO Back must not abort the paused LISP routine");
        assert_eq!(s.doc().unwrap().model.len(), entities_before, "refused UNDO Back must not run *error* side effects");
    }

    /// A plain command waiting at the mark is only cancelled, which crosses no barrier.
    #[test]
    fn undo_back_at_mark_leaves_waiting_lisp_routine_but_guards_running_command() {
        let mut s = Session::new();
        s.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).unwrap();
        push_refclose_save_barrier(&mut s);
        s.execute("undo", &json!({ "mode": "mark" })).unwrap();
        s.cmdline("(getpoint \"Pick: \")").unwrap();
        assert!(s.lisp_running() && s.running.is_none());
        let before = s.doc().unwrap().clone();
        let r = s.execute("undo", &json!({ "mode": "back" })).unwrap();
        assert_eq!(r["message"], "Back at the mark");
        assert_eq!(s.doc().unwrap(), &before);
        assert!(s.lisp_running(), "UNDO Back at the mark must leave the waiting routine alone");

        let mut s = Session::new();
        s.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).unwrap();
        push_refclose_save_barrier(&mut s);
        s.execute("undo", &json!({ "mode": "mark" })).unwrap();
        start_copy_at_base_point(&mut s);
        let before = s.doc().unwrap().clone();
        let r = s.execute("undo", &json!({ "mode": "back" })).unwrap();
        assert_eq!(r["message"], "Back at the mark");
        assert_eq!(s.doc().unwrap(), &before);
        assert!(s.running.is_none(), "UNDO Back at the mark cancels COPY");
    }

    #[test]
    fn undo_back_without_mark_or_confirm_cancels_plain_command_at_barrier() {
        let mut s = Session::new();
        s.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).unwrap();
        push_refclose_save_barrier(&mut s);
        start_copy_at_base_point(&mut s);

        let r = s.execute("undo", &json!({ "mode": "back", "confirm": false })).unwrap();
        assert_eq!(r["message"], "Nothing undone");
        assert!(s.running.is_none());
    }

    #[test]
    fn undo_back_at_mark_undoes_partial_edits_of_waiting_command() {
        let mut s = Session::new();
        s.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).unwrap();
        push_refclose_save_barrier(&mut s);
        s.execute("undo", &json!({ "mode": "mark" })).unwrap();
        s.cmdline("line 0,10 10,10").unwrap();
        assert!(s.running.is_some());

        let r = s.execute("undo", &json!({ "mode": "back" })).unwrap();
        assert_eq!(r["undone"].as_array().map(Vec::len), Some(1), "{r}");
        assert!(s.running.is_none());
        assert_eq!(s.doc().unwrap().model.len(), 1);
    }

    /// Back stops at a mark set inside the open group. The next one has no mark left and would go
    /// into the barrier.
    #[test]
    fn undo_back_in_an_open_group_stops_at_its_mark_and_is_refused_past_it() {
        let mut s = Session::new();
        s.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).unwrap();
        s.execute("undo", &json!({ "mode": "begin" })).unwrap();
        push_refclose_save_barrier(&mut s);
        s.execute("undo", &json!({ "mode": "mark" })).unwrap();
        start_copy_at_base_point(&mut s);
        let r = s.execute("undo", &json!({ "mode": "back" })).unwrap();
        assert_eq!(r["message"], "Back at the mark");
        assert!(s.running.is_none(), "UNDO Back at the mark cancels COPY");

        start_copy_at_base_point(&mut s);
        let err = s.execute("undo", &json!({ "mode": "back" })).unwrap_err().to_string();
        assert!(err.contains("saved to") && err.contains("site.dxf"), "{err}");
        assert!(s.running.is_some(), "refused UNDO Back must keep COPY waiting");
    }

    /// Steps above a barrier stay when Back can't get past it to its mark, in a group or not.
    #[test]
    fn undo_back_past_a_barrier_is_refused_before_any_step() {
        let cases: [&[&str]; 5] = [&["begin", "mark"], &["mark", "begin"], &["begin"], &["mark"], &[]];
        for modes in cases {
            let mut s = Session::new();
            s.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).unwrap();
            for mode in modes {
                s.execute("undo", &json!({ "mode": mode })).unwrap();
            }
            let group = modes.contains(&"begin");
            s.execute("line", &json!({ "points": [[0, 4], [10, 4]] })).unwrap();
            push_refclose_save_barrier(&mut s);
            s.execute("line", &json!({ "points": [[0, 8], [10, 8]] })).unwrap();
            // A partial edit of a waiting command is one more step above it.
            s.cmdline("line 0,10 10,10").unwrap();
            let marks = s.state().unwrap().undo_marks();

            let err = s.execute("undo", &json!({ "mode": "back" })).expect_err(&format!("{modes:?}")).to_string();
            assert!(err.contains("saved to") && err.contains("site.dxf"), "{err}");
            assert!(s.running.is_some(), "LINE keeps waiting");
            assert_eq!(s.doc().unwrap().model.len(), 4, "{modes:?}");
            let st = s.state().unwrap();
            assert_eq!((st.undo_marks(), st.undo_ctl.group.is_some(), st.redo.len()), (marks, group, 0));
        }
    }

    /// On a full stack the step that ending the waiting command records pushes the oldest one off:
    /// a barrier there is out of the way, so Back goes all the way as it would once LINE has ended.
    #[test]
    fn undo_back_is_not_refused_at_a_barrier_the_pending_step_pushes_off_a_full_stack() {
        let mut s = Session::new();
        push_refclose_save_barrier(&mut s);
        for i in 1..crate::undoctl::MAX_UNDO {
            s.execute("line", &json!({ "points": [[0, i], [10, i]] })).unwrap();
        }
        assert_eq!(s.state().unwrap().undo.len(), crate::undoctl::MAX_UNDO);
        s.cmdline("line 0,-5 10,-5").unwrap();
        assert!(s.running.is_some());

        s.execute("undo", &json!({ "mode": "back" })).unwrap();
        assert!(s.running.is_none());
        assert_eq!(s.doc().unwrap().model.len(), 0);
    }

    /// Back given by a LISP routine is refused as whole as at the command line, with or without
    /// steps of the routine's own above the barrier.
    #[test]
    fn undo_back_in_a_lisp_routine_past_a_barrier_is_refused_before_any_step() {
        let back = r#"(command "UNDO" "Back")"#;
        let edit_and_back = r#"(progn (command "LINE" "0,12" "10,12" "") (command "UNDO" "Back"))"#;
        let cases: [&[&str]; 3] = [&["begin", "mark"], &["mark", "begin"], &["mark"]];
        for modes in cases {
            for (routine, own) in [(back, 0), (edit_and_back, 1)] {
                let mut s = Session::new();
                s.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).unwrap();
                for mode in modes {
                    s.execute("undo", &json!({ "mode": mode })).unwrap();
                }
                push_refclose_save_barrier(&mut s);
                s.execute("line", &json!({ "points": [[0, 8], [10, 8]] })).unwrap();
                let state = |s: &Session| {
                    let st = s.state().unwrap();
                    (st.doc.model.len(), st.undo_marks(), st.undo_ctl.group.is_some(), st.redo.len())
                };
                let before = state(&s);

                s.lisp_eval(routine, false, false, Vec::new()).unwrap();
                assert!(s.log.iter().any(|l| l.contains("saved to") && l.contains("site.dxf")), "{modes:?} {routine}");
                assert_eq!(state(&s), (before.0 + own, before.1, before.2, before.3), "{modes:?} {routine}");
            }
        }
    }

    #[test]
    fn undo_after_refclose_barrier_with_transparent_zoom_over_twisted_dview() {
        let mut s = Session::new();
        s.viewport_px = (1200.0, 800.0);
        s.execute("line", &json!({ "points": [[0, 0], [100, 50]] })).unwrap();
        s.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
        let r = s.execute("mview", &json!({ "p1": [20, 20], "p2": [220, 120] })).unwrap();
        let vp_h = cadcraft_doc::Handle::parse_hex(r["viewports"][0].as_str().unwrap()).unwrap();
        s.execute("mspace", &json!({ "handle": vp_h.hex() })).unwrap();
        push_refclose_save_barrier(&mut s);

        let twist = |s: &Session| match &s.doc().unwrap().entity(vp_h).unwrap().kind {
            cadcraft_doc::EntityKind::Viewport(v) => v.view_twist(),
            _ => panic!("expected viewport"),
        };

        s.cmdline("dview").unwrap();
        s.cmdline("").unwrap();
        s.cmdline("tw").unwrap();
        s.cmdline("30").unwrap();
        s.cmdline("'zoom").unwrap();
        assert!(s.running.is_some() && s.suspended.is_some());
        assert!((twist(&s).to_degrees() - 30.0).abs() < 1e-9);

        assert!(s.undo().unwrap().is_some());
        assert!(s.running.is_none() && s.suspended.is_none());
        assert!(twist(&s).abs() < 1e-9, "undo must cancel 'ZOOM + DVIEW and revert the viewport twist");

        let err = s.undo().unwrap_err().to_string();
        assert!(err.contains("saved to") && err.contains("site.dxf"), "{err}");
    }

    /// U is refused before the waiting command is cancelled. UNDO opens its prompt instead and
    /// refuses a count there (`start_undo_at_refclose_barrier_cancels_waiting_command_and_offers_options`).
    #[test]
    fn start_u_and_undo_refused_by_refclose_barrier_keep_waiting_command_alive() {
        let mut s = Session::new();
        s.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).unwrap();
        push_refclose_save_barrier(&mut s);
        start_copy_at_base_point(&mut s);

        let err = s.start("u").unwrap_err().to_string();
        assert!(err.contains("saved to") && err.contains("site.dxf"), "{err}");
        assert!(s.running.is_some(), "refused start(\"u\") must leave COPY waiting");

        // The waiting COPY command can still complete normally.
        s.cmdline("0,0 5,0 ").unwrap();
        assert!(s.running.is_none(), "COPY completed: {}", s.prompt_text());
        assert_eq!(s.doc().unwrap().model.len(), 2);
    }

    /// UNDO over a waiting command at a REFCLOSE Save barrier cancels it and opens its option
    /// prompt, so the options that undo nothing still work; a count is refused there.
    #[test]
    fn start_undo_at_refclose_barrier_cancels_waiting_command_and_offers_options() {
        let ready = || {
            let mut s = Session::new();
            s.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).unwrap();
            push_refclose_save_barrier(&mut s);
            start_copy_at_base_point(&mut s);
            s.start("undo").unwrap();
            assert_eq!(s.running.as_ref().map(|r| r.id.as_str()), Some("undo"), "UNDO replaced COPY: {}", s.prompt_text());
            s
        };

        let mut s = ready();
        let marks = s.state().unwrap().undo_marks();
        s.cmdline("m").unwrap();
        assert!(s.running.is_none(), "{}", s.prompt_text());
        assert!(s.state().unwrap().undo_marks() > marks, "UNDO Mark set a mark");

        let mut s = ready();
        s.cmdline("c").unwrap();
        s.cmdline("o").unwrap();
        assert!(s.running.is_none(), "{}", s.prompt_text());
        assert_eq!(s.state().unwrap().undo_ctl.control, crate::undoctl::Control::One, "UNDO Control One took effect");

        let mut s = ready();
        let doc = s.doc().unwrap().clone();
        let steps = s.state().unwrap().undo.len();
        s.cmdline("1").unwrap();
        assert!(s.running.is_none(), "{}", s.prompt_text());
        assert_eq!(s.doc().unwrap(), &doc, "a count is refused at the barrier");
        assert_eq!(s.state().unwrap().undo.len(), steps);
    }

    #[test]
    fn start_u_keeps_undo_keyword_route_with_refclose_barrier() {
        let mut s = Session::new();
        s.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).unwrap();
        push_refclose_save_barrier(&mut s);
        s.cmdline("line 0,10 10,10").unwrap();
        assert!(s.running.is_some());
        assert_eq!(s.doc().unwrap().model.len(), 2);

        s.start("u").unwrap();
        assert!(s.running.is_some(), "U keyword route keeps LINE running");
        assert_eq!(s.doc().unwrap().model.len(), 1, "U keyword route takes back LINE's segment");
    }

    /// U is refused before the paused routine is cancelled; UNDO opens its prompt instead.
    #[test]
    fn start_u_and_undo_refused_by_refclose_barrier_keep_paused_lisp_routine_alive() {
        let mut s = Session::new();
        s.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).unwrap();
        s.lisp_eval(r#"(defun *error* (msg) (command "LINE" "0,5" "10,5" ""))"#, false, true, Vec::new()).unwrap();
        push_refclose_save_barrier(&mut s);
        let entities_before = s.doc().unwrap().model.len();
        s.lisp_eval(r#"(command "COPY" "L" "" pause)"#, false, false, Vec::new()).unwrap();
        assert!(s.running.is_some() && s.lisp_running());

        let err = s.start("u").unwrap_err().to_string();
        assert!(err.contains("saved to") && err.contains("site.dxf"), "{err}");
        assert!(s.running.is_some(), "refused start(\"u\") must keep COPY waiting");
        assert!(s.lisp_running(), "refused start(\"u\") must not abort the paused LISP routine");
        assert_eq!(s.doc().unwrap().model.len(), entities_before, "refused start(\"u\") must not run *error*");
    }

    #[test]
    fn start_history_refuses_when_error_handler_switches_drawing_during_cancellation() {
        for (command, redo) in [("u", false), ("undo", false), ("redo", true), ("mredo", true)] {
            let (mut s, b) = two_drawings_with_switching_error_handler(redo);
            let b_doc = s.docs[b].doc.clone();
            let b_undo = s.docs[b].undo.len();
            let b_redo = s.docs[b].redo.len();
            assert!(if redo { b_redo > 0 } else { b_undo > 0 });

            let err = s.start(command).unwrap_err().to_string();
            assert!(err.contains("drawing changed") && err.contains("refused"), "{command}: {err}");
            assert_eq!(s.active, b, "{command}: the *error* handler switched the active drawing");
            assert!(s.running.is_none(), "{command}: refused start must not launch a command in drawing B");
            assert_eq!(s.docs[b].undo.len(), b_undo, "{command} must leave drawing B's undo stack alone");
            assert_eq!(s.docs[b].redo.len(), b_redo, "{command} must leave drawing B's redo stack alone");
            assert_eq!(&*s.docs[b].doc, &*b_doc, "{command} must leave drawing B as it was");
        }
    }

    #[test]
    fn execute_undo_revalidates_control_changed_by_error_handler_during_cancellation() {
        for (control_kw, expected, params, expected_err) in [
            ("_N", crate::undoctl::Control::None, json!({ "mode": "mark" }), "needs UNDO Control All"),
            ("_O", crate::undoctl::Control::One, json!({ "mode": "mark" }), "needs UNDO Control All"),
            ("_N", crate::undoctl::Control::None, json!({}), "UNDO Control None"),
        ] {
            let mut s = Session::new();
            s.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).unwrap();
            let entities_before = s.doc().unwrap().model.len();
            let handler = format!(r#"(defun *error* (msg) (command "_.UNDO" "_C" "{control_kw}"))"#);
            s.lisp_eval(&handler, false, true, Vec::new()).unwrap();
            s.lisp_eval(r#"(command "COPY" "L" "" pause)"#, false, false, Vec::new()).unwrap();
            assert!(s.running.is_some() && s.lisp_waiting(), "COPY waits: {}", s.prompt_text());

            let err = s.execute("undo", &params).unwrap_err().to_string();
            assert!(err.contains(expected_err), "{control_kw} / {params}: {err}");
            let st = s.state().unwrap();
            assert_eq!(st.undo_ctl.control, expected, "{control_kw} / {params}: *error* changed UNDO Control");
            assert_eq!(st.undo_marks(), 0, "{control_kw} / {params}: refused UNDO Mark must not record a mark");
            assert_eq!(st.doc.model.len(), entities_before, "{control_kw} / {params}: refused UNDO must not undo edits");
        }
    }

    #[test]
    fn will_record_viewport_edit_tracks_dview_captured_target_handle() {
        let mut s = Session::new();
        s.viewport_px = (1200.0, 800.0);
        s.execute("line", &json!({ "points": [[0, 0], [100, 50]] })).unwrap();
        s.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
        let r1 = s.execute("mview", &json!({ "p1": [20, 20], "p2": [100, 120] })).unwrap();
        let r2 = s.execute("mview", &json!({ "p1": [120, 20], "p2": [220, 120] })).unwrap();
        let vp1 = cadcraft_doc::Handle::parse_hex(r1["viewports"][0].as_str().unwrap()).unwrap();
        let vp2 = cadcraft_doc::Handle::parse_hex(r2["viewports"][0].as_str().unwrap()).unwrap();
        s.execute("mspace", &json!({ "handle": vp1.hex() })).unwrap();
        push_refclose_save_barrier(&mut s);

        s.cmdline("dview").unwrap();
        s.cmdline("").unwrap();
        s.cmdline("tw").unwrap();
        s.cmdline("30").unwrap();
        // Switch the active viewport to vp2 while DVIEW stays open targeting vp1.
        s.state_mut().unwrap().mspace = Some(vp2);

        assert!(s.undo().unwrap().is_some(), "DVIEW still records vp1's twist even after active viewport changed");
        assert!(s.running.is_none());
        let vp1_twist = match &s.doc().unwrap().entity(vp1).unwrap().kind {
            cadcraft_doc::EntityKind::Viewport(v) => v.view_twist(),
            _ => panic!("expected viewport"),
        };
        assert!(vp1_twist.abs() < 1e-9);
    }
}
