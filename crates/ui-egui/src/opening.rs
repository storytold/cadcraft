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

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant};

use cadcraft_engine::cmd::file::{ReadFile, read_file_with};
use cadcraft_engine::doc::read_control::{ReadControl, ReadStage};

use crate::theme::Tokens;

type Outcome = Result<ReadFile, String>;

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
}

/// The files being read in the background, oldest first.
#[derive(Default)]
pub struct Opening {
    jobs: Vec<Job>,
}

impl Opening {
    /// Start reading `path` on a worker thread.
    pub fn start(&mut self, path: &Path) {
        self.start_with(path, read_file_with);
    }

    /// [`Self::start`] with the reader `read`.
    pub(crate) fn start_with(&mut self, path: &Path, read: Reader) {
        // Repeated events can arrive before the first background read completes.
        if self.jobs.iter().any(|j| same_path(&j.path, path)) {
            return;
        }
        let control = ReadControl::new();
        let (tx, rx) = channel();
        let p = path.to_path_buf();
        let reader = control.clone();
        let spawned = std::thread::Builder::new().name("cadcraft-open".into()).spawn(move || {
            // Nobody listens any more once the open was cancelled: the result is dropped here.
            let _ = tx.send(read(&p, &reader));
        });
        if spawned.is_err() {
            // No thread to read on: report it like any other failed open.
            let (tx, rx2) = channel();
            let _ = tx.send(Err(format!("open: {}: could not start a reader thread", path.display())));
            self.jobs.push(Job { path: path.to_path_buf(), started: Instant::now(), rx: rx2, control });
            return;
        }
        self.jobs.push(Job { path: path.to_path_buf(), started: Instant::now(), rx, control });
    }

