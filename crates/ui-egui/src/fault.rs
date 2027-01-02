//! What happens when the interface panics. Commands already run under their own guard
//! (`cadcraft_engine::guard`); this one covers the rest of the frame, so a panic in a panel keeps
//! the user's work: every drawing with unsaved changes is autosaved at once and the app says so.
//! A panic that keeps coming back leaves a plain window that only closes, with the recovery copies
//! kept for the next start. A panic hook writes a report for each, which stays on this machine.
//! None of this helps on the web, where a panic aborts.

use std::panic::{AssertUnwindSafe, catch_unwind};

use craft::ui::contract::{Bind, Show, ShowContainer};
use craft::ui::dialog::Dialog;
use craft::ui::display::{Shade, Text};
use craft::ui::runtime::focus::Initial;
use craft::ui::sections::{DialogRole, FooterButton, Section};
use craft::ui::style::TypeRole;
use craft::ui::text::SelectableText;

use crate::{CadApp, now_ms};

/// Where crash reports go, under the settings folder.
pub const REPORT_DIR: &str = "crash-reports";
/// This many panics, each within [`QUIET_MS`] of the last, and the interface is given up on.
const MAX_STRIKES: u32 = 3;
/// A stretch this long without a panic means the app has recovered.
const QUIET_MS: f64 = 5_000.0;

/// Panics caught around the frame.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct UiFault {
    /// The last panic's message, until the user dismisses the notice.
    pub message: Option<String>,
    /// Drawings autosaved because of panics so far.
    pub autosaved: usize,
    /// Panics in the current run of them.
    pub strikes: u32,
    /// When the last one happened.
    pub last_ms: f64,
    /// The interface keeps panicking: it no longer runs, and recovery copies are kept on exit.
    pub broken: bool,
}

impl CadApp {
    /// [`CadApp::logic`] under the panic guard.
    pub fn guarded_logic(&mut self, ctx: &egui::Context) {
        let roots = self.agent_input_roots.clone();
        // A long agent routine can span many heartbeats. Only maintain locks the window
        // already owns here. Claims, releases and agent work stay inside the agent's roots.
        #[cfg(not(target_arch = "wasm32"))]
        if roots.is_some() && ctx.current_pass_index() == 0 {
            self.guarded(ctx, |app| {
                if let Some(saver) = &mut app.autosave {
                    saver.refresh_held_drawing_locks();
                }
            });
        }
        cadcraft_engine::file_access::confine(roots.as_ref(), || self.guarded(ctx, |app| app.logic(ctx)));
    }

    /// [`CadApp::ui`] under the panic guard, then the notice about any panic. Once the interface
    /// has been given up on, only the window that closes the app is drawn.
    pub fn guarded_ui(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let roots = self.agent_input_roots.clone();
        cadcraft_engine::file_access::confine(roots.as_ref(), || self.guarded(&ctx, |app| app.ui(ui)));
        // The input an agent queued has been handled and its LISP routine has ended: what the
        // person does next is theirs.
        if self.synthetic.is_empty() && !self.synthetic_injected && !self.session.lisp_running() {
            self.agent_input_roots = None;
        }
        self.show_fault(&ctx);
    }

    /// The notice about a caught panic, or the window that closes the app.
    pub fn show_fault(&mut self, ctx: &egui::Context) {
        if self.fault.broken {
            broken_window(self, ctx);
        } else {
            notice(self, ctx);
        }
    }

    /// Run `frame`; a panic in it autosaves unsaved drawings instead of ending the app.
    pub fn guarded(&mut self, ctx: &egui::Context, frame: impl FnOnce(&mut CadApp)) {
        if self.fault.broken {
            return;
        }
        if let Err(p) = catch_unwind(AssertUnwindSafe(|| frame(self))) {
            let message = p.downcast_ref::<&str>().map(ToString::to_string).or_else(|| p.downcast_ref::<String>().cloned());
            self.on_panic(ctx, message.unwrap_or_else(|| "panic".into()));
        }
    }

    fn on_panic(&mut self, ctx: &egui::Context, message: String) {
        let now = now_ms();
        let fault = &mut self.fault;
        fault.strikes = if now - fault.last_ms < QUIET_MS { fault.strikes + 1 } else { 1 };
        fault.last_ms = now;
        fault.broken = fault.strikes >= MAX_STRIKES;
        log::error!("the interface panicked: {message}");
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(saver) = &mut self.autosave {
            let session = &self.session;
            // The save is the point of being here: a panic inside it must not end the app either.
            self.fault.autosaved += catch_unwind(AssertUnwindSafe(|| saver.emergency_save(session))).unwrap_or(0);
        }
        self.fault.message = Some(message);
        ctx.request_repaint();
    }
}

