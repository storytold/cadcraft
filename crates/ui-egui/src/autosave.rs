//! Autosave and Drawing Recovery in the app. The engine decides what to write and writes it
//! ([`cadcraft_engine::autosave`]); this runs it every frame, keeps SAVETIME, SAVEFILEPATH and ISAVEBAK with
//! the preferences, and shows the Drawing Recovery list after a crash: each autosaved drawing can
//! be opened (as an unsaved copy) or discarded. On the web there is no autosave yet.

use cadcraft_engine::autosave::{self, Recoverable};
use craft::behavior::ColumnWidth;
use craft::ui::buttons::Button;
use craft::ui::contract::{Bind, Props, Show, ShowContainer};
use craft::ui::dialog::{Dialog, RecoveryAnswer};
use craft::ui::display::{Shade, Text};
use craft::ui::layout_components::Grid;
use craft::ui::sections::{DialogRole, FooterButton, Section};
use craft::ui::style::TypeRole;
use serde_json::{Value, json};

use crate::CadApp;

/// The host storage key for [`prefs_json`].
pub const PREFS_KEY: &str = "cadcraft.autosave";

/// SAVETIME, SAVEFILEPATH and ISAVEBAK as JSON for the host's storage.
pub fn prefs_json() -> String {
    json!({ "savetime": autosave::savetime(), "saveFilePath": autosave::savefilepath(), "backup": autosave::isavebak() }).to_string()
}

/// Restore what [`prefs_json`] saved; malformed values are ignored.
pub fn load_prefs(json: &str) {
    let Ok(v) = serde_json::from_str::<Value>(json) else { return };
    if let Some(m) = v.get("savetime").and_then(Value::as_u64) {
        autosave::set_savetime(u32::try_from(m).unwrap_or(autosave::MAX_SAVETIME));
    }
    if let Some(p) = v.get("saveFilePath").and_then(Value::as_str) {
        autosave::set_savefilepath(p);
    }
    if let Some(b) = v.get("backup").and_then(Value::as_bool) {
        autosave::set_isavebak(b);
    }
}

/// What the autosave failure notice says (see [`failure_notice`]).
#[derive(Clone, Debug, PartialEq)]
pub struct AutosaveNotice {
    /// The drawings it has told the user about. Another drawing's failure is news, even after
    /// the notice was dismissed.
    pub reported: std::collections::BTreeSet<u64>,
    pub message: String,
    /// The user closed it. The failure stays recorded so the notice doesn't come back on every
    /// retry; it does for the next failure after a write has worked.
    pub dismissed: bool,
}

/// What the GPU error notice says (see [`gpu_notice`]).
#[derive(Clone, Debug, PartialEq)]
pub struct GpuNotice {
    pub fault: crate::gpu::GpuFault,
    /// Drawings autosaved because of it (0: nothing unsaved, or autosave is off).
    pub autosaved: usize,
}

/// Drawing Recovery: autosave files left behind by an app that stopped, listed once at start.
#[derive(Clone, Debug, Default)]
pub struct Recovery {
    pub items: Vec<Recoverable>,
}

