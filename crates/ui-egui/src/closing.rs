//! Closing drawings from the UI: File ▸ Close (or typing CLOSE), a file tab's ×,
//! File ▸ Close All, and closing the app (the window's close button, File ▸ Exit, Cmd+Q).
//!
//! A drawing with unsaved changes is not closed until the user answers "Save changes to …?"
//! (Save / Don't Save / Cancel) in an in-app modal — the same on desktop and on the web, where no
//! native message box exists. Close All works through the drawings in tab order and asks about
//! each dirty one; Cancel stops it there (drawings already closed stay closed). Save closes the
//! drawing only if it really was saved. Closing the app asks the same way, and quits once every
//! drawing has been dealt with; Cancel keeps the app open.
//!
//! The prompt opens with the keyboard on Save; Tab and the arrow keys move between its buttons.
//! Enter and Space answer only when pressed for it (see `prompt_keys`).
//!
//! Programmatic `close` / `closeall` (`engine.execute`, the control channel, MCP, scripts) never
//! ask: they keep their discard semantics.

use std::collections::VecDeque;

use craft::keymap::{Chord, Key, Mods};
use craft::ui::contract::{Bind, Props, Show, ShowContainer};
use craft::ui::dialog::Dialog;
use craft::ui::display::{Shade, Text};
use craft::ui::layout_components::Stack;
use craft::ui::runtime::{focus::Initial, keys};
use craft::ui::sections::{DialogRole, FooterButton};
use serde_json::{Value, json};

use crate::CadApp;

/// Seconds a new prompt ignores Enter and Space: such a key was still meant for what was there before.
const KEY_DELAY: f64 = 0.5;

/// Frames an arrow key needs to move the focus, by the Tab it puts in the next one.
const FOCUS_FRAMES: u8 = 2;

/// The user's answer to "Save changes to …?".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    Save,
    Discard,
    Cancel,
}

/// A close request in progress.
#[derive(Clone, Debug, Default)]
pub struct Closing {
    /// Drawings (by [`cadcraft_engine::DocState::uid`]) still to close, front first.
    queue: VecDeque<u64>,
    /// The drawing the prompt is asking about (always the front of `queue`).
    asking: Option<u64>,
    /// When that prompt was first shown, in egui's time.
    shown_at: Option<f64>,
    /// That prompt takes Enter and Space.
    takes_answer_keys: bool,
    /// Quit the app once the queue is done (the window was closed).
    quit: bool,
    /// Frames until an arrow key has moved the focus; Enter and Space answer nothing meanwhile.
    focus_moves: u8,
}

impl CadApp {
    /// Close one drawing (`None`: the active one) as the user asked for it: a drawing with unsaved
    /// changes asks Save / Don't Save / Cancel first.
    pub fn request_close(&mut self, index: Option<usize>) {
        let i = index.unwrap_or(self.session.active);
        match self.session.docs.get(i) {
            Some(d) => {
                let uid = d.uid;
                self.begin_close(vec![uid]);
            }
            None => self.session.echo("Close: no drawing to close"),
        }
    }

    /// Close every drawing but the one at `keep`, asking about each one with unsaved changes.
    pub fn request_close_others(&mut self, keep: usize) {
        let uids = self.session.docs.iter().enumerate().filter(|(i, _)| *i != keep).map(|(_, d)| d.uid).collect();
        self.begin_close(uids);
    }

    /// Close every drawing as the user asked for it, asking about each one with unsaved changes.
    pub fn request_close_all(&mut self) {
        let uids = self.session.docs.iter().map(|d| d.uid).collect();
        self.begin_close(uids);
    }

    /// The app is closing (window close button, File ▸ Exit, Cmd+Q): with unsaved changes, ask
    /// about each drawing first and quit once all are dealt with. Returns whether the close has to
    /// wait (the caller then cancels the window close).
    pub fn request_quit(&mut self) -> bool {
        if self.file_providers.busy() {
            self.set_status("Finish or cancel the pending file provider operation before quitting");
            return true;
        }
        if self.quit_confirmed || !self.session.docs.iter().any(|d| d.is_dirty()) {
            return false;
        }
        if self.closing.is_none() {
            let uids = self.session.docs.iter().map(|d| d.uid).collect();
            self.closing = Some(Closing { queue: uids, quit: true, ..Closing::default() });
            self.advance_close();
        }
        true
    }

