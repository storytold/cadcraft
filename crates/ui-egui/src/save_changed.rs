//! Asking before a save replaces a drawing file that another program changed. The engine refuses
//! to save over the drawing's own file when it no longer holds what was opened or last saved here
//! (`cadcraft_engine::cmd::file::on_disk`), and automation passes `overwrite: true` to save anyway.
//! A user has no way to pass that, so a user's save asks instead: File ▸ Save, its shortcut or
//! typed QSAVE, Save As onto the drawing's own file, Save in the close prompt, and Save Anyway in
//! the lossy-save warning ([`crate::save_loss`], which asks first). The choices are Save As... /
//! Cancel / Overwrite. The answer covers that one save to the file the question names: the next
//! save compares again, and Overwrite saves nothing if the drawing's file changed meanwhile.
//!
//! Save in the close prompt stops closing while this asks, as it does for the lossy-save warning:
//! the drawing stays open with its changes, and closing again after the answer goes on.
//!
//! Programmatic saves (`engine.execute`, the control channel, MCP, scripts) never ask: they get the
//! engine's refusal, which says how to save anyway.

use egui::{RichText, vec2};
use serde_json::{Value, json};

use cadcraft_engine::cmd::file::on_disk;
use cadcraft_engine::disk_stamp::OnDisk;

use crate::CadApp;
use crate::theme::Tokens;

/// The user's answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    /// Save the drawing over the file anyway.
    Overwrite,
    /// Pick another file: the drawing goes there and the changed file stays.
    SaveAs,
    Cancel,
}

/// The save to repeat with `overwrite: true` if the user says so.
#[derive(Clone, Debug, PartialEq)]
pub enum Save {
    Qsave,
    /// SAVEAS with these parameters (the path picked, the version and format chosen).
    SaveAs(Value),
}

/// A save held back until the user answers.
#[derive(Clone, Debug, PartialEq)]
pub struct Pending {
    uid: u64,
    path: String,
    /// Why the file could not be read to compare. `None`: it holds something else.
    unchecked: Option<String>,
    save: Save,
}

impl Pending {
    /// The file the save would replace.
    pub fn path(&self) -> &str {
        &self.path
    }

    /// Whether the file could not be read to compare, so it may or may not have changed.
    pub fn unchecked(&self) -> bool {
        self.unchecked.is_some()
    }
}

impl CadApp {
    /// Hold a user's save of the active drawing to `path` if the file there changed on disk (or
    /// can't be read to tell), and ask. Returns whether it was held.
    pub fn hold_changed_save(&mut self, path: &str, save: Save) -> bool {
        let Ok(uid) = self.session.state().map(|st| st.uid) else { return false };
        let unchecked = match on_disk(&self.session, path) {
            OnDisk::Same => return false,
            OnDisk::Changed => None,
            OnDisk::Unchecked(why) => Some(why),
        };
        self.save_changed = Some(Pending { uid, path: path.to_string(), unchecked, save });
        true
    }

    /// Answer the open question (no-op without one).
    pub fn answer_save_changed(&mut self, choice: Choice) {
        let Some(Pending { uid, path, save, .. }) = self.save_changed.take() else { return };
        // The drawing can go away, or stop being the active one, while the question is up.
        let i = self.session.docs.iter().position(|d| d.uid == uid);
        match (choice, i) {
            (Choice::Cancel, _) | (_, None) => self.session.echo(crate::tf!("Save cancelled: {path} was not changed.", path = path)),
            (Choice::SaveAs, Some(i)) => {
                self.activate_doc(i);
                let _ = self.run("ui.saveas", Value::Null);
            }
            (Choice::Overwrite, Some(i)) => {
                self.activate_doc(i);
                let _ = match save {
                    Save::Qsave => {
                        // QSAVE writes to the drawing's file as it is now. A save under another name
                        // while the question was up (the control channel, a script) moved it, and
                        // the answer was about the file the question named: save nothing.
                        let now = self.session.state().ok().and_then(|st| st.path.clone());
                        if now.as_deref() != Some(path.as_str()) {
                            self.session.echo(crate::tf!(
                                "Save cancelled: the drawing is no longer saved to {path}. Save again to check the file it uses now.",
                                path = path
                            ));
                            return;
                        }
                        self.run("qsave", json!({ "overwrite": true }))
                    }
                    // SAVEAS names its file: Overwrite writes there and nowhere else.
                    Save::SaveAs(mut params) => {
                        params["overwrite"] = Value::Bool(true);
                        self.run("saveas", params)
                    }
                };
            }
        }
    }
}

/// The question, while a save waits for an answer. Cancel is what Escape does.
pub fn prompt(app: &mut CadApp, ctx: &egui::Context) {
    let Some(pending) = app.save_changed.clone() else { return };
    // A DCL form that opened while this was up owns the input: this waits behind it, unanswered.
    if app.session.dialog_active() {
        return;
    }
    let t = Tokens::get();
    let path = std::path::Path::new(pending.path());
    let file = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| pending.path().to_string());
    let mut choice = None;
    crate::modal::instant(ctx, egui::Id::unique("cc_save_changed_prompt")).show(ctx, |ui| {
        ui.set_width(420.0);
        match &pending.unchecked {
            None => {
                ui.label(RichText::new(crate::tf!("{name} changed on disk", name = file)).strong());
                ui.add_space(4.0);
                ui.label(crate::tl!(
                    "Another program or person saved this file after you opened it. Overwrite replaces their changes with this drawing."
                ));
            }
            Some(why) => {
                ui.label(RichText::new(crate::tf!("{name} could not be checked", name = file)).strong());
                ui.add_space(4.0);
                ui.label(crate::tf!(
                    "The file could not be read to check whether someone else saved it ({reason}). Overwrite may replace their changes.",
                    reason = why
                ));
            }
        }
        ui.label(
            RichText::new(crate::tl!("Save As keeps both: this drawing goes to a new file and the file on disk stays as it is.")).color(t.text_dim),
        );
        ui.add_space(10.0);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let size = vec2(96.0, 22.0);
            let save_as = ui.add(egui::Button::new(RichText::new(crate::tl!("Save As...")).color(t.text)).fill(t.accent).min_size(size));
            if save_as.clicked() {
                choice = Some(Choice::SaveAs);
            }
            if ui.add(egui::Button::new(crate::tl!("Cancel")).min_size(size)).clicked() {
                choice = Some(Choice::Cancel);
            }
            if ui.add(egui::Button::new(crate::tl!("Overwrite")).min_size(size)).clicked() {
                choice = Some(Choice::Overwrite);
            }
        });
        if crate::framework::escape_pressed(ui.ctx()) {
            choice = Some(Choice::Cancel);
        }
    });
    if let Some(c) = choice {
        app.answer_save_changed(c);
        ctx.request_repaint();
    }
}
