//! A user's save of a large drawing, written while the window stays usable (#1078). The engine
//! writes the file on a worker thread ([`cadcraft_engine::Session::save_behind`]); each frame asks
//! whether it is done, and says so in the status bar. What has to wait for the file goes on once it
//! is there: closing the drawing, quitting, and a second save of what was edited since.

use cadcraft_engine::cmd::file::Finished;
use egui::Context;
use serde_json::{Value, json};

use crate::CadApp;

/// What goes on once the save under way is over.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Then {
    Close(Vec<u64>),
    Quit,
}

/// What waits for the save under way.
#[derive(Debug, Default)]
pub(crate) struct After {
    /// Drawings (by [`cadcraft_engine::DocState::uid`]) to be saved once more: they were edited
    /// after the file being written was started. Each is saved when it is the active one, as its
    /// save can have something to ask.
    saves: Vec<u64>,
    then: Option<Then>,
}

/// Whether `name`, as typed or as a menu has it, is QSAVE.
pub(crate) fn is_qsave(name: &str) -> bool {
    cadcraft_engine::cmd::resolve_alias(name.trim_start_matches(['_', '.'])) == "qsave"
}

fn file_name(path: &str) -> String {
    std::path::Path::new(path).file_name().map_or_else(|| path.to_string(), |n| n.to_string_lossy().into_owned())
}

impl CadApp {
    /// Run the save `id` as a user's: a large drawing is still being written when this returns.
    /// An error is returned only, as [`cadcraft_engine::Session::execute`] does.
    pub(crate) fn start_user_save(&mut self, id: &str, params: &Value) -> Result<Value, String> {
        self.sync_bars();
        let r = self.session.save_behind(id, params).map_err(|e| e.to_string());
        self.sync_bars();
        self.say_saving();
        r
    }

    /// [`Self::start_user_save`], with an error said on the command line, as [`CadApp::run`] does.
    pub(crate) fn user_save(&mut self, id: &str, params: &Value) -> Result<Value, String> {
        self.start_user_save(id, params).inspect_err(|e| self.session.echo(e.clone()))
    }

    fn say_saving(&mut self) {
        if let Some(name) = self.session.saving().map(|(_, path)| file_name(path)) {
            self.set_status(crate::tf!("Saving {name}...", name = name));
        }
    }

    /// Save pressed while a file is still being written: one more save follows if this drawing has
    /// changes that file lacks. Returns whether a file is being written.
    pub(crate) fn save_again_later(&mut self) -> bool {
        if self.session.saving().is_none() {
            return false;
        }
        if !self.session.saving_has_all()
            && let Ok(uid) = self.session.state().map(|st| st.uid)
            && !self.after_save.saves.contains(&uid)
        {
            self.after_save.saves.push(uid);
        }
        self.say_saving();
        true
    }

    /// Leave `then` for when the file being written is there. Returns whether one is being
    /// written; if not, the caller goes on now. Closing and quitting ask about unsaved changes
    /// themselves, so they replace the saves that wait.
    pub(crate) fn once_saved(&mut self, then: Then) -> bool {
        if self.session.saving().is_none() {
            return false;
        }
        let after = &mut self.after_save;
        match (&mut after.then, then) {
            (Some(Then::Quit), _) => {}
            (Some(Then::Close(all)), Then::Close(uids)) => {
                after.saves.retain(|uid| !uids.contains(uid));
                all.extend(uids.into_iter().filter(|uid| !all.contains(uid)).collect::<Vec<_>>());
            }
            (_, then) => {
                match &then {
                    Then::Close(uids) => after.saves.retain(|uid| !uids.contains(uid)),
                    Then::Quit => after.saves.clear(),
                }
                after.then = Some(then);
            }
        }
        self.say_saving();
        true
    }

    /// Wait for the file being written, if one is. What its save came to.
    pub(crate) fn wait_for_save(&mut self) -> Option<Result<Value, String>> {
        self.session.saving()?;
        self.session.finish_save();
        let f = self.session.take_finished_save()?;
        self.over(&f);
        Some(f.result.map_err(|e| e.to_string()))
    }

    /// Say what a save came to. One to another file that failed takes the save that waits for it
    /// along: the drawing still belongs to the file it had, and that is not where the user wanted
    /// the later changes.
    fn over(&mut self, f: &Finished) {
        self.set_status(match &f.result {
            Ok(_) => crate::tf!("Saved {name}", name = file_name(&f.path)),
            Err(e) => e.to_string(),
        });
        if f.result.is_err() && self.session.docs.iter().any(|d| d.uid == f.uid && d.path.as_deref() != Some(f.path.as_str())) {
            self.after_save.saves.retain(|uid| *uid != f.uid);
        }
    }