impl CadApp {
    /// Turn autosave on (desktop). Files go to SAVEFILEPATH, or to `default_dir` when it isn't
    /// set; files a crashed app left there are listed for Drawing Recovery.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn enable_autosave(&mut self, default_dir: &std::path::Path) {
        if autosave::savefilepath().is_empty() {
            autosave::set_savefilepath(&default_dir.to_string_lossy());
        }
        let saver = autosave::Autosaver::new(autosave::instance_id());
        let dir = std::path::PathBuf::from(autosave::savefilepath());
        autosave::prune_locks(&dir);
        self.recovery.items = autosave::recoverable(&dir, &saver.instance);
        self.autosave = Some(saver);
    }

    /// Open recovery item `i` as an unsaved copy. Its autosave file stays until that drawing is
    /// saved or closed, so a second crash doesn't lose it.
    pub fn recover_item(&mut self, i: usize) -> Result<(), String> {
        let item = self.recovery.items.get(i).cloned().ok_or("no such recovery file")?;
        let r = self.run("recover", json!({ "path": item.path, "copy": true, "title": item.drawing }))?;
        self.recovery.items.remove(i);
        if let (Some(saver), Some(uid)) = (&mut self.autosave, r.get("uid").and_then(Value::as_u64)) {
            saver.adopt(&self.session, uid, &item.path);
        }
        self.ui.start_tab = false;
        // Fitted on the first frame, unless it opened on a view of its own or RECOVER already
        // found it too large for a view.
        let flag = |k: &str| r.get(k).and_then(Value::as_bool).unwrap_or(false);
        self.canvas.zoom_pending = !flag("saved_view") && !flag("view_refused");
        Ok(())
    }

    /// Delete recovery item `i`'s file.
    pub fn discard_item(&mut self, i: usize) {
        if i < self.recovery.items.len() {
            let _item = self.recovery.items.remove(i);
            #[cfg(not(target_arch = "wasm32"))]
            autosave::discard(&_item.path);
        }
    }

    /// Every frame: autosave what is due and keep the drawing locks, and wake up when the next
    /// autosave or lock heartbeat is.
    pub fn autosave_tick(&mut self, _ctx: &egui::Context) {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(wait) = self.autosave.as_mut().and_then(|s| s.tick(&self.session)) {
            _ctx.request_repaint_after(wait);
        }
        // A drawing someone else has open (its lock, `cadcraft_engine::drawlock`): say so.
        #[cfg(not(target_arch = "wasm32"))]
        for note in self.autosave.as_mut().map(|s| s.take_lock_notes()).unwrap_or_default() {
            self.session.echo(note.clone());
            self.set_status(note);
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            // A write that fails while the app is idle must still reach the notice.
            if self.autosave.as_ref().is_some_and(cadcraft_engine::autosave::Autosaver::results_pending) {
                _ctx.request_repaint_after(std::time::Duration::from_secs(1));
            }
            self.note_autosave_failure(_ctx);
        }
    }

    /// Keep [`Self::autosave_notice`] in step with autosave: a new failure is said once at the
    /// command line and shown until it is dismissed or a write works.
    #[cfg(not(target_arch = "wasm32"))]
    fn note_autosave_failure(&mut self, ctx: &egui::Context) {
        let failures: Vec<(u64, String)> = self.autosave.iter().flat_map(|s| s.failures()).map(|(uid, why)| (uid, why.to_string())).collect();
        if failures.is_empty() {
            self.autosave_notice = None;
            return;
        }
        let notice =
            self.autosave_notice.get_or_insert_with(|| AutosaveNotice { reported: Default::default(), message: String::new(), dismissed: false });
        notice.reported.retain(|uid| failures.iter().any(|(failed, _)| failed == uid));
        for (uid, message) in &failures {
            if notice.reported.insert(*uid) {
                self.session.echo(format!("Autosave failed: {message}"));
                notice.message.clone_from(message);
                notice.dismissed = false;
                ctx.request_repaint();
            }
        }
        // The drawing it names recovered while another still fails.
        if let Some((_, message)) = failures.first().filter(|_| !failures.iter().any(|(_, m)| *m == notice.message)) {
            notice.message.clone_from(message);
        }
    }

    /// Every frame: after a GPU error or device loss, autosave unsaved drawings at once (the
    /// session may not survive it) and show [`gpu_notice`].
    pub fn gpu_fault_tick(&mut self, ctx: &egui::Context) {
        let Some(fault) = self.gpu_faults.take() else { return };
        #[cfg(not(target_arch = "wasm32"))]
        let saved = self.autosave.as_mut().map_or(0, |a| a.save_now(&self.session));
        #[cfg(target_arch = "wasm32")]
        let saved = 0;
        let autosaved = self.gpu_notice.as_ref().map_or(0, |n| n.autosaved) + saved;
        self.gpu_notice = Some(GpuNotice { fault, autosaved });
        ctx.request_repaint();
    }

    /// The app closes normally: this app's autosave files are not needed any more.
    pub fn shutdown_autosave(&mut self) {
        // After the interface gave up, the recovery copies are all that's left of the work.
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(s) = self.autosave.as_mut().filter(|_| !self.fault.broken) {
            s.shutdown();
        }
    }
}

/// `secs` since 1970 as `YYYY-MM-DD HH:MM` (UTC). Past chrono's year 262143 range the proleptic
/// Gregorian date is kept via the 400-year cycle rather than falling back to the epoch.
pub(crate) fn utc(secs: u64) -> String {
    let (h, m) = ((secs % 86_400) / 3600, (secs % 3600) / 60);
    let (y, mo, d) = civil_from_days(secs / 86_400);
    // `{y:04}` rather than `%Y`, which writes a `+` before years past 9999.
    format!("{y:04}-{mo:02}-{d:02} {h:02}:{m:02}")
}

/// Days since 1970-01-01 → proleptic Gregorian (year, month, day).
///
/// A recovery file's mtime can in principle land past `NaiveDate`'s ±262143-year range; the old
/// hand-rolled converter still produced a date there, so falling back to the epoch would change
/// the shown time. The Gregorian calendar repeats every 400 years (146_097 days), so chrono
/// converts the day within one cycle and whole cycles go back into the year (an `i128`, then
/// saturated into `i64`), keeping chrono as the only calendar logic and reproducing the old
/// result exactly. 1970-01-01 is `num_days_from_ce` 719_163.
fn civil_from_days(days: u64) -> (i64, u32, u32) {
    use chrono::Datelike;
    let (cycles, rest) = (days / 146_097, days % 146_097);
    // `rest + 719_163` is 719_163..865_259, always a valid CE day.
    match i32::try_from(rest + 719_163).ok().and_then(chrono::NaiveDate::from_num_days_from_ce_opt) {
        Some(d) => {
            let y = i128::from(d.year()) + i128::from(cycles) * 400;
            (i64::try_from(y).unwrap_or(i64::MAX), d.month(), d.day())
        }
        None => (1970, 1, 1), // unreachable
    }
}