/// The notice after a panic. It doesn't block the drawing: the user needs to be able to save.
fn notice(app: &mut CadApp, ctx: &egui::Context) {
    let Some(message) = &app.fault.message else { return };
    let dismiss = crate::modal::notice(ctx, app.canvas.rect, "cc_fault_notice", crate::tl!("Internal error"), |ui| {
        Text::new(crate::tl!("Part of CADCraft failed, and the app kept running.")).show(ui);
        Text::new(saved_text(app.fault.autosaved)).show(ui);
        Text::new(crate::tl!("Save your work and restart CADCraft.")).role(TypeRole::BodyStrong).show(ui);
        details(ui, message);
    });
    if dismiss {
        app.fault.message = None;
    }
}

/// All that's left once the interface keeps panicking.
fn broken_window(app: &CadApp, ctx: &egui::Context) {
    let mut ui = egui::Ui::new(ctx.clone(), egui::Id::unique("cc_fault_broken"), egui::UiBuilder::new());
    // Do not focus Close CADCraft or accept bare Enter: a user typing a command when the
    // interface fails must not close the app before reading the message.
    let shown = Dialog::prompt(crate::tl!("CADCraft has to close"))
        .opened(Bind::given(true))
        .closable(false)
        .initial_focus(Initial::Keep)
        .close_on_enter(false)
        .buttons([FooterButton::new(crate::tl!("Close CADCraft"), DialogRole::Accept)])
        .show(&mut ui, |ui, _| {
            Text::new(crate::tl!("Part of CADCraft keeps failing, so it can't continue.")).show(ui);
            Text::new(saved_text(app.fault.autosaved)).show(ui);
            Text::new(crate::tl!("Drawing Recovery offers them at the next start.")).role(TypeRole::BodyStrong).show(ui);
            if let Some(message) = &app.fault.message {
                details(ui, message);
            }
        });
    if shown.output.picked.is_some() {
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }
}

fn saved_text(autosaved: usize) -> String {
    match autosaved {
        0 => crate::tl!("No drawing needed a new recovery copy.").to_string(),
        1 => crate::tl!("A recovery copy of the drawing with unsaved changes was autosaved.").to_string(),
        k => crate::tf!("Recovery copies of {count} drawings with unsaved changes were autosaved.", count = k),
    }
}

fn details(ui: &mut egui::Ui, message: &str) {
    ui.add_space(4.0);
    Section::new(crate::tl!("Details")).quiet_header().initially_open(false).show(ui, |ui, _| {
        SelectableText::new(crate::tl!("Details"), message).multiline().mono().shade(Shade::Muted).show(ui);
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(path) = report::last() {
            let report = crate::tf!("Report: {path}", path = path.display());
            SelectableText::new(crate::tl!("Report"), &report).multiline().mono().shade(Shade::Muted).show(ui);
        }
    });
}

#[cfg(not(target_arch = "wasm32"))]
pub use report::install_report_hook;

#[cfg(not(target_arch = "wasm32"))]
mod report {
    use std::fmt::Write as _;
    use std::panic::PanicHookInfo;
    use std::path::{Path, PathBuf};
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    /// Reports one run may write: a panic every frame must not fill the disk.
    const MAX_PER_RUN: u32 = 5;
    /// Reports kept in the folder.
    const KEEP: usize = 20;

    static WRITTEN: AtomicU32 = AtomicU32::new(0);
    static LAST: Mutex<Option<PathBuf>> = Mutex::new(None);

    /// The report of the latest panic, once one was written.
    pub(super) fn last() -> Option<PathBuf> {
        LAST.lock().ok().and_then(|g| g.clone())
    }