    /// Title of the drawing the close prompt is asking about, if a prompt is open.
    pub fn close_prompt(&self) -> Option<&str> {
        let uid = self.closing.as_ref()?.asking?;
        self.session.docs.iter().find(|d| d.uid == uid).map(|d| d.title.as_str())
    }

    /// Answer the open close prompt (no-op without one).
    pub fn answer_close(&mut self, choice: Choice) {
        let Some(uid) = self.closing.as_ref().and_then(|c| c.asking) else { return };
        // Its Save dialog is open (macOS): Save again or Don't Save would race it.
        if choice != Choice::Cancel && self.pending_pick.as_ref().is_some_and(|p| p.for_close) {
            self.set_status("Answer the Save dialog first.");
            return;
        }
        let i = match (choice, self.doc_index(uid)) {
            (Choice::Cancel, _) => {
                self.closing = None;
                return;
            }
            (_, None) => {
                // The drawing went away meanwhile (e.g. closed through the control channel).
                self.advance_close();
                return;
            }
            (_, Some(i)) => i,
        };
        match choice {
            Choice::Cancel => {} // handled above
            Choice::Discard => {
                self.close_front(i);
                self.advance_close();
            }
            Choice::Save => {
                // QSAVE acts on the active drawing.
                if self.session.active != i {
                    let _ = self.run("document.switch", json!({ "index": i }));
                }
                // The Block Editor's unsaved changes go into the block first (BSAVE), then the
                // drawing is saved with them.
                let r = if self.session.state().is_ok_and(|st| st.block_unsaved()) { self.run("bsave", json!({})) } else { Ok(Value::Null) };
                let waiting = self.pending_pick.is_some();
                let r = r.and_then(|_| self.run("qsave", Value::Null));
                // The Save dialog opened without waiting (macOS): closing goes on once it has
                // saved; cancelling it leaves the prompt up.
                // The dialog is bound to this drawing: if it is closed meanwhile, nothing is
                // saved and the prompt goes on with the next drawing.
                if !waiting && let Some(mut pending) = self.pending_pick.take() {
                    let then = pending.then;
                    pending.for_close = true;
                    pending.then = Box::new(move |app: &mut CadApp, path| {
                        let r = then(app, path);
                        // Unless the prompt was answered otherwise meanwhile.
                        if app.closing.as_ref().and_then(|c| c.asking) == Some(uid) {
                            // It reports the outcome itself; an error returned here would
                            // replace its message in the status bar.
                            app.close_after_save(uid, r);
                            return Ok(Value::Null);
                        }
                        r
                    });
                    self.pending_pick = Some(pending);
                    return;
                }
                self.close_after_save(uid, r);
            }
        }
    }

    /// Go on closing after the drawing `uid` was asked to save with result `r`.
    fn close_after_save(&mut self, uid: u64, r: Result<Value, String>) {
        let saved = r.is_ok() && self.doc_index(uid).and_then(|i| self.session.docs.get(i)).is_some_and(|d| !d.is_dirty());
        match (saved, self.doc_index(uid)) {
            (true, Some(i)) => {
                self.close_front(i);
                self.advance_close();
            }
            _ => {
                // Not saved (picker cancelled, save failed or unavailable): keep the
                // drawing and its edits, and stop closing.
                self.closing = None;
                let title = self.doc_index(uid).and_then(|i| self.session.docs.get(i)).map(|d| d.title.clone()).unwrap_or_default();
                let msg = match r {
                    Err(e) => format!("{title} was not saved ({e}); it stays open."),
                    Ok(_) => format!("{title} was not saved; it stays open."),
                };
                self.session.echo(msg.clone());
                self.set_status(msg);
            }
        }
    }

    fn begin_close(&mut self, uids: Vec<u64>) {
        if self.file_providers.busy() {
            self.set_status("Finish or cancel the pending file provider operation before closing");
            return;
        }
        if self.closing.is_some() {
            // A prompt is already open; it has to be answered first.
            return;
        }
        self.closing = Some(Closing { queue: uids.into(), ..Closing::default() });
        self.advance_close();
    }