    /// Take in a save that has finished, and go on with what waited for it. Every frame.
    pub(crate) fn save_tick(&mut self, ctx: &Context) {
        let mut saved = true;
        if let Some(f) = self.session.take_finished_save() {
            saved = f.result.is_ok();
            self.over(&f);
            self.say_saves_waiting();
        }
        if self.session.saving().is_some() {
            if self.status.as_ref().is_none_or(|(_, at)| crate::now_ms() - at > 4000.0) {
                self.say_saving();
            }
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
            return;
        }
        match self.after_save.then.take() {
            None => {
                let _ = self.save_waiting();
            }
            // A drawing that could not be saved stays open, with the reason in the status bar.
            Some(Then::Close(uids)) if saved => self.begin_close(uids),
            Some(Then::Quit) if saved || self.quit_confirmed => {
                self.quit_requested = true;
                ctx.request_repaint();
            }
            Some(_) => {}
        }
    }

    /// Save the active drawing if its save waits: also after one to its own file that failed, as by
    /// now it can ask about what it found. `None` when none waits.
    fn save_waiting(&mut self) -> Option<Result<Value, String>> {
        if self.after_save.saves.is_empty() {
            return None;
        }
        let open: Vec<u64> = self.session.docs.iter().map(|d| d.uid).collect();
        self.after_save.saves.retain(|uid| open.contains(uid));
        let uid = self.session.state().ok()?.uid;
        let at = self.after_save.saves.iter().position(|u| *u == uid)?;
        self.after_save.saves.remove(at);
        // Undone, or saved by another route, meanwhile.
        if !self.session.state().is_ok_and(|st| st.is_dirty()) {
            return None;
        }
        Some(if self.session.state().is_ok_and(|st| st.path.is_some()) { self.save_checked() } else { self.run("qsave", Value::Null) })
    }

    /// Say which drawings are saved later, being not the active one now.
    fn say_saves_waiting(&mut self) {
        let active = self.session.state().ok().map(|st| st.uid);
        let waiting = |d: &&cadcraft_engine::DocState| Some(d.uid) != active && self.after_save.saves.contains(&d.uid);
        let names: Vec<String> = self.session.docs.iter().filter(waiting).map(|d| d.title.clone()).collect();
        for name in names {
            self.session.echo(crate::tf!("{name} has changes made after it was saved. They are saved when you go back to it.", name = name));
        }
    }

    /// Record QSAVE typed or given from a menu as the command it is, for the history and for Enter
    /// to repeat, as when the engine starts it. A command that is running goes on.
    pub(crate) fn note_qsave(&mut self, name: &str) {
        if is_qsave(name) && !self.file_providers.enabled() && self.session.state().is_ok_and(|st| st.path.is_some()) {
            self.session.note_user_command("qsave");
        }
    }

    /// A user's save of a drawing that has a file: what it would lose and a file another program
    /// changed are asked about first.
    pub(crate) fn save_checked(&mut self) -> Result<Value, String> {
        if self.save_again_later() || self.hold_lossy_save() {
            return Ok(Value::Null);
        }
        if let Some(path) = self.session.state().ok().and_then(|st| st.path.clone())
            && self.hold_changed_save(&path, crate::save_changed::Save::Qsave)
        {
            return Ok(Value::Null);
        }
        self.user_save_now(false)
    }

    /// The saves under way and waiting, to tell afterwards whether a typed line started one.
    pub(crate) fn save_mark(&self) -> (Option<(u64, String)>, Vec<u64>) {
        (self.session.saving().map(|(uid, path)| (uid, path.to_string())), self.after_save.saves.clone())
    }

    /// Wait until the file a typed line had written since `before` is there, for a caller that
    /// reads it next. The error of a save that failed.
    pub(crate) fn finish_typed_save(&mut self, before: &(Option<(u64, String)>, Vec<u64>)) -> Option<String> {
        if self.save_mark() == *before {
            return None;
        }
        let mut error = None;
        loop {
            if let Some(r) = self.wait_for_save() {
                error = r.err();
            }
            match self.save_waiting() {
                None => return error,
                Some(r) => error = r.err(),
            }
        }
    }

    /// Save the active drawing to the file it has: QSAVE without questions.
    pub(crate) fn user_save_now(&mut self, overwrite: bool) -> Result<Value, String> {
        self.user_save("qsave", &if overwrite { json!({ "overwrite": true }) } else { json!({}) })
    }
}