    /// Whether any file is still being read.
    pub fn busy(&self) -> bool {
        !self.jobs.is_empty()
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

    /// The finished reads, as (path, result). A reader that died without answering is an error.
    pub fn poll(&mut self) -> Vec<(PathBuf, Outcome)> {
        let mut done = Vec::new();
        self.jobs.retain(|j| match j.rx.try_recv() {
            Ok(r) => {
                done.push((j.path.clone(), r));
                false
            }
            Err(TryRecvError::Empty) => true,
            Err(TryRecvError::Disconnected) => {
                done.push((j.path.clone(), Err(format!("open: {}: the file could not be read", j.path.display()))));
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

    /// Paint the card in the middle of the window and keep frames coming while files load. True
    /// when its Cancel button was pressed.
    pub fn show(&self, ctx: &egui::Context) -> bool {
        let Some(label) = self.label() else { return false };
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

/// The card: a spinner, `label`, the `stage` line with a bar when the stage has a `fraction`, and
/// a Cancel button. True when Cancel was pressed.
fn card(ctx: &egui::Context, label: &str, stage: &str, fraction: Option<f32>) -> bool {
    let t = Tokens::get();
    let mut cancel = false;
    egui::Area::new(egui::Id::unique("cc_opening")).order(egui::Order::Foreground).anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO).show(
        ctx,
        |ui| {
            egui::Frame::NONE
                .fill(t.panel)
                .stroke(egui::Stroke::new(1.0, t.accent))
                .corner_radius(6.0)
                .inner_margin(egui::Margin::symmetric(18, 12))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.add(egui::Spinner::new().color(t.accent));
                        ui.vertical(|ui| {
                            ui.label(egui::RichText::new(label).color(t.text));
                            ui.label(egui::RichText::new(stage).color(t.text));
                            if let Some(f) = fraction {
                                ui.add(egui::ProgressBar::new(f).desired_width(240.0));
                            }
                        });
                        cancel = ui.button(crate::tl!("Cancel")).clicked();
                    });
                });
        },
    );
    cancel
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::sync::Mutex;
    use std::time::{Duration, Instant};

    use cadcraft_engine::Session;
    use cadcraft_engine::doc::read_control::{ReadControl, ReadStage};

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
        assert!(done[0].1.as_ref().err().is_some_and(|e| e.contains("second read")), "{:?}", done[0].1.as_ref().err());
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
        assert_eq!(done[0].0, a);
        assert!(done[0].1.as_ref().err().is_some_and(|e| e.contains("stand-in read")));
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
        assert_eq!(o.stage(), Some(("Reading objects 25 %".to_string(), Some(0.25))));
        o.cancel_all();
        assert_eq!(super::stage_text(ReadStage::ConvertingDwg), "Converting the DWG");
        assert_eq!(super::stage_text(ReadStage::Finishing), "Putting the drawing together");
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
        assert_eq!(status, "Open cancelled: a.dxf");
        assert!(app.session.log.iter().any(|l| l.contains("Open cancelled: a.dxf")), "{:?}", app.session.log);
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
        app.session.pending_window = Some(cadcraft_engine::PendingWindow { corner: cadcraft_engine::geom::Vec2::ZERO, during_command: false });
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
        assert_eq!(app.status.clone().unwrap_or_default().0, "Open cancelled: a.dxf and 1 more");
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
        app.canvas.dyn_menu = Some((cadcraft_engine::doc::Handle(1), grip));
        app.canvas.dyn_menu_fresh = true;
        app_frame(&mut app, &ctx, Vec::new());
        assert!(app.canvas.dyn_menu.is_some(), "the list is open");
        assert!(app.session.state().is_ok_and(|s| s.selection.is_empty()), "nothing is selected");
        app_frame(&mut app, &ctx, vec![esc_key(true), esc_key(false)]);
        assert!(app.canvas.dyn_menu.is_none(), "the Esc closed the list");
        assert!(app.opening.busy(), "the list's Esc left the open running");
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

    /// On the Start page (Open Recent opens from there) Esc cancels the open too: a key repeat, an
    /// Esc the shortcut editor reads or one with a command running in the drawing behind the
    /// Start tab doesn't; a fresh press with nothing else does, and leaves that drawing alone.
    #[test]
    fn escape_on_the_start_page_cancels_the_open() {
        let dir = temp("esc-start");
        let a = dir.join("a.dxf");
        let mut app = CadApp::new(Session::new(), Services::default());
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        app.ui.start_tab = true;
        app_frame(&mut app, &ctx, Vec::new());
        app.opening.start_with(&a, slow);
        let _ = app.cmdline("line");
        app_frame(&mut app, &ctx, vec![esc_key(true)]);
        assert!(app.opening.busy() && app.session.prompting(), "a command in the drawing behind keeps the Esc from the open");
        app.session.cancel();
        app_frame(&mut app, &ctx, Vec::new());
        assert!(!app.session.prompting() && app.opening.busy());
        // The key is still down: its repeats bring no new window cancel.
        app_frame(&mut app, &ctx, vec![esc_key(true)]);
        app_frame(&mut app, &ctx, vec![esc_key(true)]);
        assert!(app.opening.busy(), "a key repeat leaves it running");
        app_frame(&mut app, &ctx, vec![esc_key(false)]);
        app.ui.dialog = Some(crate::keys::DIALOG.into());
        ctx.data_mut(|m| m.insert_temp(egui::Id::unique("user_keys_recording"), "circle".to_string()));
        app_frame(&mut app, &ctx, vec![esc_key(true), esc_key(false)]);
        assert!(app.opening.busy(), "the recording's Esc leaves it running");
        crate::keys::stop_recording(&ctx);
        app.ui.dialog = None;
        let docs = app.session.docs.len();
        app_frame(&mut app, &ctx, Vec::new());
        app_frame(&mut app, &ctx, vec![esc_key(true), esc_key(false)]);
        assert!(!app.opening.busy(), "a fresh Esc on the Start page cancels it");
        assert!(app.ui.start_tab, "the Start page stays");
        assert_eq!(app.session.docs.len(), docs);
        assert_eq!(app.status.clone().unwrap_or_default().0, "Open cancelled: a.dxf");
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
        assert_eq!(h.state().status.clone().unwrap_or_default().0, "Open cancelled: a.dxf");
        assert_eq!(seen(&a), Some(true));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The card's Cancel button reports the press.
    #[test]
    fn the_cards_cancel_button_reports_the_press() {
        use egui_kittest::{Harness, kittest::Queryable};
        let mut h = Harness::builder().with_size(egui::vec2(600., 300.)).build_ui_state(
            |ui, pressed: &mut bool| {
                if super::card(ui.ctx(), "Opening a.dxf... 1 s", "Reading objects 25 %", Some(0.25)) {
                    *pressed = true;
                }
            },
            false,
        );
        h.run_steps(2);
        assert!(!*h.state());
        h.get_by_label("Cancel").click();
        h.run_steps(2);
        assert!(*h.state(), "Cancel was pressed");
    }
}