    fn doc_index(&self, uid: u64) -> Option<usize> {
        self.session.docs.iter().position(|d| d.uid == uid)
    }

    /// Close the drawing at the front of the queue (at index `i`) without asking.
    fn close_front(&mut self, i: usize) {
        if let Some(c) = &mut self.closing {
            c.queue.pop_front();
            c.asking = None;
        }
        let _ = self.run("close", json!({ "index": i }));
    }

    /// Close queued drawings until one has unsaved changes (then ask) or the queue is empty.
    fn advance_close(&mut self) {
        loop {
            let Some(uid) = self.closing.as_ref().and_then(|c| c.queue.front().copied()) else {
                if self.closing.take().is_some_and(|c| c.quit) {
                    // Every drawing was saved or discarded: now the app may close.
                    self.quit_confirmed = true;
                    self.quit_requested = true;
                }
                return;
            };
            let Some(i) = self.doc_index(uid) else {
                if let Some(c) = &mut self.closing {
                    c.queue.pop_front();
                }
                continue;
            };
            if self.session.docs.get(i).is_some_and(|d| d.is_dirty()) {
                // Show the drawing being asked about.
                if self.session.active != i {
                    let _ = self.run("document.switch", json!({ "index": i }));
                }
                self.ui.start_tab = false;
                if let Some(c) = &mut self.closing {
                    c.asking = Some(uid);
                    c.shown_at = None;
                    c.takes_answer_keys = false;
                    c.focus_moves = 0;
                }
                return;
            }
            self.close_front(i);
        }
    }
}

/// The "Save changes to …?" modal while a close request waits for an answer.
pub fn prompt(app: &mut CadApp, ui: &mut egui::Ui) {
    let Some(closing) = &app.closing else { return };
    let (Some(drawing), Some(title)) = (closing.asking, app.close_prompt()) else {
        app.advance_close();
        return;
    };
    let choices = [
        (Choice::Save, crate::tl!("Save"), DialogRole::Accept),
        (Choice::Discard, crate::tl!("Don't Save"), DialogRole::Alternate),
        (Choice::Cancel, crate::tl!("Cancel"), DialogRole::Cancel),
    ];
    let shown = Dialog::prompt(crate::tl!("CADCraft"))
        .id_salt(("cc_close_prompt", drawing))
        .automation_key("cc_close_prompt")
        .opened(Bind::given(true))
        .initial_focus(Initial::Default)
        // Enter answers with the focused button only, never with Save from elsewhere.
        .close_on_enter(false)
        .buttons(choices.map(|(_, label, role)| FooterButton::new(label, role)))
        .show(ui, |ui, _| {
            Stack::new().show(ui, |ui, _| {
                Text::new(crate::tf!("Save changes to {name}?", name = title)).show(ui);
                Text::new(crate::tl!("Your changes will be lost if you don't save them.")).shade(Shade::Muted).show(ui);
            });
        });
    let moving = prompt_keys(app, ui.ctx());
    if shown.output.closed.is_some() {
        let choice = shown.output.picked.and_then(|at| choices.get(at)).map_or(Choice::Cancel, |&(choice, _, _)| choice);
        // An answer that came in one frame with an arrow key was read before the focus moved, so
        // it may be the wrong button's: it has to be given again.
        if !moving || choice == Choice::Cancel {
            app.answer_close(choice);
        }
        ui.ctx().request_repaint();
    }
}

