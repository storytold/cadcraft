//! Opening drawings without freezing the window (#694). A file is read and decoded on a worker
//! thread (the slow part of OPEN, which needs no session); the UI shows an "Opening ..." card with
//! a spinner, the elapsed time, the stage the read has reached (with how far through it, where the
//! stage can say) and a Cancel button (#3830). The finished drawing is added to the session on
//! the UI thread. The web build has no threads and opens synchronously.
//!
//! Cancelling lets go of the read at once: the card goes, the job is forgotten, so its result is
//! never added and the same file can be opened again straight away. The reader is told to stop
//! through its [`ReadControl`] and does so at its next check; a DWG's conversion can't be stopped
//! once it runs, so its worker finishes it and the result is dropped.
//!
//! A file that can't be opened is reported in an alert that stays until dismissed
//! ([`failed_alert`]).

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant};

use cadcraft_engine::cmd::file::{ReadFile, read_file_with};
use cadcraft_engine::doc::read_control::{ReadControl, ReadStage};
use cadcraft_engine::file_access::{AutomationRoots, confine, current};
use craft::ui::buttons::Button;
use craft::ui::contract::{Pad, Props, Show, ShowContainer};
use craft::ui::display::{Progress, Spinner, StatusCard, Text};
use craft::ui::layout_components::{Row, Stack};
use craft::ui::style::{SurfaceKind, TypeRole};
use egui::{RichText, vec2};

use crate::CadApp;
use crate::theme::Tokens;

type Outcome = Result<ReadFile, String>;

/// The most failures the alert lists; past it (a folder of bad files dropped) they are counted.
const MAX_FAILED: usize = 8;

/// What reads a file for a job: [`read_file_with`], or a stand-in in tests.
pub(crate) type Reader = fn(&Path, &ReadControl) -> Outcome;

/// Compare file paths without requiring the file to still exist. Native aliases are resolved so
/// a symlink and its target share a drawing; web paths can only be compared directly.
pub(crate) fn same_path(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        a.canonicalize().ok().zip(b.canonicalize().ok()).is_some_and(|(a, b)| a == b)
    }
    #[cfg(target_arch = "wasm32")]
    {
        false
    }
}

struct Job {
    path: PathBuf,
    started: Instant,
    rx: Receiver<Outcome>,
    control: ReadControl,
    /// Asked for by an agent only: a failure queues no alert.
    unattended: bool,
    /// The agent folders in force when the open was asked for. They hold for the read and for what
    /// the drawing refers to, which later frames load.
    roots: Option<Arc<AutomationRoots>>,
}

/// A finished read.
pub(crate) struct Finished {
    pub path: PathBuf,
    pub outcome: Outcome,
    /// Only an agent waits for it. One path can have two reads, an agent's and the user's.
    pub unattended: bool,
    /// The agent folders its open is held to.
    pub roots: Option<Arc<AutomationRoots>>,
}

/// The files being read in the background, oldest first.
#[derive(Default)]
pub struct Opening {
    jobs: Vec<Job>,
    /// Why files could not be opened, until the alert is dismissed.
    failed: Vec<String>,
    /// Failures past [`MAX_FAILED`].
    more_failed: usize,
    /// Set while an agent's request runs or its read is reported: nobody is there to press OK.
    pub(crate) unattended: bool,
    /// Whether the alert was the top modal when it was last drawn.
    on_top: bool,
    /// What the last cancel said, and when: it stands in the card's place for [`NOTICE`].
    cancelled: Option<(String, Instant)>,
}

/// How long a cancel's notice stands in the card's place.
const NOTICE: Duration = Duration::from_secs(4);

impl Opening {
    /// Note a file that could not be opened, for [`failed_alert`].
    pub fn note_failure(&mut self, e: &str) {
        // An agent reads the error in its reply or on the command line.
        if self.unattended {
            return;
        }
        if self.failed.len() < MAX_FAILED {
            self.failed.push(e.to_string());
        } else {
            self.more_failed += 1;
        }
    }

    /// Whether the alert for files that could not be opened is up.
    pub fn has_failures(&self) -> bool {
        !self.failed.is_empty()
    }

    /// Start reading `path` on a worker thread.
    pub fn start(&mut self, path: &Path) {
        self.start_with(path, read_file_with);
    }

    /// [`Self::start`] with the reader `read`.
    pub(crate) fn start_with(&mut self, path: &Path, read: Reader) {
        let roots = current();
        // Repeated events can arrive before the first background read completes. The user's own open
        // doesn't join one held to an agent's folders, which leaves out xrefs and images outside them.
        if let Some(job) = self.jobs.iter_mut().find(|j| (j.roots.is_none() || roots.is_some()) && same_path(&j.path, path)) {
            // The user asking for a file an agent asked for is told when it fails.
            job.unattended &= self.unattended;
            return;
        }
        self.cancelled = None;
        let control = ReadControl::new();
        let (tx, rx) = channel();
        let p = path.to_path_buf();
        let reader = control.clone();
        // The folders are kept per thread, so the worker is given them.
        let held = roots.clone();
        let spawned = std::thread::Builder::new().name("cadcraft-open".into()).spawn(move || {
            // Nobody listens any more once the open was cancelled: the result is dropped here.
            let _ = tx.send(confine(held.as_ref(), || read(&p, &reader)));
        });
        if spawned.is_err() {
            // No thread to read on: report it like any other failed open.
            let (tx, rx2) = channel();
            let _ = tx.send(Err(format!("open: {}: could not start a reader thread", path.display())));
            self.jobs.push(Job { path: path.to_path_buf(), started: Instant::now(), rx: rx2, control, unattended: self.unattended, roots });
            return;
        }
        self.jobs.push(Job { path: path.to_path_buf(), started: Instant::now(), rx, control, unattended: self.unattended, roots });
    }

    /// Whether any file is still being read.
    pub fn busy(&self) -> bool {
        !self.jobs.is_empty()
    }

    /// Drop the alert and what it listed.
    fn dismiss(&mut self) {
        self.failed.clear();
        self.more_failed = 0;
    }

    /// The files being read, oldest first.
    pub(crate) fn paths(&self) -> Vec<PathBuf> {
        self.jobs.iter().map(|j| j.path.clone()).collect()
    }

    /// Stop every read in progress and forget it: nothing it reads is added, and each reader is
    /// asked to stop at its next check. The paths cancelled, oldest first.
    pub fn cancel_all(&mut self) -> Vec<PathBuf> {
        self.jobs
            .drain(..)
            .map(|j| {
                j.control.cancel();
                j.path
            })
            .collect()
    }

    /// Show `message`, what a cancel did, in the card's place for a moment, announced to screen
    /// readers: the card, and its Cancel button that may have had the focus, are gone.
    pub(crate) fn note_cancelled(&mut self, message: String) {
        self.cancelled = Some((message, Instant::now()));
    }

    /// The finished reads. A reader that died without answering is an error.
    pub(crate) fn poll(&mut self) -> Vec<Finished> {
        let mut done = Vec::new();
        let finished = |j: &Job, outcome| Finished { path: j.path.clone(), outcome, unattended: j.unattended, roots: j.roots.clone() };
        self.jobs.retain(|j| match j.rx.try_recv() {
            Ok(r) => {
                done.push(finished(j, r));
                false
            }
            Err(TryRecvError::Empty) => true,
            Err(TryRecvError::Disconnected) => {
                done.push(finished(j, Err(format!("open: {}: the file could not be read", j.path.display()))));
                false
            }
        });
        done
    }

