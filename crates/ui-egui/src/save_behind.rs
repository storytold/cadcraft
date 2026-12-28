//! A user's save of a large drawing, written while the window stays usable (#1078). The engine
//! writes the file on a worker thread ([`cadcraft_engine::Session::save_behind`]); each frame asks
//! whether it is done, and says so in the status bar. What has to wait for the file goes on once it
//! is there: closing the drawing, quitting, and a second save of what was edited since.

use egui::Context;
use serde_json::{Value, json};

use crate::CadApp;

/// What goes on once the save under way is over.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Then {
    /// Save this drawing (by [`cadcraft_engine::DocState::uid`]), which was edited since.
    Save(u64),
    Close(Vec<u64>),
    Quit,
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
        {
            self.once_saved(Then::Save(uid));
        }
        self.say_saving();
        true
    }

    /// Leave `then` for when the file being written is there. Returns whether one is being
    /// written; if not, the caller goes on now. Closing and quitting ask about unsaved changes
    /// themselves, so they replace a save that waits.
    pub(crate) fn once_saved(&mut self, then: Then) -> bool {
        if self.session.saving().is_none() {
            return false;
        }
        if self.then.as_ref().is_none_or(|t| matches!(t, Then::Save(_))) || then == Then::Quit {
            self.then = Some(then);
        }
        self.say_saving();
        true
    }

    /// Wait for the file being written, if one is. What its save came to.
    pub(crate) fn wait_for_save(&mut self) -> Option<Result<Value, String>> {
        self.session.saving()?;
        self.session.finish_save();
        self.session.take_finished_save().map(|f| f.result.map_err(|e| e.to_string()))
    }

    /// Take in a save that has finished, and go on with what waited for it. Every frame.
    pub(crate) fn save_tick(&mut self, ctx: &Context) {
        let mut saved = true;
        if let Some(f) = self.session.take_finished_save() {
            saved = f.result.is_ok();
            self.set_status(match f.result {
                Ok(_) => crate::tf!("Saved {name}", name = file_name(&f.path)),
                Err(e) => e.to_string(),
            });
        }
        if self.session.saving().is_some() {
            if self.status.as_ref().is_none_or(|(_, at)| crate::now_ms() - at > 4000.0) {
                self.say_saving();
            }
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
            return;
        }
        match self.then.take() {
            None => {}
            // A save that failed is tried again: by now it can ask about what it found.
            Some(Then::Save(uid)) => match self.session.docs.iter().find(|d| d.uid == uid).map(|d| d.title.clone()) {
                Some(_) if self.session.state().is_ok_and(|st| st.uid == uid) => {
                    let _ = self.run("qsave", Value::Null);
                }
                Some(name) => self.session.echo(crate::tf!("{name} has changes made after it was saved. Save it again to keep them.", name = name)),
                None => {}
            },
            // A drawing that could not be saved stays open, with the reason in the status bar.
            Some(Then::Close(uids)) if saved => self.begin_close(uids),
            Some(Then::Quit) if saved || self.quit_confirmed => {
                self.quit_requested = true;
                ctx.request_repaint();
            }
            Some(_) => {}
        }
    }

    /// Save the active drawing to the file it has: QSAVE without questions.
    pub(crate) fn user_save_now(&mut self, overwrite: bool) -> Result<Value, String> {
        self.user_save("qsave", &if overwrite { json!({ "overwrite": true }) } else { json!({}) })
    }
}