/// The open prompt's keys. Enter and Space wait for [`KEY_DELAY`] and until both are up, so a key
/// held down or typed ahead for a command or dialog underneath can't save and close the drawing.
/// Left and Right move the focus as Shift+Tab and Tab do. Returns whether one of them came in this
/// frame; Enter and Space then also wait until the focus has moved.
fn prompt_keys(app: &mut CadApp, ctx: &egui::Context) -> bool {
    let Some(closing) = &mut app.closing else { return false };
    let owner = egui::Id::unique("cc_close_prompt_keys");
    // Holds the chord from every button in the next frame, and reads the one held in this frame.
    let take = |chord: Chord| {
        keys::capture(ctx, owner, chord);
        keys::take_claimed(ctx, owner, chord)
    };
    let mut moving = false;
    for (arrow, modifiers) in [(Key::Left, egui::Modifiers::SHIFT), (Key::Right, egui::Modifiers::NONE)] {
        if take(Chord::plain(arrow)) {
            let tab = |pressed| egui::Event::Key { key: egui::Key::Tab, physical_key: None, pressed, repeat: false, modifiers };
            app.forwarded.extend([tab(true), tab(false)]);
            closing.focus_moves = FOCUS_FRAMES;
            moving = true;
        }
    }
    let mut withhold = closing.focus_moves > 0;
    if withhold {
        closing.focus_moves -= 1;
        ctx.request_repaint();
    }
    if !closing.takes_answer_keys {
        let now = ctx.input(|i| i.time);
        let left = *closing.shown_at.get_or_insert(now) + KEY_DELAY - now;
        if left > 0.0 || keys::held(ctx).iter().any(|key| matches!(key, Key::Enter | Key::Space)) {
            withhold = true;
            if left > 0.0 {
                ctx.request_repaint_after(std::time::Duration::from_secs_f64(left));
            }
        } else {
            closing.takes_answer_keys = true;
        }
    }
    if withhold {
        // With any modifiers: a button also takes Shift+Enter.
        for key in [Key::Enter, Key::Space] {
            for held in 0..16_u8 {
                let on = |bit: u8| held & bit != 0;
                take(Chord::new(Mods { cmd: on(1), ctrl: on(2), alt: on(4), shift: on(8) }, key));
            }
        }
    }
    moving
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use cadcraft_engine::Session;
    use egui_kittest::{Harness, kittest::Queryable};
    use serde_json::json;

    use super::Choice;
    use crate::{CadApp, Services};

    fn app_with(titles: &[&str]) -> CadApp {
        let mut app = CadApp::new(Session::empty(), Services::default());
        for _ in titles {
            app.session.new_drawing(false);
        }
        for (d, t) in app.session.docs.iter_mut().zip(titles) {
            d.title = (*t).to_string();
        }
        app
    }

    fn dirty(app: &mut CadApp, i: usize) {
        app.session.execute("document.switch", &json!({ "index": i })).unwrap();
        app.session.execute("circle", &json!({ "center": [0, 0], "radius": 1 })).unwrap();
        assert!(app.session.docs[i].is_dirty());
    }

    fn titles(app: &CadApp) -> Vec<String> {
        app.session.docs.iter().map(|d| d.title.clone()).collect()
    }

    type Done = Box<dyn FnOnce(Option<String>) + Send>;

    /// The host shows its Save dialog without waiting (macOS): the callback that answers it.
    fn deferred_save(app: &mut CadApp) -> std::rc::Rc<std::cell::RefCell<Option<Done>>> {
        let slot: std::rc::Rc<std::cell::RefCell<Option<Done>>> = std::rc::Rc::default();
        let s = slot.clone();
        app.services = Services {
            pick_save: Some(Box::new(|_: &str| None)),
            start_pick: Some(Box::new(move |_, done| *s.borrow_mut() = Some(done))),
            ..Services::default()
        };
        slot
    }

    /// Frames that outlast the time a new prompt ignores Enter and Space.
    const SETTLE: usize = 60;

    /// The prompt alone in a test window, at 60 frames a second. Nothing is being closed yet.
    fn prompt_harness(app: CadApp) -> Harness<'static, CadApp> {
        Harness::builder()
            .with_context_setup(crate::framework::install_headless)
            .with_size(egui::vec2(800.0, 600.0))
            .with_step_dt(1.0 / 60.0)
            .build_ui_state(|ui, app: &mut CadApp| super::prompt(app, ui), app)
    }

    /// Runs `n` frames as the app does, each through its raw input hook.
    fn steps(h: &mut Harness<'_, CadApp>, n: usize) {
        for _ in 0..n {
            let ctx = h.ctx.clone();
            let mut raw = std::mem::take(h.input_mut());
            h.state_mut().raw_input_hook(&ctx, &mut raw);
            *h.input_mut() = raw;
            h.run_steps(1);
        }
    }

    fn key_event(key: egui::Key, pressed: bool, repeat: bool) -> egui::Event {
        egui::Event::Key { key, physical_key: None, pressed, repeat, modifiers: egui::Modifiers::NONE }
    }

    /// Shift goes down, `key` is pressed, both come up.
    fn shift_tap(h: &mut Harness<'_, CadApp>, key: egui::Key) {
        let with = |pressed| egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::SHIFT };
        h.input_mut().events.extend([egui::Event::ModifiersChanged(egui::Modifiers::SHIFT), with(true), with(false)]);
        steps(h, 1);
        h.input_mut().events.push(egui::Event::ModifiersChanged(egui::Modifiers::NONE));
        steps(h, 2);
    }

    fn tap(h: &mut Harness<'_, CadApp>, key: egui::Key) {
        h.input_mut().events.extend([key_event(key, true, false), key_event(key, false, false)]);
        steps(h, 3);
    }

    fn on_button(h: &Harness<'_, CadApp>, label: &str) -> bool {
        h.get_by_role_and_label(egui::accesskit::Role::Button, label).is_focused()
    }

    #[test]
    fn closing_waits_for_an_explicit_save() {
        let mut app = app_with(&["A", "B"]);
        let answer = deferred_save(&mut app);
        dirty(&mut app, 0);
        let mut h = prompt_harness(app);
        h.state_mut().request_close(Some(0));
        steps(&mut h, 4);
        tap(&mut h, egui::Key::Enter);
        assert!(answer.borrow().is_none(), "an Enter typed as the prompt opens must not start saving");
        assert_eq!(h.state().close_prompt(), Some("A"));
        h.get_by_role_and_label(egui::accesskit::Role::Button, crate::tl!("Save")).click();
        steps(&mut h, 3);
        assert!(answer.borrow().is_some(), "choosing Save opens the Save dialog");
    }

    /// #5608: the prompt opens on Save. An Enter or Space typed as it opens was meant for a command
    /// or dialog underneath, so it doesn't save; one pressed later does.
    #[test]
    fn the_prompt_opens_on_save_and_ignores_a_key_typed_ahead() {
        for key in [egui::Key::Enter, egui::Key::Space] {
            let mut app = app_with(&["A", "B"]);
            let answer = deferred_save(&mut app);
            dirty(&mut app, 0);
            let mut h = prompt_harness(app);
            h.state_mut().request_close(Some(0));
            steps(&mut h, 4);
            assert!(on_button(&h, crate::tl!("Save")), "{key:?}: Save has the keyboard");
            tap(&mut h, key);
            assert!(answer.borrow().is_none(), "{key:?}: typed ahead, it must not start saving");
            assert_eq!(h.state().close_prompt(), Some("A"), "{key:?}");
            steps(&mut h, SETTLE);
            tap(&mut h, key);
            assert!(answer.borrow().is_some(), "{key:?}: pressed for the prompt, it saves");
        }
    }

    /// #5608: a button takes Shift+Enter as Enter, so that waits too.
    #[test]
    fn a_key_typed_ahead_with_shift_does_not_answer() {
        for key in [egui::Key::Enter, egui::Key::Space] {
            let mut app = app_with(&["A", "B"]);
            let answer = deferred_save(&mut app);
            dirty(&mut app, 0);
            let mut h = prompt_harness(app);
            h.state_mut().request_close(Some(0));
            steps(&mut h, 4);
            shift_tap(&mut h, key);
            assert!(answer.borrow().is_none(), "Shift+{key:?}: typed ahead, it must not start saving");
            assert_eq!(h.state().close_prompt(), Some("A"), "Shift+{key:?}");
        }
    }

    /// #5608: Enter or Space that comes with the key that moves the focus, in one frame or in the
    /// next, does not give the answer of the button the focus was on.
    #[test]
    fn an_answer_typed_as_the_focus_moves_is_not_the_old_buttons() {
        for away in [egui::Key::ArrowRight, egui::Key::ArrowLeft, egui::Key::Tab] {
            for key in [egui::Key::Enter, egui::Key::Space] {
                for apart in 0..3 {
                    let mut app = app_with(&["A", "B"]);
                    let answer = deferred_save(&mut app);
                    dirty(&mut app, 0);
                    let mut h = prompt_harness(app);
                    h.state_mut().request_close(Some(0));
                    steps(&mut h, SETTLE);
                    h.input_mut().events.extend([key_event(away, true, false), key_event(away, false, false)]);
                    steps(&mut h, apart);
                    tap(&mut h, key);
                    assert!(answer.borrow().is_none(), "{away:?}, {key:?} {apart} frames later: Save had lost the focus");
                }
            }
        }
    }

    /// #5608: a key already down when the prompt opens answers nothing until it is pressed again.
    #[test]
    fn a_key_held_as_the_prompt_opens_does_not_answer_it() {
        for key in [egui::Key::Enter, egui::Key::Space] {
            let mut app = app_with(&["A", "B"]);
            let answer = deferred_save(&mut app);
            dirty(&mut app, 0);
            let mut h = prompt_harness(app);
            h.input_mut().events.push(key_event(key, true, false));
            steps(&mut h, 1);
            h.state_mut().request_close(Some(0));
            for _ in 0..SETTLE {
                h.input_mut().events.push(key_event(key, true, true));
                steps(&mut h, 1);
            }
            assert!(answer.borrow().is_none(), "{key:?}: still held, it must not start saving");
            assert_eq!(h.state().close_prompt(), Some("A"), "{key:?}");
            h.input_mut().events.push(key_event(key, false, false));
            steps(&mut h, 3);
            tap(&mut h, key);
            assert!(answer.borrow().is_some(), "{key:?}: pressed again, it saves");
        }
    }

    /// #5608: Tab and the arrow keys move between the buttons, and Enter gives the focused answer.
    #[test]
    fn tab_and_arrows_move_between_the_answers() {
        use egui::Key;

        let mut app = app_with(&["A", "B"]);
        dirty(&mut app, 0);
        let mut h = prompt_harness(app);
        h.state_mut().request_close(Some(0));
        steps(&mut h, SETTLE);
        for (away, back) in [(Key::ArrowRight, Key::ArrowLeft), (Key::ArrowLeft, Key::ArrowRight), (Key::Tab, Key::ArrowLeft)] {
            tap(&mut h, away);
            assert!(!on_button(&h, crate::tl!("Save")), "{away:?} leaves Save");
            tap(&mut h, back);
            assert!(on_button(&h, crate::tl!("Save")), "{back:?} goes back to Save");
        }
        // The order of the buttons is the platform's.
        for _ in 0..4 {
            if !on_button(&h, crate::tl!("Don't Save")) {
                tap(&mut h, Key::ArrowRight);
            }
        }
        assert!(on_button(&h, crate::tl!("Don't Save")));
        tap(&mut h, Key::Enter);
        assert!(h.state().close_prompt().is_none());
        assert_eq!(titles(h.state()), ["B"], "Don't Save closed the drawing");
    }

    /// While the prompt's Save dialog is open, Don't Save (or Save again) does not race it; when
    /// the save then fails, the prompt's own "was not saved" message is what the status bar shows.
    #[test]
    fn the_close_prompt_waits_for_its_save_dialog() {
        let mut app = app_with(&["A", "B"]);
        let answer = deferred_save(&mut app);
        dirty(&mut app, 0);
        app.request_close(Some(0));
        app.answer_close(Choice::Save);
        assert!(answer.borrow().is_some(), "the Save dialog is open");
        app.answer_close(Choice::Discard);
        app.answer_close(Choice::Save);
        assert_eq!(titles(&app), ["A", "B"], "Don't Save waits for the Save dialog");
        assert_eq!(app.close_prompt(), Some("A"));

        let nowhere = std::env::temp_dir().join(format!("cadcraft-no-such-dir-{}", std::process::id())).join("A.dxf");
        answer.borrow_mut().take().unwrap()(Some(nowhere.to_string_lossy().to_string()));
        app.finish_pick(&egui::Context::default());
        assert_eq!(titles(&app), ["A", "B"], "not saved, so not closed");
        assert!(app.session.docs[0].is_dirty());
        let status = app.status.as_ref().map(|(s, _)| s.as_str()).unwrap_or_default();
        assert!(status.starts_with("A was not saved") && status.ends_with("it stays open."), "{status}");
    }

    #[test]
    fn clean_drawing_closes_without_prompt() {
        let mut app = app_with(&["A", "B"]);
        app.request_close(Some(0));
        assert!(app.closing.is_none());
        assert_eq!(titles(&app), ["B"]);
    }

    #[test]
    fn dirty_drawing_prompts_and_cancel_keeps_it() {
        let mut app = app_with(&["A", "B"]);
        dirty(&mut app, 1);
        crate::menus::activate(&mut app, "close"); // File > Close
        assert_eq!(app.close_prompt(), Some("B"));
        assert_eq!(titles(&app), ["A", "B"]);
        app.answer_close(Choice::Cancel);
        assert!(app.closing.is_none());
        assert_eq!(titles(&app), ["A", "B"]);
        assert!(app.session.docs[1].is_dirty(), "edits survive Cancel");
    }

    #[test]
    fn discard_closes_the_dirty_drawing() {
        let mut app = app_with(&["A", "B"]);
        dirty(&mut app, 0);
        app.request_close(Some(0)); // tab ×
        assert_eq!(app.close_prompt(), Some("A"));
        app.answer_close(Choice::Discard);
        assert!(app.closing.is_none());
        assert_eq!(titles(&app), ["B"]);
    }

    #[test]
    fn unsuccessful_save_keeps_the_drawing() {
        // Untitled drawing and no save picker (the web today): nothing gets saved.
        let mut app = app_with(&["A"]);
        dirty(&mut app, 0);
        app.request_close(None);
        app.answer_close(Choice::Save);
        assert!(app.closing.is_none());
        assert_eq!(titles(&app), ["A"]);
        assert!(app.session.docs[0].is_dirty());
    }

    #[test]
    fn save_on_close_puts_the_block_editor_changes_into_the_block_first() {
        let mut app = app_with(&["A"]);
        let l = app.session.execute("line", &json!({ "points": [[0, 0], [1, 0]] })).unwrap()["handles"][0].clone();
        app.session.execute("block", &json!({ "name": "B", "base": [0, 0], "handles": [l] })).unwrap();
        app.session.execute("bedit", &json!({ "name": "B" })).unwrap();
        app.session.execute("line", &json!({ "points": [[0, 0], [0, 1]] })).unwrap();
        assert!(app.session.docs[0].block_unsaved());
        app.request_close(None);
        assert_eq!(app.close_prompt(), Some("A"));
        app.answer_close(Choice::Save);
        // The untitled drawing can't be saved here, so it stays open, but the block has the change.
        let st = &app.session.docs[0];
        assert!(!st.block_unsaved());
        assert_eq!(st.drawing().block("B").unwrap().entities.len(), 2);
    }

    #[test]
    fn close_all_asks_per_dirty_drawing_and_cancel_stops() {
        let mut app = app_with(&["A", "B", "C", "D"]);
        dirty(&mut app, 1);
        dirty(&mut app, 3);
        app.cmdline("CLOSEALL");
        // A is clean and closes; B asks.
        assert_eq!(app.close_prompt(), Some("B"));
        assert_eq!(titles(&app), ["B", "C", "D"]);
        app.answer_close(Choice::Discard);
        // C is clean and closes; D asks.
        assert_eq!(app.close_prompt(), Some("D"));
        app.answer_close(Choice::Cancel);
        assert!(app.closing.is_none());
        assert_eq!(titles(&app), ["D"]);
        assert!(app.session.docs[0].is_dirty());
    }

    #[test]
    fn quitting_asks_about_each_dirty_drawing_then_quits() {
        let mut app = app_with(&["A", "B", "C"]);
        assert!(!app.request_quit(), "nothing unsaved: quit right away");
        dirty(&mut app, 0);
        dirty(&mut app, 2);
        assert!(app.request_quit(), "unsaved changes hold the window open");
        assert_eq!(app.close_prompt(), Some("A"));
        app.answer_close(Choice::Discard);
        assert_eq!(app.close_prompt(), Some("C"));
        assert!(!app.quit_requested);
        app.answer_close(Choice::Discard);
        assert!(app.closing.is_none());
        assert!(app.quit_requested && app.quit_confirmed);
        assert!(!app.request_quit(), "the confirmed close goes through");
    }

    #[test]
    fn cancel_keeps_the_app_open() {
        let mut app = app_with(&["A"]);
        dirty(&mut app, 0);
        assert!(app.request_quit());
        app.answer_close(Choice::Cancel);
        assert!(app.closing.is_none());
        assert!(!app.quit_requested && !app.quit_confirmed);
        assert_eq!(titles(&app), ["A"]);
        assert!(app.session.docs[0].is_dirty());
    }

    /// One frame in which the window manager asks to close the window; returns whether the app
    /// cancelled the close.
    fn close_frame(app: &mut CadApp, ctx: &egui::Context) -> bool {
        use egui::{ViewportCommand, ViewportEvent, ViewportId, ViewportInfo};
        let mut input = egui::RawInput::default();
        input.viewports.insert(ViewportId::ROOT, ViewportInfo { events: vec![ViewportEvent::Close], ..Default::default() });
        let mut out = ctx.run_ui(input, |ui| {
            app.logic(ui.ctx());
            app.close_path(ui.ctx());
        });
        out.textures_delta.clear();
        out.viewport_output.get(&ViewportId::ROOT).is_some_and(|v| v.commands.contains(&ViewportCommand::CancelClose))
    }

    /// Issue #34: closing the window with unsaved changes asks first instead of losing them.
    #[test]
    fn window_close_with_unsaved_changes_is_held() {
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        let mut app = app_with(&["A"]);
        // Only the app's decision: a close that goes ahead ends in the platform's quit, which macOS answers by cancelling it.
        assert!(!app.request_quit(), "a saved drawing closes without asking");
        dirty(&mut app, 0);
        assert!(close_frame(&mut app, &ctx), "unsaved changes must cancel the close");
        assert_eq!(app.close_prompt(), Some("A"));
    }

    /// Programmatic quit (control channel `app.quit`) never asks.
    #[test]
    fn programmatic_quit_skips_the_prompt() {
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        let mut app = app_with(&["A"]);
        dirty(&mut app, 0);
        let (req, _rx) = crate::control::ControlRequest::new("app.quit", json!({}));
        let _ = crate::control::handle(&mut app, &ctx, &req);
        assert!(!app.request_quit());
        assert!(app.closing.is_none());
    }

    #[test]
    fn programmatic_close_never_prompts() {
        let mut app = app_with(&["A", "B", "C"]);
        dirty(&mut app, 0);
        dirty(&mut app, 1);
        // engine.execute / control channel: JSON parameters run the command as before (discard).
        app.run("close", json!({ "index": 0 })).unwrap();
        assert!(app.closing.is_none());
        assert_eq!(titles(&app), ["B", "C"]);
        app.run("closeall", json!({})).unwrap();
        assert!(app.closing.is_none());
        assert!(app.session.docs.is_empty());
    }

    /// CLOSE typed with the Greek keyboard layout active (ΨΛΟΣΕ) is the interface's CLOSE, which
    /// asks about unsaved changes, not the engine's, which closes at once. A Greek word that is a
    /// command of its own stays that command.
    #[test]
    fn close_typed_with_the_greek_layout_asks_before_it_closes() {
        let mut app = app_with(&["A", "B"]);
        dirty(&mut app, 1);
        app.cmdline("ΨΛΟΣΕ");
        assert_eq!(app.close_prompt(), Some("B"));
        assert_eq!(titles(&app), ["A", "B"]);
        app.answer_close(Choice::Cancel);
        assert!(app.closing.is_none());

        // The drawing's LISP defines a command of that Greek name: typing it runs that command.
        app.cmdline("(defun c:ΨΛΟΣΕ () (princ))");
        app.cmdline("ΨΛΟΣΕ");
        assert!(app.closing.is_none());
        assert_eq!(titles(&app), ["A", "B"]);
        assert!(app.session.docs[1].is_dirty());
    }
}