/// The Drawing Recovery window, while autosave files from a crash are waiting.
pub fn show(app: &mut CadApp, ui: &mut egui::Ui) {
    if app.recovery.items.is_empty() {
        return;
    }
    let mut selected = None;
    let later = FooterButton::new(crate::tl!("Later"), DialogRole::Cancel).tooltip(crate::tl!("Keep the files and ask again next time"));
    let shown =
        Dialog::prompt(crate::tl!("Drawing Recovery")).id_salt("cc_drawing_recovery").opened(Bind::given(true)).buttons([later]).show(ui, |ui, _| {
            Text::new(crate::tl!("CADCraft did not close normally. These drawings were autosaved:")).show(ui);
            Grid::new(&[ColumnWidth::Content; 4]).show(ui, |ui, _| {
                for (i, item) in app.recovery.items.iter().enumerate() {
                    Text::new(item.drawing.clone()).show(ui);
                    Text::new(crate::tf!("{date} UTC · {size} KB", date = utc(item.modified), size = item.bytes.div_ceil(1024)))
                        .shade(Shade::Muted)
                        .show(ui);
                    for (label, action) in [(crate::tl!("Open"), RecoveryAnswer::Recover), (crate::tl!("Discard"), RecoveryAnswer::Discard)] {
                        if Button::new(label).id_salt((label, item.path.as_str())).description(item.drawing.clone()).show(ui).clicked() {
                            selected = Some((i, action));
                        }
                    }
                }
            });
            Text::new(crate::tl!("Opened drawings have no file name: save them to keep them.")).shade(Shade::Muted).show(ui);
        });
    match selected {
        Some((i, RecoveryAnswer::Recover)) => {
            if let Err(e) = app.recover_item(i) {
                app.set_status(e);
            }
        }
        Some((i, RecoveryAnswer::Discard)) => app.discard_item(i),
        _ if shown.output.closed.is_some() => app.recovery.items.clear(),
        _ => return,
    }
    ui.ctx().request_repaint();
}

/// The notice after a GPU error or device loss. The drawing stays usable while the device works.
pub fn gpu_notice(app: &mut CadApp, ctx: &egui::Context) {
    let Some(n) = &app.gpu_notice else { return };
    let dismiss = crate::modal::notice(ctx, app.canvas.rect, "cc_gpu_notice", crate::tl!("Graphics error"), |ui| {
        let message = if n.fault.lost {
            crate::tl!(
                "The graphics device stopped working (a driver reset or a GPU that stopped responding). CADCraft can't draw again until it restarts."
            )
            .to_string()
        } else if n.fault.errors == 1 {
            crate::tl!("The graphics driver reported an error. CADCraft kept running, but the drawing may not display correctly.").to_string()
        } else {
            crate::tf!(
                "The graphics driver reported an error ({count} times). CADCraft kept running, but the drawing may not display correctly.",
                count = n.fault.errors
            )
        };
        Text::new(message).show(ui);
        let saved = match n.autosaved {
            0 => crate::tl!("Nothing needed autosaving.").to_string(),
            1 => crate::tl!("A recovery copy of the open drawing with unsaved changes was autosaved.").to_string(),
            k => crate::tf!("Recovery copies of {count} drawings with unsaved changes were autosaved.", count = k),
        };
        Text::new(saved).show(ui);
        Text::new(crate::tl!("Save your work and restart CADCraft. Recovery copies are offered at the next start if needed."))
            .role(TypeRole::BodyStrong)
            .show(ui);
        details(ui, &n.fault.message);
    });
    if dismiss {
        app.gpu_notice = None;
    }
}

/// The notice that autosave isn't working, so unsaved changes have no recovery copy.
pub fn failure_notice(app: &mut CadApp, ctx: &egui::Context) {
    let Some(n) = app.autosave_notice.as_mut().filter(|n| !n.dismissed) else { return };
    n.dismissed = crate::modal::notice(ctx, app.canvas.rect, "cc_autosave_notice", crate::tl!("Autosave failed"), |ui| {
        Text::new(crate::tl!("CADCraft could not write a recovery copy, so recent changes would be lost if the app stopped now.")).show(ui);
        Text::new(crate::tl!("Save your work. Autosave tries again after the SAVETIME interval; its folder is in Options."))
            .role(TypeRole::BodyStrong)
            .show(ui);
        details(ui, &n.message);
    });
}

fn details(ui: &mut egui::Ui, message: &str) {
    Section::new(crate::tl!("Details")).initially_open(false).show(ui, |ui, _| {
        Text::new(message.to_owned()).shade(Shade::Muted).role(TypeRole::Mono).show(ui);
    });
}

#[cfg(test)]
mod tests {
    #[test]
    fn utc_dates() {
        assert_eq!(super::utc(0), "1970-01-01 00:00");
        assert_eq!(super::utc(951_782_400 + 3_660), "2000-02-29 01:01");
        assert_eq!(super::utc(1_791_676_800), "2026-10-11 00:00");
        assert_eq!(super::utc(253_402_300_800), "10000-01-01 00:00");
        // Past chrono's range the proleptic Gregorian date is kept, not the epoch (old output).
        assert_eq!(super::utc(10_000_000_000_000), "318857-05-20 17:46");
        assert_eq!(super::utc(u64::MAX), "584554051223-11-09 07:00");
    }
}