    /// The text of the card: the file and how long it has taken, or how many files are queued.
    fn label(&self) -> Option<String> {
        let first = self.jobs.first()?;
        let name = first.path.file_name().unwrap_or(first.path.as_os_str()).to_string_lossy();
        let secs = first.started.elapsed().as_secs_f32();
        let more = self.jobs.len() - 1;
        Some(if more == 0 { format!("Opening {name}... {secs:.0} s") } else { format!("Opening {name} and {more} more... {secs:.0} s") })
    }

    /// The stage the oldest read has reached, as the card's second line, and how far through it,
    /// for a stage that can say.
    fn stage(&self) -> Option<(String, Option<f32>)> {
        let (stage, fraction) = self.jobs.first()?.control.progress();
        let text = stage_text(stage);
        Some(match fraction {
            Some(f) => (format!("{text} {:.0} %", f * 100.0), Some(f)),
            None => (text.to_string(), None),
        })
    }

    /// Paint the card in the middle of the window and keep frames coming while files load, or the
    /// last cancel's notice for a moment. `Some` when the card's Cancel button was pressed, with
    /// whether the button had the keyboard.
    pub fn show(&self, ctx: &egui::Context) -> Option<bool> {
        let Some(label) = self.label() else {
            if let Some((message, at)) = &self.cancelled
                && let Some(left) = NOTICE.checked_sub(at.elapsed())
            {
                ctx.request_repaint_after(left);
                notice(ctx, message);
            }
            return None;
        };
        let (stage, fraction) = self.stage().unwrap_or_default();
        ctx.request_repaint_after(Duration::from_millis(50));
        card(ctx, &label, &stage, fraction)
    }
}

/// What the card says a read is doing.
fn stage_text(stage: ReadStage) -> &'static str {
    match stage {
        ReadStage::Starting | ReadStage::ReadingFile => crate::tl!("Reading the file"),
        ReadStage::ConvertingDwg => crate::tl!("Converting the DWG"),
        ReadStage::ParsingDxf => crate::tl!("Reading the DXF"),
        ReadStage::ReadingRecords => crate::tl!("Reading objects"),
        ReadStage::Finishing => crate::tl!("Putting the drawing together"),
    }
}

/// The card stays above the drawing without blocking commands. Cancel gives focus back to the
/// drawing only when invoked by keyboard. The progress indicator is named by the current stage.
fn card(ctx: &egui::Context, label: &str, stage: &str, fraction: Option<f32>) -> Option<bool> {
    let mut pressed = None;
    egui::Area::new(egui::Id::unique("cc_opening")).order(egui::Order::Foreground).anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO).show(
        ctx,
        |ui| {
            Stack::new().pad(Pad::Roomy).surface(SurfaceKind::Dialog).show(ui, |ui, _| {
                Row::new().show(ui, |ui, _| {
                    Spinner::new().show(ui);
                    Stack::new().show(ui, |ui, _| {
                        Text::new(label.to_owned()).show(ui);
                        Text::new(stage.to_owned()).show(ui);
                        if let Some(f) = fraction {
                            Progress::new(f).label(stage.to_owned()).show(ui);
                        }
                    });
                    let cancel = Button::new(crate::tl!("Cancel")).show(ui);
                    if cancel.clicked() {
                        pressed = Some(cancel.has_focus() && !cancel.hover.clicked);
                    }
                });
            });
        },
    );
    pressed
}

/// A hosted status card announces the result politely and takes no input.
fn notice(ctx: &egui::Context, message: &str) {
    let mut ui = egui::Ui::new(ctx.clone(), egui::Id::unique("cc_open_cancelled"), egui::UiBuilder::new());
    StatusCard::new(message.to_owned()).role(TypeRole::Body).show_over(&mut ui, ctx.content_rect(), egui::Align2::CENTER_CENTER);
}

/// Escape is the alert's while it is the top modal, read before anything is drawn: several of the
/// app's dialogs and lists read Escape without looking at what is on top, so one press would close
/// them too.
pub(crate) fn read_escape(app: &mut CadApp, ctx: &egui::Context) {
    if app.opening.on_top && app.opening.has_failures() && crate::framework::take_escape(ctx) {
        app.opening.dismiss();
        app.opening.on_top = false;
        ctx.request_repaint();
    }
}