    /// Write a report into `dir` for every panic, on any thread, before the hook already in
    /// place runs. Panics that a guard then catches get one too: they are still bugs. A panic that
    /// can't be reported goes on as it would have: a report never makes things worse.
    pub fn install_report_hook(dir: PathBuf) {
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            if WRITTEN.fetch_add(1, Ordering::Relaxed) < MAX_PER_RUN
                && let Ok(path) = write_report(&dir, info)
                && let Ok(mut last) = LAST.lock()
            {
                *last = Some(path);
            }
            previous(info);
        }));
    }

    fn write_report(dir: &Path, info: &PanicHookInfo<'_>) -> std::io::Result<PathBuf> {
        std::fs::create_dir_all(dir)?;
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
        let mut text = String::new();
        let _ = writeln!(text, "CADCraft {} on {} {}", crate::dialogs::build_version(), std::env::consts::OS, std::env::consts::ARCH);
        let _ = writeln!(text, "Time: {} UTC", crate::autosave::utc(now.as_secs()));
        let _ = writeln!(text, "Thread: {}", std::thread::current().name().unwrap_or("unnamed"));
        if let Some(l) = info.location() {
            let _ = writeln!(text, "Location: {}:{}:{}", l.file(), l.line(), l.column());
        }
        let _ = writeln!(text, "Message: {}", info.payload_as_str().unwrap_or("(not text)"));
        let _ = writeln!(text, "\n{}", std::backtrace::Backtrace::force_capture());
        let path = dir.join(format!("crash-{:012x}-{}.txt", now.as_millis(), std::process::id()));
        cadcraft_engine::atomic_write::write_atomic(&path, text.as_bytes())?;
        prune(dir);
        Ok(path)
    }

    /// Keep the newest [`KEEP`] reports. Names start with the time, so they sort by age.
    fn prune(dir: &Path) {
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        let mut reports: Vec<PathBuf> = entries
            .flatten()
            .take(10_000)
            .map(|e| e.path())
            .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("crash-") && n.ends_with(".txt")))
            .collect();
        reports.sort();
        let extra = reports.len().saturating_sub(KEEP);
        for old in reports.drain(..extra) {
            let _ = std::fs::remove_file(old);
        }
    }
}

#[cfg(test)]
mod tests {
    use cadcraft_engine::Session;
    use egui::{Event, Key, Modifiers, PointerButton, Pos2, Rect, ViewportCommand, ViewportId, pos2, vec2};

    use crate::{CadApp, Services};

    fn run_frame(app: &mut CadApp, ctx: &egui::Context, time: f64, events: Vec<Event>) -> (bool, Option<egui::accesskit::TreeUpdate>) {
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0))),
            time: Some(time),
            focused: true,
            events,
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| app.show_fault(ui.ctx()));
        out.textures_delta.clear();
        let closed = out.viewport_output.get(&ViewportId::ROOT).is_some_and(|v| v.commands.contains(&ViewportCommand::Close));
        (closed, out.platform_output.accesskit_update)
    }

    fn key_tap(key: Key) -> Vec<Event> {
        vec![
            Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE },
            Event::Key { key, physical_key: None, pressed: false, repeat: false, modifiers: Modifiers::NONE },
        ]
    }

    #[test]
    fn broken_window_ignores_bare_enter_and_space_until_close_is_chosen() {
        let mut app = CadApp::new(Session::new(), Services::default());
        app.fault.broken = true;
        app.fault.message = Some("repeated panic".into());

        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        crate::framework::install_headless(&ctx);

        let mut time = 0.0;
        let mut close_center = None;
        for _ in 0..4 {
            time += 0.05;
            let (closed, update) = run_frame(&mut app, &ctx, time, vec![]);
            assert!(!closed, "opening the fault window must not close the app");
            if let Some(update) = update {
                for (_, node) in update.nodes {
                    if node.role() == egui::accesskit::Role::Button
                        && node.label() == Some("Close CADCraft")
                        && let Some(bounds) = node.bounds()
                    {
                        close_center = Some(pos2(((bounds.x0 + bounds.x1) * 0.5) as f32, ((bounds.y0 + bounds.y1) * 0.5) as f32));
                    }
                }
            }
        }
        assert!(ctx.memory(|m| m.focused()).is_none(), "Close CADCraft must not take initial focus");
        let close_pos = close_center.expect("Close CADCraft button has AccessKit bounds");

        // Bare Enter must not close the app.
        for events in [key_tap(Key::Enter), vec![], vec![]] {
            time += 0.05;
            let (closed, _) = run_frame(&mut app, &ctx, time, events);
            assert!(!closed, "bare Enter must not close CADCraft from the fault window");
        }

        // Bare Space must not close the app either.
        for events in [key_tap(Key::Space), vec![], vec![]] {
            time += 0.05;
            let (closed, _) = run_frame(&mut app, &ctx, time, events);
            assert!(!closed, "bare Space must not close CADCraft from the fault window");
        }

        // Explicitly clicking Close CADCraft closes the app.
        let mut closed = false;
        for events in [
            vec![Event::PointerMoved(close_pos)],
            vec![Event::PointerButton { pos: close_pos, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE }],
            vec![Event::PointerButton { pos: close_pos, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE }],
            vec![],
        ] {
            time += 0.05;
            closed |= run_frame(&mut app, &ctx, time, events).0;
        }
        assert!(closed, "clicking Close CADCraft closes the app");
    }
}
