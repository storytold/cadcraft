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
use craft::ui::text::SelectableText;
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
        // The session skips its own drawing lock in the open/save warning (#4583).
        self.session.lock_instance = Some(saver.instance.clone());
        let dir = std::path::PathBuf::from(autosave::savefilepath());
        autosave::prune_locks(&dir);
        self.recovery.items = autosave::recoverable(&dir, &saver.instance);
        self.autosave = Some(saver);
    }

    /// Open recovery item `i` as an unsaved copy. Its autosave file becomes this window's and stays
    /// until that drawing is saved or closed, so a second crash doesn't lose it.
    pub fn recover_item(&mut self, i: usize) -> Result<(), String> {
        let item = self.recovery.items.get(i).cloned().ok_or("no such recovery file")?;
        let r = self.recover_file(&item.path, &item.drawing);
        // One that couldn't be opened stays listed, unless another window has taken it.
        #[cfg(not(target_arch = "wasm32"))]
        let listed = r.is_err() && self.recovery.items.get(i).is_some_and(|item| autosave::left_behind(&item.path));
        #[cfg(target_arch = "wasm32")]
        let listed = r.is_err();
        if !listed {
            self.recovery.items.remove(i);
        }
        r?;
        self.ui.start_tab = false;
        Ok(())
    }

    /// Open the autosave file at `path` as an unsaved copy titled `title`. The file is claimed
    /// before it is read, so another window can't delete it meanwhile.
    fn recover_file(&mut self, path: &str, title: &str) -> Result<Value, String> {
        // Taking the file over and autosaving write to the autosave folder, so an agent held to its
        // folders is refused here as it is by the command.
        if let Some(why) = cadcraft_engine::file_access::commands::refusal("drawingrecovery") {
            return Err(why);
        }
        let open = |path: &str| json!({ "path": path, "copy": true, "title": title });
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(claim) = self.autosave.as_mut().map(|saver| saver.claim(path)) {
            let claimed = match claim {
                Ok(claimed) => Some(claimed),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(taken()),
                Err(e) => {
                    log::warn!("autosave: can't take over {path}: {e}");
                    None
                }
            };
            let mut r = self.run("recover", open(claimed.as_deref().unwrap_or(path)));
            let uid = r.as_ref().ok().and_then(|r| r.get("uid")).and_then(Value::as_u64);
            match (claimed, uid, &mut self.autosave) {
                (Some(claimed), Some(uid), Some(saver)) => saver.adopt(&self.session, uid, &claimed),
                // Not opened: back to its first owner, so it is offered again.
                (Some(claimed), None, _) => match autosave::give_back(&claimed, path) {
                    Ok(now) => self.recovery.items.iter_mut().filter(|item| item.path == path).for_each(|item| item.path.clone_from(&now)),
                    Err(e) => log::warn!("autosave: can't give {claimed} its old name back: {e}"),
                },
                // The file stays another app's, so the drawing gets one of its own now, if it can.
                (None, Some(uid), Some(saver)) => {
                    if !saver.protect(&self.session, uid) {
                        let warning = unprotected();
                        self.session.echo(warning.clone());
                        self.set_status(warning.clone());
                        if let Ok(Value::Object(r)) = &mut r {
                            match r.get_mut("warnings").and_then(Value::as_array_mut) {
                                Some(list) => list.push(json!(warning)),
                                None => _ = r.insert("warnings".into(), json!([warning])),
                            }
                        }
                    }
                }
                _ => {}
            }
            return r;
        }
        self.run("recover", open(path))
    }

    /// DRAWINGRECOVERY's `open` in a window with autosave: the drawing takes its file over, as one
    /// opened from the Drawing Recovery list does. `None` leaves the command to the engine.
    pub(crate) fn recover_by_command(&mut self, id: &str, params: &Value) -> Option<Result<Value, String>> {
        let text = |k: &str| params.get(k).and_then(Value::as_str);
        if !id.eq_ignore_ascii_case("drawingrecovery") || !text("action")?.eq_ignore_ascii_case("open") || self.autosave.is_none() {
            return None;
        }
        let path = text("path")?;
        // Only a listed file is opened; the engine says why for any other.
        let list = self.session.execute("drawingrecovery", &json!({})).ok()?;
        let file = list.get("files")?.as_array()?.iter().find(|f| f.get("path").and_then(Value::as_str) == Some(path))?;
        let title = file.get("drawing")?.as_str()?;
        let r = self.recover_file(path, title);
        if r.is_ok() {
            self.recovery.items.retain(|item| item.path != path);
        }
        Some(r)
    }

    /// The same for a typed `DRAWINGRECOVERY {"action":"open",...}`, with the result or the error
    /// echoed as the engine does. The inner value is the error.
    pub(crate) fn recover_by_typed(&mut self, name: &str, json: &str) -> Option<Option<String>> {
        let id = cadcraft_engine::cmd::resolve_alias(&name.to_ascii_lowercase());
        let r = self.recover_by_command(&id, &serde_json::from_str(json).ok()?)?;
        self.session.echo(r.as_ref().map_or_else(Clone::clone, Value::to_string));
        Some(r.err())
    }

    /// Delete recovery item `i`'s file, unless a running window uses it by now.
    pub fn discard_item(&mut self, i: usize) {
        if i < self.recovery.items.len() {
            let _item = self.recovery.items.remove(i);
            #[cfg(not(target_arch = "wasm32"))]
            if autosave::left_behind(&_item.path) {
                autosave::discard(&_item.path);
            } else {
                self.set_status(taken());
            }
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

/// Why a listed file can't be opened or discarded any more.
#[cfg(not(target_arch = "wasm32"))]
fn taken() -> String {
    crate::tl!("Another CADCraft window has already opened or discarded this drawing.").to_string()
}

/// What a recovered drawing without a recovery copy of its own is opened with.
#[cfg(not(target_arch = "wasm32"))]
fn unprotected() -> String {
    crate::tl!("This recovered drawing has no new recovery copy: changes would be lost if CADCraft stopped. Save it now with Save As.").to_string()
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
    ui.add_space(4.0);
    Section::new(crate::tl!("Details")).quiet_header().initially_open(false).show(ui, |ui, _| {
        SelectableText::new(crate::tl!("Details"), message).multiline().mono().shade(Shade::Muted).show(ui);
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