/// The alert naming the files that could not be opened (#2458): a refused drawing is too
/// important for a status bar message that fades, so it stays until OK (or Escape).
pub fn failed_alert(app: &mut CadApp, ctx: &egui::Context) {
    app.opening.on_top = false;
    if !app.opening.has_failures() {
        return;
    }
    // One prompt at a time: the "Save changes?" prompt, the lossy-save warning and the
    // changed-file question read Escape whatever is on top, so one press would answer them and
    // the alert. The failure stays queued and the alert shows once they are answered.
    if app.close_prompt().is_some() || app.save_loss.is_some() || app.save_changed.is_some() {
        return;
    }
    let t = Tokens::get();
    let mut ok = false;
    let shown = crate::modal::instant(ctx, egui::Id::unique("cc_open_failed")).show(ctx, |ui| {
        ui.set_width(420.0);
        ui.label(RichText::new(crate::tl!("CADCraft")).strong());
        ui.add_space(4.0);
        for e in &app.opening.failed {
            ui.label(e);
        }
        if app.opening.more_failed > 0 {
            let more = crate::tf!("{n} more files could not be opened; the command line lists them.", n = app.opening.more_failed);
            ui.label(RichText::new(more).color(t.text_dim));
        }
        ui.add_space(10.0);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let button = egui::Button::new(RichText::new(crate::tl!("OK")).color(t.text)).fill(t.accent).min_size(vec2(84.0, 22.0));
            ok = ui.add(button).clicked();
        });
    });
    app.opening.on_top = shown.is_top_modal;
    // Escape answers only the alert on top: Drawing Recovery can be up too at startup, and one
    // press must not dismiss both.
    ok |= shown.is_top_modal && crate::framework::take_escape(ctx);
    if ok {
        app.opening.dismiss();
        ctx.request_repaint();
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::sync::Mutex;
    use std::time::{Duration, Instant};

    use cadcraft_engine::Session;
    use cadcraft_engine::doc::read_control::{ReadControl, ReadStage};
    use cadcraft_engine::file_access::{AutomationRoots, confine, current};
    use egui::vec2;
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;

    use super::Outcome;
    use crate::{CadApp, Services};

    /// Opening starts in the background (the UI is not blocked), shows the card, and a file that
    /// cannot be read is reported like a failed OPEN without adding a drawing.
    #[test]
    fn open_path_reads_in_the_background_and_reports_failure() {
        let mut app = CadApp::new(Session::new(), Services::default());
        let before = app.session.docs.len();
        let missing = std::env::temp_dir().join(format!("cadcraft-missing-{}.dxf", std::process::id()));
        let p = missing.to_string_lossy().to_string();
        app.open_path(&missing);
        assert!(app.opening.busy() || app.status.is_some(), "the read starts in the background");
        let t = Instant::now();
        while app.opening.busy() && t.elapsed() < Duration::from_secs(10) {
            app.finish_opening();
            std::thread::sleep(Duration::from_millis(5));
        }
        app.finish_opening();
        assert!(!app.opening.busy());
        assert_eq!(app.session.docs.len(), before);
        let (msg, _) = app.status.clone().unwrap_or_default();
        assert!(msg.contains(&p), "status reports the file: {msg}");
        assert!(app.session.log.iter().any(|l| l.contains(&p)));
        assert!(app.opening.failed.iter().any(|e| e.contains(&p)), "and the alert: {:?}", app.opening.failed);
    }

    /// A file that can't be opened stays reported in an alert until OK, not only in the status bar
    /// where the message fades (#2458). It lists a few failures and counts the rest.
    #[test]
    fn a_failed_open_stays_in_an_alert_until_ok() {
        let mut app = CadApp::new(Session::new(), Services::default());
        let refused = "open: big.dxf: the drawing has more than 50000000 group codes";
        app.open_failed(refused);
        assert!(app.shows_modal());
        for i in 0..10 {
            app.open_failed(format!("open: bad{i}.dxf: not a drawing"));
        }
        let mut h =
            Harness::builder().with_size(vec2(800.0, 600.0)).build_ui_state(|ui, app: &mut CadApp| super::failed_alert(app, &ui.ctx().clone()), app);
        h.run_steps(3);
        assert!(h.query_by_label(refused).is_some(), "the alert names the refused file");
        assert!(h.query_by_label_contains("3 more files could not be opened").is_some(), "11 failures: 8 listed, 3 counted");
        // It stays until it is dismissed.
        h.run_steps(30);
        assert!(h.query_by_label(refused).is_some());
        h.get_by_label("OK").click();
        h.run_steps(3);
        assert!(h.query_by_label(refused).is_none(), "OK closes it");
        assert!(!h.state().shows_modal());
    }

    /// With another modal over the alert (Drawing Recovery at startup), Escape answers that one
    /// and the alert stays until it is on top itself.
    #[test]
    fn escape_under_another_modal_leaves_the_alert() {
        let mut app = CadApp::new(Session::new(), Services::default());
        let refused = "open: big.dxf: the drawing has more than 50000000 group codes";
        app.open_failed(refused);
        let mut h = Harness::builder().with_size(vec2(800.0, 600.0)).build_ui_state(
            |ui, (app, other): &mut (CadApp, bool)| {
                let ctx = ui.ctx().clone();
                super::failed_alert(app, &ctx);
                if *other {
                    egui::Modal::new(egui::Id::unique("zz other modal")).show(&ctx, |ui| ui.label("Other"));
                }
            },
            (app, true),
        );
        h.run_steps(3);
        h.key_press(egui::Key::Escape);
        h.run_steps(3);
        assert!(h.query_by_label(refused).is_some(), "Escape went to the modal on top");
        h.state_mut().1 = false;
        h.run_steps(3);
        h.key_press(egui::Key::Escape);
        h.run_steps(3);
        assert!(h.query_by_label(refused).is_none(), "on top, Escape closes it");
    }

    /// In the whole app the framework takes Escape for the window while nothing has the keyboard,
    /// so the alert has to read it as the other prompts do.
    #[test]
    fn escape_closes_the_alert_in_the_whole_app() {
        let mut app = CadApp::new(Session::new(), Services::default());
        app.open_failed("open: big.dxf: the drawing has more than 50000000 group codes");
        let mut h = app_harness(app);
        h.run_steps(3);
        assert!(h.state().shows_modal());
        h.key_press(egui::Key::Escape);
        h.run_steps(3);
        assert!(!h.state().shows_modal(), "Escape closes it");
    }

    /// Several of the app's dialogs read Escape without looking at what is on top: the press the
    /// alert takes must not close one of them too.
    #[test]
    fn one_escape_closes_the_alert_and_not_the_dialog_under_it() {
        let mut app = CadApp::new(Session::new(), Services::default());
        app.ui.start_tab = false;
        app.ui.dialog = Some("hatch".into());
        // The Hatch dialog has unnamed fields, which the harness's accessibility check refuses.
        let mut h = Harness::builder()
            .with_accessibility_check(false)
            .with_context_setup(crate::framework::install_headless)
            .with_size(vec2(1400.0, 900.0))
            .build_ui_state(
                |ui, app: &mut CadApp| {
                    app.logic(ui.ctx());
                    app.ui(ui);
                },
                app,
            );
        h.run_steps(3);
        h.state_mut().open_failed("open: big.dxf: the drawing has more than 50000000 group codes");
        h.run_steps(3);
        assert_eq!(h.state().ui.dialog.as_deref(), Some("hatch"), "open under the alert");
        h.key_press(egui::Key::Escape);
        h.run_steps(3);
        assert!(!h.state().shows_modal(), "Escape closes the alert");
        assert_eq!(h.state().ui.dialog.as_deref(), Some("hatch"), "and leaves the dialog under it");
        h.key_press(egui::Key::Escape);
        h.run_steps(3);
        assert_eq!(h.state().ui.dialog, None, "the next one is the dialog's");
    }

    /// An agent reads a failure on the command line, and an unattended window must not stand behind
    /// an alert nobody dismisses. The same file asked for by the user is reported in the alert.
    #[test]
    fn an_open_asked_through_the_control_channel_queues_no_alert() {
        let mut app = CadApp::new(Session::new(), Services::default());
        let missing = std::env::temp_dir().join(format!("cadcraft-missing-agent-{}.dxf", std::process::id()));
        let p = missing.to_string_lossy().to_string();
        let ctx = egui::Context::default();
        let agent = |app: &mut CadApp| {
            app.ui.recent_files = vec![p.clone()];
            let (req, _reply) = crate::control::ControlRequest::new("ui.menu.invoke", serde_json::json!({ "command": "ui.recent.0" }));
            let _ = crate::control::handle(app, &ctx, &req);
        };
        let finish = |app: &mut CadApp| {
            let t = Instant::now();
            while app.opening.busy() && t.elapsed() < Duration::from_secs(10) {
                app.finish_opening();
                std::thread::sleep(Duration::from_millis(5));
            }
            assert!(!app.opening.busy());
        };
        agent(&mut app);
        finish(&mut app);
        assert!(!app.shows_modal(), "no alert for the agent's open");
        assert!(app.session.log.iter().any(|l| l.contains(&p)), "it is still reported");
        // The user asks for the file while the agent's read is still running.
        agent(&mut app);
        app.ui.recent_files = vec![p.clone()];
        crate::menus::activate(&mut app, "ui.recent.0");
        finish(&mut app);
        assert!(app.shows_modal(), "the user gets the alert");
        // A file dialog that blocks is answered inside the agent's request, by the person at the
        // window: the file is theirs.
        let picked = p.clone();
        let mut app = CadApp::new(Session::new(), Services { pick_open: Some(Box::new(move || Some(picked.clone()))), ..Default::default() });
        let (req, _reply) = crate::control::ControlRequest::new("ui.menu.invoke", serde_json::json!({ "command": "ui.open" }));
        let _ = crate::control::handle(&mut app, &ctx, &req);
        finish(&mut app);
        assert!(app.shows_modal(), "the person chose that file");
    }

    /// The same with the agent held to its folders: the user's read is one of its own then, and the
    /// agent's doesn't keep its failure quiet.
    #[test]
    fn a_failed_open_of_the_users_is_reported_beside_an_agents_held_one() {
        let dir = temp("held-alert");
        let roots = AutomationRoots::new(Some(&dir), None).unwrap();
        let missing = dir.join("missing.dxf");
        let mut app = CadApp::new(Session::new(), Services::default());
        app.opening.unattended = true;
        confine(roots.as_ref(), || app.open_path(&missing));
        app.opening.unattended = false;
        app.open_path(&missing);
        assert_eq!(app.opening.paths().len(), 2, "one read each");
        // Both are ready for the first look.
        std::thread::sleep(Duration::from_millis(50));
        let t = Instant::now();
        while app.opening.busy() && t.elapsed() < Duration::from_secs(10) {
            app.finish_opening();
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(app.shows_modal(), "the user is told");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The reader runs on a thread of its own with the agent folders its open was asked under, and
    /// the finished read still carries them; an open asked without any has none.
    #[test]
    fn the_reader_is_held_to_the_folders_of_its_open() {
        let dir = temp("held-reader");
        let roots = AutomationRoots::new(Some(&dir), None).unwrap();
        let report: super::Reader = |_, _| Err(if current().is_some() { "held".into() } else { "free".into() });
        for (roots, want) in [(roots, "held"), (None, "free")] {
            let mut o = super::Opening::default();
            confine(roots.as_ref(), || o.start_with(&dir.join("a.dxf"), report));
            let t = Instant::now();
            let mut done = Vec::new();
            while done.is_empty() && t.elapsed() < Duration::from_secs(10) {
                done = o.poll();
                std::thread::sleep(Duration::from_millis(2));
            }
            assert_eq!(done[0].outcome.as_ref().err().map(String::as_str), Some(want));
            assert_eq!(done[0].roots.is_some(), roots.is_some());
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A deep path with no spaces wraps inside the alert instead of widening it off the screen.
    #[test]
    fn a_long_path_wraps_inside_the_alert() {
        let mut app = CadApp::new(Session::new(), Services::default());
        let deep = format!("open: C:/{}drawing.dxf: not a drawing", "very-long-folder-name/".repeat(20));
        app.open_failed(deep.as_str());
        let mut h =
            Harness::builder().with_size(vec2(800.0, 600.0)).build_ui_state(|ui, app: &mut CadApp| super::failed_alert(app, &ui.ctx().clone()), app);
        h.run_steps(3);
        let r = h.get_by_label(&deep).rect();
        assert!(r.width() <= 440.0 && r.left() >= 0.0 && r.right() <= 800.0, "the path runs out of the alert: {r:?}");
        assert!(r.height() > 20.0, "it wraps onto several lines: {r:?}");
    }

    /// A "Save changes?" prompt reads Escape whether or not it is on top, so the alert waits
    /// until it is answered: one Escape cancels the close and leaves the alert, which then shows.
    #[test]
    fn the_alert_waits_for_the_close_prompt() {
        let mut app = CadApp::new(Session::new(), Services::default());
        app.session.execute("line", &serde_json::json!({ "points": [[0, 0], [1, 0]] })).unwrap();
        app.request_close(None);
        let title = app.close_prompt().map(str::to_string).unwrap_or_default();
        assert!(!title.is_empty(), "the edited drawing asks before it closes");
        let refused = "open: big.dxf: the drawing has more than 50000000 group codes";
        app.open_failed(refused);
        // Drawn in the order the app draws them.
        let mut h = Harness::builder().with_context_setup(crate::framework::install_headless).with_size(vec2(800.0, 600.0)).build_ui_state(
            |ui, app: &mut CadApp| {
                crate::closing::prompt(app, ui);
                super::failed_alert(app, ui.ctx());
            },
            app,
        );
        h.run_steps(3);
        assert!(h.query_by_label(refused).is_none(), "not over the close prompt");
        h.key_press(egui::Key::Escape);
        h.run_steps(3);
        assert!(h.state().close_prompt().is_none(), "Escape cancelled the close");
        assert_eq!(h.state().session.docs.len(), 1, "and kept the drawing");
        assert!(h.query_by_label(refused).is_some(), "the alert shows now");
        h.key_press(egui::Key::Escape);
        h.run_steps(3);
        assert!(h.query_by_label(refused).is_none(), "and its own Escape closes it");
    }

    #[test]
    fn card_text_names_the_file_and_counts_queued_ones() {
        let mut o = super::Opening::default();
        assert!(o.label().is_none());
        o.start(Path::new("/nonexistent/dir/a.dxf"));
        o.start(Path::new("/nonexistent/dir/b.dxf"));
        let l = o.label().unwrap_or_default();
        assert!(l.starts_with("Opening a.dxf and 1 more"), "{l}");
    }

    /// The paths a stand-in reader was asked to read and whether it saw the cancel, by path.
    static SEEN: Mutex<Vec<(PathBuf, bool)>> = Mutex::new(Vec::new());

    /// A reader that reports reading records, then waits (up to 10 s) until its read is cancelled
    /// or a file named `release` appears beside the file, records which it was, and answers with
    /// an error naming the file (a [`super::ReadFile`] can't be made here).
    fn slow(path: &Path, control: &ReadControl) -> Outcome {
        control.report(ReadStage::ReadingRecords, 1, 4);
        let release = path.with_file_name("release");
        let t = Instant::now();
        while !control.cancelled() && !release.exists() && t.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(2));
        }
        SEEN.lock().unwrap().push((path.to_path_buf(), control.cancelled()));
        Err(format!("stand-in read of {}", path.display()))
    }

    fn seen(path: &Path) -> Option<bool> {
        let t = Instant::now();
        loop {
            if let Some((_, c)) = SEEN.lock().unwrap().iter().find(|(p, _)| p == path) {
                return Some(*c);
            }
            if t.elapsed() > Duration::from_secs(10) {
                return None;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn temp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("cadcraft-opening-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// Cancel forgets every job at once and tells each reader to stop. A result that is already
    /// waiting when the cancel comes is never handed out, and the same path can be started again
    /// at once, its new read answering on its own.
    #[test]
    fn cancel_forgets_the_jobs_and_tells_the_readers_to_stop() {
        let dir = temp("cancel");
        let (a, b) = (dir.join("a.dxf"), dir.join("b.dxf"));
        let mut o = super::Opening::default();
        o.start_with(&a, slow);
        o.start_with(&b, slow);
        assert_eq!(o.cancel_all(), vec![a.clone(), b.clone()], "oldest first");
        assert!(!o.busy(), "the card goes at once");
        assert_eq!(seen(&a), Some(true), "the reader of a saw the cancel");
        assert_eq!(seen(&b), Some(true), "the reader of b saw the cancel");
        let c = dir.join("c.dxf");
        o.start_with(&c, |p, control| {
            SEEN.lock().unwrap().push((p.to_path_buf(), control.cancelled()));
            Err(format!("quick read of {}", p.display()))
        });
        assert_eq!(seen(&c), Some(false), "c was read before the cancel");
        std::thread::sleep(Duration::from_millis(20));
        assert_eq!(o.cancel_all(), vec![c.clone()]);
        assert!(o.poll().is_empty(), "the result c left waiting is not handed out after the cancel");
        o.start_with(&a, |p, _| Err(format!("second read of {}", p.display())));
        assert!(o.busy(), "the same file can be opened again at once");
        let t = Instant::now();
        let mut done = Vec::new();
        while done.is_empty() && t.elapsed() < Duration::from_secs(10) {
            done = o.poll();
            std::thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(done.len(), 1);
        assert!(done[0].outcome.as_ref().err().is_some_and(|e| e.contains("second read")), "{:?}", done[0].outcome.as_ref().err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A read that is not cancelled still hands out its result, and its reader never saw a cancel.
    #[test]
    fn an_uncancelled_read_hands_out_its_result() {
        let dir = temp("release");
        let a = dir.join("a.dxf");
        let mut o = super::Opening::default();
        o.start_with(&a, slow);
        std::fs::write(dir.join("release"), b"").unwrap();
        let t = Instant::now();
        let mut done = Vec::new();
        while done.is_empty() && t.elapsed() < Duration::from_secs(10) {
            done = o.poll();
            std::thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(done.len(), 1);
        assert_eq!(done[0].path, a);
        assert!(done[0].outcome.as_ref().err().is_some_and(|e| e.contains("stand-in read")));
        assert_eq!(seen(&a), Some(false));
        assert!(!o.busy());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The card's second line names the stage, with the percentage where the stage has one.
    #[test]
    fn the_card_shows_the_stage_and_how_far_through_it() {
        let dir = temp("stage");
        let a = dir.join("a.dxf");
        let mut o = super::Opening::default();
        assert!(o.stage().is_none());
        o.start_with(&a, slow);
        let t = Instant::now();
        while o.stage().is_some_and(|(_, f)| f.is_none()) && t.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(2));
        }
        let (line, fraction) = o.stage().unwrap();
        let (stage, reported) = o.jobs[0].control.progress();
        assert_eq!(fraction, reported, "the bar is the reader's fraction");
        let f = fraction.unwrap();
        assert!(line.starts_with(super::stage_text(stage)), "the line names the stage: {line}");
        assert!(line.contains(&format!("{:.0}", f * 100.0)), "and says how far through it: {line}");
        o.cancel_all();
        // Each stage after the start says something of its own.
        let stages = [ReadStage::ReadingFile, ReadStage::ConvertingDwg, ReadStage::ParsingDxf, ReadStage::ReadingRecords, ReadStage::Finishing];
        let words: std::collections::HashSet<&str> = stages.iter().map(|s| super::stage_text(*s)).collect();
        assert_eq!(words.len(), stages.len());
        assert!(!words.contains(""));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Esc with nothing else to cancel cancels the open: the card goes, the command line and the
    /// status bar say so, the reader is told to stop, the recent files are untouched and nothing
    /// is added afterwards.
    #[test]
    fn escape_with_nothing_else_running_cancels_the_open() {
        let dir = temp("esc");
        let a = dir.join("a.dxf");
        let mut app = CadApp::new(Session::new(), Services::default());
        let docs = app.session.docs.len();
        app.ui.recent_files = vec![a.to_string_lossy().to_string()];
        app.opening.start_with(&a, slow);
        crate::cmdline::escape(&mut app);
        assert!(!app.opening.busy(), "Esc cancelled the open");
        assert_eq!(seen(&a), Some(true), "the reader was told to stop");
        let (status, _) = app.status.clone().unwrap_or_default();
        assert!(status.contains("a.dxf"), "the status names the file: {status}");
        assert!(app.session.log.contains(&status), "the command line echoes the status: {:?}", app.session.log);
        app.finish_opening();
        assert_eq!(app.session.docs.len(), docs, "nothing is added");
        assert_eq!(app.ui.recent_files, vec![a.to_string_lossy().to_string()], "a cancelled path stays in the recent files");
        assert!(!app.cancel_opening(), "nothing left to cancel");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Esc meant for something else does that and leaves the open running: a running command,
    /// what was typed, a held paste, an IME composition, a half-drawn selection window, a
    /// selection. Only the next Esc, with nothing else left, cancels the open.
    #[test]
    fn escape_cancels_a_command_or_typed_text_before_the_open() {
        let dir = temp("esc-command");
        let (a, b) = (dir.join("a.dxf"), dir.join("b.dxf"));
        let mut app = CadApp::new(Session::new(), Services::default());
        app.opening.start_with(&a, slow);
        app.opening.start_with(&b, slow);
        let _ = app.cmdline("line");
        assert!(app.session.prompting(), "LINE waits for a point");
        crate::cmdline::escape(&mut app);
        assert!(!app.session.prompting(), "Esc cancelled LINE");
        assert!(app.opening.busy(), "and left the opens running");
        app.cmd.buffer = "10".into();
        crate::cmdline::escape(&mut app);
        assert!(app.cmd.buffer.is_empty(), "Esc cleared what was typed");
        assert!(app.opening.busy(), "and left the opens running");
        assert!(crate::clipboard::defer(&mut app, "pasteclip", None), "a paste waits for the clipboard");
        crate::cmdline::escape(&mut app);
        assert!(!app.paste.holding(), "Esc dropped the held paste");
        assert!(app.opening.busy(), "and left the opens running");
        app.cmd.preedit = "ni".into();
        crate::cmdline::escape(&mut app);
        assert!(app.cmd.preedit.is_empty(), "Esc dropped the IME composition");
        assert!(app.opening.busy(), "and left the opens running");
        app.session.pending_window = Some(cadcraft_engine::PendingWindow { id: 0, corner: cadcraft_engine::geom::Vec2::ZERO, during_command: false });
        crate::cmdline::escape(&mut app);
        assert!(app.session.pending_window.is_none(), "Esc dropped the half-drawn window");
        assert!(app.opening.busy(), "and left the opens running");
        let r = app.session.execute("rectang", &serde_json::json!({ "p1": [0, 0], "p2": [10, 10] })).unwrap();
        let r = cadcraft_engine::doc::Handle::parse_hex(r["handle"].as_str().unwrap()).unwrap();
        app.session.set_selection(vec![r]);
        crate::cmdline::escape(&mut app);
        assert!(app.session.selection().is_empty(), "Esc cleared the selection");
        assert!(app.opening.busy(), "and left the opens running");
        crate::cmdline::escape(&mut app);
        assert!(!app.opening.busy(), "with nothing else left, Esc cancels both opens");
        let status = app.status.clone().unwrap_or_default().0;
        assert!(status.contains("a.dxf"), "the status names the first file: {status}");
        assert!(status.contains('1'), "and how many more: {status}");
        assert_eq!((seen(&a), seen(&b)), (Some(true), Some(true)));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// From the keyboard, only a fresh Esc that no dialog also reads cancels the open: an Esc
    /// while a modal dialog is up, and a repeated one (a held key after it cancelled a command),
    /// leave it running.
    #[test]
    fn an_escape_for_a_dialog_or_a_held_escape_does_not_cancel_the_open() {
        let dir = temp("esc-repeat");
        let a = dir.join("a.dxf");
        let mut app = CadApp::new(Session::new(), Services::default());
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        let frame = |app: &mut CadApp, modal: bool, events: Vec<egui::Event>| {
            let raw = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 900.0))),
                events,
                ..Default::default()
            };
            let mut out = ctx.run_ui(raw, |ui| {
                if modal {
                    egui::Modal::new(egui::Id::unique("a dialog")).show(ui.ctx(), |ui| ui.label("A question"));
                }
                app.logic(ui.ctx());
                app.ui(ui);
            });
            out.textures_delta.clear();
        };
        // egui marks a press of a key that is still down as a repeat.
        let esc = |pressed| egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE };
        frame(&mut app, false, Vec::new());
        app.opening.start_with(&a, slow);
        let _ = app.cmdline("line");
        frame(&mut app, false, vec![esc(true)]);
        assert!(!app.session.prompting() && app.opening.busy(), "the first press cancelled LINE, not the open");
        frame(&mut app, false, vec![esc(true)]);
        frame(&mut app, false, vec![esc(true)]);
        assert!(app.opening.busy(), "the held key's repeats leave the open running");
        frame(&mut app, false, vec![esc(false)]);
        frame(&mut app, true, Vec::new());
        frame(&mut app, true, vec![esc(true), esc(false)]);
        assert!(app.opening.busy(), "the dialog's Esc left the open running");
        frame(&mut app, false, Vec::new());
        frame(&mut app, false, vec![esc(true), esc(false)]);
        assert!(!app.opening.busy(), "a fresh Esc cancels it");
        assert_eq!(seen(&a), Some(true));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// One frame of the whole app with `events`.
    fn app_frame(app: &mut CadApp, ctx: &egui::Context, events: Vec<egui::Event>) {
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 900.0))),
            events,
            ..Default::default()
        };
        let mut out = ctx.run_ui(raw, |ui| {
            app.logic(ui.ctx());
            app.ui(ui);
        });
        out.textures_delta.clear();
    }

    fn esc_key(pressed: bool) -> egui::Event {
        egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE }
    }

    /// Two presses in one pass are two: the first cancels LINE and the second the open.
    #[test]
    fn a_second_escape_in_the_same_pass_cancels_the_open() {
        let dir = temp("esc-twice");
        let a = dir.join("a.dxf");
        let mut app = CadApp::new(Session::new(), Services::default());
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        app_frame(&mut app, &ctx, Vec::new());
        ctx.memory_mut(|m| m.request_focus(crate::framework::drawing_id()));
        app_frame(&mut app, &ctx, Vec::new());
        app.opening.start_with(&a, slow);
        let _ = app.cmdline("line");
        app_frame(&mut app, &ctx, vec![esc_key(true), esc_key(false), esc_key(true), esc_key(false)]);
        assert!(!app.session.prompting(), "the first cancelled LINE");
        assert!(!app.opening.busy(), "the second cancelled the open");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Drawing Window Colors (Options) leaves the Esc that cancels an open, over a drawing or the Start page, and closes on
    /// the next one.
    #[test]
    fn the_escape_that_cancels_the_open_leaves_the_colors_window() {
        let dir = temp("esc-colors");
        let a = dir.join("a.dxf");
        for start_tab in [false, true] {
            let mut app = CadApp::new(Session::new(), Services::default());
            app.ui.start_tab = start_tab;
            let ctx = egui::Context::default();
            crate::framework::install_headless(&ctx);
            app_frame(&mut app, &ctx, Vec::new());
            app.ui.dialog = Some("options:display".into());
            app.window_colors_open = true;
            app_frame(&mut app, &ctx, Vec::new());
            app.opening.start_with(&a, slow);
            assert!(app.window_colors_open);
            app_frame(&mut app, &ctx, vec![esc_key(true), esc_key(false)]);
            assert!(!app.opening.busy(), "Esc cancelled the open (Start page {start_tab})");
            assert!(app.window_colors_open, "and left the window (Start page {start_tab})");
            app_frame(&mut app, &ctx, vec![esc_key(true), esc_key(false)]);
            assert!(!app.window_colors_open, "the next one closed it (Start page {start_tab})");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn colors_takes_the_first_unclaimed_escape_in_the_batch() {
        let dir = temp("esc-colors-batch");
        let path = dir.join("a.dxf");
        for (start_tab, drawing_focus) in [(false, true), (false, false), (true, false)] {
            let mut app = CadApp::new(Session::new(), Services::default());
            app.ui.start_tab = start_tab;
            let ctx = egui::Context::default();
            crate::framework::install_headless(&ctx);
            app.ui.dialog = Some("options:display".into());
            app.window_colors_open = true;
            app_frame(&mut app, &ctx, Vec::new());
            if drawing_focus {
                ctx.memory_mut(|m| m.request_focus(crate::framework::drawing_id()));
                app_frame(&mut app, &ctx, Vec::new());
            }
            app.opening.start_with(&path, slow);
            if !start_tab {
                let _ = app.cmdline("line");
            }
            let presses = || [esc_key(true), esc_key(false)];
            let events = (0..if start_tab { 2 } else { 3 }).flat_map(|_| presses()).collect();
            app_frame(&mut app, &ctx, events);
            assert!(!app.session.prompting(), "the drawing's first Escape cancelled LINE");
            assert!(!app.opening.busy(), "the next Escape cancelled Open");
            assert!(!app.window_colors_open, "the unclaimed press closed Colors");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The Esc that closes one of the app's dialogs that read it (plain windows, not modals) or
    /// stops recording a shortcut is theirs: the open keeps going. A dialog that doesn't read Esc
    /// (Find) leaves it to the open.
    #[test]
    fn the_escape_that_closes_a_dialog_or_stops_recording_a_shortcut_does_not_cancel_the_open() {
        let dir = temp("esc-record");
        let a = dir.join("a.dxf");
        let mut app = CadApp::new(Session::new(), Services::default());
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        app_frame(&mut app, &ctx, Vec::new());
        app.opening.start_with(&a, slow);
        app.ui.dialog = Some("stylesmanager".into());
        app_frame(&mut app, &ctx, Vec::new());
        assert_eq!(app.ui.dialog.as_deref(), Some("stylesmanager"));
        app_frame(&mut app, &ctx, vec![esc_key(true), esc_key(false)]);
        assert!(app.opening.busy(), "the Esc went to the Plot Style Manager");
        app.ui.dialog = None;
        app.ui.dialog = Some(crate::keys::DIALOG.into());
        ctx.data_mut(|m| m.insert_temp(egui::Id::unique("user_keys_recording"), "circle".to_string()));
        assert!(crate::keys::recording(&ctx));
        app_frame(&mut app, &ctx, vec![esc_key(true), esc_key(false)]);
        assert!(app.opening.busy(), "the Esc went to the recording");
        crate::keys::stop_recording(&ctx);
        app.ui.dialog = Some("find".into());
        app_frame(&mut app, &ctx, Vec::new());
        app_frame(&mut app, &ctx, vec![esc_key(true), esc_key(false)]);
        assert_eq!(app.ui.dialog.as_deref(), Some("find"), "Find doesn't read Esc");
        assert!(!app.opening.busy(), "with Find up and nothing recorded, a fresh Esc cancels it");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The Esc that closes the selection cycling list is the list's, though the list closes before
    /// the command line reads the key: the open keeps going, and the next Esc cancels it.
    #[test]
    fn the_escape_that_closes_the_selection_cycling_list_does_not_cancel_the_open() {
        let dir = temp("esc-cycle");
        let a = dir.join("a.dxf");
        let mut app = CadApp::new(Session::new(), Services::default());
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        app_frame(&mut app, &ctx, Vec::new());
        app.opening.start_with(&a, slow);
        let row = |n| (cadcraft_engine::doc::Handle(n), "Line".to_string(), "0".to_string());
        app.canvas.open_cycle_list(egui::pos2(500.0, 400.0), vec![row(1), row(2)]);
        app_frame(&mut app, &ctx, Vec::new());
        assert_eq!(app.canvas.cycle_rows().len(), 2, "the list is open");
        assert!(app.session.state().is_ok_and(|s| s.selection.is_empty()), "nothing is selected");
        app_frame(&mut app, &ctx, vec![esc_key(true), esc_key(false)]);
        assert!(app.canvas.cycle_rows().is_empty(), "the Esc closed the list");
        assert!(app.opening.busy(), "the list's Esc left the open running");
        app_frame(&mut app, &ctx, vec![esc_key(true), esc_key(false)]);
        assert!(!app.opening.busy(), "the next Esc cancels it");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The Esc that closes a list grip's choices is theirs, even once the selection that showed the
    /// grip is gone (a list left open after Delete): the open keeps going.
    #[test]
    fn the_escape_that_closes_a_list_grips_choices_does_not_cancel_the_open() {
        use cadcraft_engine::doc::dynblock::{DynGrip, GripPart, GripShape};
        let dir = temp("esc-dyngrip");
        let a = dir.join("a.dxf");
        let mut app = CadApp::new(Session::new(), Services::default());
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        app_frame(&mut app, &ctx, Vec::new());
        app.opening.start_with(&a, slow);
        let grip = DynGrip {
            node: 1,
            part: GripPart::At,
            shape: GripShape::List,
            at: cadcraft_engine::geom::Vec2::new(0.0, 0.0),
            dir: cadcraft_engine::geom::Vec2::new(0.0, 0.0),
            property: "Visibility".into(),
            choices: vec!["Open".into(), "Closed".into()],
        };
        app.canvas.dyn_menu = Some((cadcraft_engine::doc::Handle(1), grip.clone()));
        app.canvas.dyn_menu_fresh = true;
        app_frame(&mut app, &ctx, Vec::new());
        assert!(app.canvas.dyn_menu.is_some(), "the list is open");
        assert!(app.session.state().is_ok_and(|s| s.selection.is_empty()), "nothing is selected");
        app_frame(&mut app, &ctx, vec![esc_key(true), esc_key(false)]);
        assert!(app.canvas.dyn_menu.is_none(), "the Esc closed the list");
        assert!(app.opening.busy(), "the list's Esc left the open running");
        // An Esc in the same frame as a click elsewhere: the click closes the list, and the Esc
        // was for the list too.
        app.canvas.dyn_menu = Some((cadcraft_engine::doc::Handle(1), grip));
        app.canvas.dyn_menu_fresh = true;
        app_frame(&mut app, &ctx, Vec::new());
        assert!(app.canvas.dyn_menu.is_some(), "the list is open again");
        // The middle of the canvas: a fixed point can land on a panel's text field in another
        // layout (macOS has no in-window menu bar), and the field would own the next Esc.
        let far = app.canvas.rect.expect("the canvas was laid out").center();
        let click =
            |pressed| egui::Event::PointerButton { pos: far, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
        app_frame(&mut app, &ctx, vec![egui::Event::PointerMoved(far), click(true), esc_key(true), esc_key(false)]);
        assert!(app.canvas.dyn_menu.is_none(), "the click closed the list");
        assert!(app.opening.busy(), "the Esc that came with it left the open running");
        app_frame(&mut app, &ctx, vec![click(false)]);
        app_frame(&mut app, &ctx, vec![esc_key(true), esc_key(false)]);
        assert!(!app.opening.busy(), "the next Esc cancels it");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// An Esc that comes in the same pass as the Enter that opens a dialog reading Esc is the
    /// dialog's: whether it may reach the open is asked at the key, not before the pass's keys.
    #[test]
    fn an_escape_after_an_enter_that_opens_a_dialog_does_not_cancel_the_open() {
        let dir = temp("esc-enter");
        let a = dir.join("a.dxf");
        let mut app = CadApp::new(Session::new(), Services::default());
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        app_frame(&mut app, &ctx, Vec::new());
        app.opening.start_with(&a, slow);
        let enter =
            |pressed| egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE };
        let typed = egui::Event::Text("stylesmanager".into());
        app_frame(&mut app, &ctx, vec![typed, enter(true), enter(false), esc_key(true), esc_key(false)]);
        assert!(app.cmd.buffer.is_empty(), "the Enter ran what was typed");
        assert!(app.opening.busy(), "the Esc went to the Plot Style Manager the Enter opened");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// On the Start page (Open Recent opens from there) Esc cancels the open too: an Esc the
    /// shortcut editor reads or a key repeat doesn't; a fresh press does, even with a command
    /// running and something selected and typed in the drawing behind the Start tab (the Esc never
    /// reaches it), and leaves that drawing as it was.
    #[test]
    fn escape_on_the_start_page_cancels_the_open() {
        let dir = temp("esc-start");
        let a = dir.join("a.dxf");
        let mut app = CadApp::new(Session::new(), Services::default());
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        let r = app.session.execute("rectang", &serde_json::json!({ "p1": [0, 0], "p2": [10, 10] })).unwrap();
        let r = cadcraft_engine::doc::Handle::parse_hex(r["handle"].as_str().unwrap()).unwrap();
        let _ = app.cmdline("line");
        app.session.set_selection(vec![r]);
        app.cmd.buffer = "10".into();
        let behind = |app: &CadApp| (app.session.prompting(), app.session.selection(), app.cmd.buffer.clone());
        let before = behind(&app);
        assert!(before.0 && !before.1.is_empty() && !before.2.is_empty(), "the drawing has a command, a selection and typed text");
        app.ui.start_tab = true;
        app_frame(&mut app, &ctx, Vec::new());
        app.opening.start_with(&a, slow);
        app.ui.dialog = Some(crate::keys::DIALOG.into());
        ctx.data_mut(|m| m.insert_temp(egui::Id::unique("user_keys_recording"), "circle".to_string()));
        app_frame(&mut app, &ctx, Vec::new());
        app_frame(&mut app, &ctx, vec![esc_key(true)]);
        assert!(app.opening.busy(), "the recording's Esc leaves it running");
        crate::keys::stop_recording(&ctx);
        app.ui.dialog = None;
        app_frame(&mut app, &ctx, Vec::new());
        // The key is still down: its repeats bring no new window cancel.
        app_frame(&mut app, &ctx, vec![esc_key(true)]);
        app_frame(&mut app, &ctx, vec![esc_key(true)]);
        assert!(app.opening.busy(), "a key repeat leaves it running");
        app_frame(&mut app, &ctx, vec![esc_key(false)]);
        let docs = app.session.docs.len();
        app_frame(&mut app, &ctx, vec![esc_key(true), esc_key(false)]);
        assert!(!app.opening.busy(), "a fresh Esc on the Start page cancels it");
        assert!(app.ui.start_tab, "the Start page stays");
        assert_eq!(app.session.docs.len(), docs);
        assert_eq!(behind(&app), before, "the drawing behind keeps its command, selection and typed text");
        assert!(app.status.clone().unwrap_or_default().0.contains("a.dxf"));
        assert_eq!(seen(&a), Some(true));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The whole app in a test window, with `app` in it.
    fn app_harness(app: CadApp) -> egui_kittest::Harness<'static, CadApp> {
        egui_kittest::Harness::builder().with_context_setup(crate::framework::install_headless).with_size(egui::vec2(1400.0, 900.0)).build_ui_state(
            |ui, app: &mut CadApp| {
                app.logic(ui.ctx());
                app.ui(ui);
            },
            app,
        )
    }

    /// With the drawing focused (after a click in it, or when a drawing opens) Esc stays in egui's
    /// input and a held key arrives as repeats of the press: holding Esc to leave a command must not
    /// throw the open away once the command is gone.
    #[test]
    fn a_held_escape_with_the_drawing_focused_does_not_cancel_the_open() {
        let dir = temp("esc-held");
        let a = dir.join("a.dxf");
        let mut app = CadApp::new(Session::new(), Services::default());
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        app_frame(&mut app, &ctx, Vec::new());
        ctx.memory_mut(|m| m.request_focus(crate::framework::drawing_id()));
        app_frame(&mut app, &ctx, Vec::new());
        assert!(ctx.memory(|m| m.has_focus(crate::framework::drawing_id())), "the drawing has the keyboard");
        app.opening.start_with(&a, slow);
        let _ = app.cmdline("line");
        app_frame(&mut app, &ctx, vec![esc_key(true)]);
        assert!(!app.session.prompting() && app.opening.busy(), "the press cancelled LINE, not the open");
        let repeat = egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: true, modifiers: egui::Modifiers::NONE };
        for _ in 0..3 {
            app_frame(&mut app, &ctx, vec![repeat.clone()]);
        }
        assert!(app.opening.busy(), "the held key's repeats leave the open running");
        app_frame(&mut app, &ctx, vec![esc_key(false)]);
        app_frame(&mut app, &ctx, vec![esc_key(true), esc_key(false)]);
        assert!(!app.opening.busy(), "a fresh press cancels it");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The Esc that closes a menu is the menu's, though Craft closes the menu before the command
    /// line reads the key: the open keeps going. The next Esc, the app's own, cancels it.
    #[test]
    fn the_escape_that_closes_a_menu_does_not_cancel_the_open() {
        use craft::ui::runtime::overlay::{OpenFilter, any_open};
        use egui_kittest::kittest::Queryable;
        let dir = temp("esc-menu");
        let a = dir.join("a.dxf");
        let mut app = CadApp::new(Session::new(), Services::default());
        app.ui.in_window_menu = true;
        app.opening.start_with(&a, slow);
        let mut h = app_harness(app);
        h.run_steps(2);
        h.get_by_label(crate::i18n::menu("File")).click();
        h.run_steps(2);
        assert!(any_open(&h.ctx, OpenFilter::Keys), "the File menu is open");
        h.key_press(egui::Key::Escape);
        h.run_steps(2);
        assert!(!any_open(&h.ctx, OpenFilter::Keys), "the Esc closed the menu");
        assert!(h.state().opening.busy(), "the menu's Esc left the open running");
        h.key_press(egui::Key::Escape);
        h.run_steps(2);
        assert!(!h.state().opening.busy(), "the next Esc, with nothing else up, cancels it");
        assert_eq!(seen(&a), Some(true));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The Esc that leaves a text field is the field's, though Craft takes the focus away before the
    /// command line reads the key: the open keeps going, over a drawing and on the Start page. The
    /// next Esc cancels it, with the dialog still up (Find leaves Esc to the drawing).
    #[test]
    fn the_escape_that_leaves_a_text_field_does_not_cancel_the_open() {
        use egui_kittest::kittest::{NodeT, Queryable, by};
        for start_page in [false, true] {
            esc_leaves_a_text_field(start_page);
        }
        fn esc_leaves_a_text_field(start_page: bool) {
            let dir = temp("esc-field");
            let a = dir.join("a.dxf");
            let mut app = CadApp::new(Session::new(), Services::default());
            app.ui.dialog = Some("find".into());
            app.ui.start_tab = start_page;
            app.opening.start_with(&a, slow);
            let mut h = app_harness(app);
            h.run_steps(2);
            h.get_all(by().role(egui::accesskit::Role::TextInput).label(crate::tl!("Find what:")))
                .find(|node| !node.accesskit_node().is_hidden())
                .expect("the Find field")
                .focus();
            h.run_steps(2);
            assert!(h.ctx.memory(|m| m.focused().is_some()), "the field has the keyboard");
            h.key_press(egui::Key::Escape);
            h.run_steps(2);
            assert!(h.ctx.memory(|m| m.focused().is_none()), "the Esc left the field");
            assert!(h.state().opening.busy(), "the field's Esc left the open running");
            h.key_press(egui::Key::Escape);
            h.run_steps(2);
            assert_eq!(h.state().ui.dialog.as_deref(), Some("find"));
            assert!(!h.state().opening.busy(), "the next Esc cancels it");
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    /// The card's bar is named by the stage line above it, so a screen reader says what it measures.
    #[test]
    fn the_cards_bar_is_named_by_its_stage_line() {
        use egui_kittest::Harness;
        use egui_kittest::kittest::{NodeT, Queryable};
        let stage = "Reading objects 25 %";
        let mut h = Harness::builder().with_context_setup(crate::framework::install_headless).with_size(egui::vec2(600., 300.)).build_ui(|ui| {
            let _ = super::card(ui.ctx(), "Opening a.dxf... 1 s", stage, Some(0.25));
        });
        h.run_steps(2);
        let names: Vec<String> =
            h.get_all_by_role(egui::accesskit::Role::ProgressIndicator).map(|n| n.accesskit_node().label().unwrap_or_default().to_string()).collect();
        assert!(names.iter().any(|name| name.starts_with(stage)), "{names:?}");
    }

    /// Cancel pressed from the keyboard takes its button away with the card: the keyboard goes to
    /// the drawing, and the card's place says, as a live region, that the open was cancelled.
    #[test]
    fn cancel_from_the_keyboard_gives_the_drawing_the_keyboard_and_is_announced() {
        use egui_kittest::kittest::{NodeT, Queryable};
        let dir = temp("card-keys");
        let a = dir.join("a.dxf");
        let mut app = CadApp::new(Session::new(), Services::default());
        app.opening.start_with(&a, slow);
        let mut h = app_harness(app);
        h.run_steps(2);
        h.get_by_label(crate::tl!("Cancel")).focus();
        h.run_steps(2);
        h.key_press(egui::Key::Enter);
        h.run_steps(2);
        assert!(!h.state().opening.busy(), "Cancel cancelled the open");
        assert!(h.ctx.memory(|m| m.has_focus(crate::framework::drawing_id())), "the drawing has the keyboard");
        let status = h.state().status.clone().unwrap_or_default().0;
        assert!(status.contains("a.dxf"), "{status}");
        // The status bar also shows this message. Only the card should announce it.
        let announcements: Vec<_> =
            h.get_all_by_label(&status).map(|node| node.accesskit_node().live()).filter(|live| *live != egui::accesskit::Live::Off).collect();
        assert_eq!(announcements, [egui::accesskit::Live::Polite], "announced once");
        assert_eq!(seen(&a), Some(true));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// In the running app, the card's Cancel button cancels the open as Esc does.
    #[test]
    fn the_cards_cancel_button_cancels_the_open_in_the_app() {
        use egui_kittest::{Harness, kittest::Queryable};
        let dir = temp("card");
        let a = dir.join("a.dxf");
        let mut app = CadApp::new(Session::new(), Services::default());
        app.opening.start_with(&a, slow);
        let mut h = Harness::builder().with_context_setup(crate::framework::install_headless).with_size(egui::vec2(1400.0, 900.0)).build_ui_state(
            |ui, app: &mut CadApp| {
                app.logic(ui.ctx());
                app.ui(ui);
            },
            app,
        );
        h.run_steps(3);
        assert!(h.state().opening.busy());
        h.get_by_label("Cancel").click();
        h.run_steps(3);
        assert!(!h.state().opening.busy(), "Cancel cancelled the open");
        assert!(h.state().status.clone().unwrap_or_default().0.contains("a.dxf"));
        assert_eq!(seen(&a), Some(true));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The card's Cancel button reports the press, and that a mouse press leaves no button with the
    /// keyboard.
    #[test]
    fn the_cards_cancel_button_reports_the_press() {
        use egui_kittest::{Harness, kittest::Queryable};
        let mut h = Harness::builder().with_context_setup(crate::framework::install_headless).with_size(egui::vec2(600., 300.)).build_ui_state(
            |ui, pressed: &mut Option<bool>| {
                if let Some(had_keyboard) = super::card(ui.ctx(), "Opening a.dxf... 1 s", "Reading objects 25 %", Some(0.25)) {
                    *pressed = Some(had_keyboard);
                }
            },
            None,
        );
        h.run_steps(2);
        assert_eq!(*h.state(), None);
        h.get_by_label("Cancel").click();
        h.run_steps(2);
        assert_eq!(*h.state(), Some(false), "Cancel was pressed with the mouse");
    }
}
