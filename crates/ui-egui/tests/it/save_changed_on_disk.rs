//! A user's save over a drawing file that another program changed after it was opened asks what
//! to do. The engine refuses such a save unless it says `overwrite: true`
//! (`cadcraft_engine::cmd::file::on_disk`), and a user at the GUI has no way to say that: File ▸
//! Save, Save As onto the same file, Save in the close prompt and Save Anyway in the lossy-save
//! warning ask instead.

use cadcraft_engine::Session;
use cadcraft_engine::cmd::file::{IoHooks, set_io, set_write_as};
use cadcraft_engine::doc::{Common, EntityKind, RawTag, Space, Unknown};
use cadcraft_ui_egui::save_changed::Choice;
use cadcraft_ui_egui::{CadApp, Services, autosave, closing, menus, save_changed, save_loss};
use serde_json::json;

/// The same hooks the other modules of this binary install, so whichever runs first, reading and
/// writing work the same. The Save dialog passes the default version, so SAVEAS needs the writer
/// for options too; it writes the same bytes.
fn hooks() {
    set_io(IoHooks { read: |_, _| Ok(cadcraft_engine::doc::Drawing::new_metric()), write: |_, _| Ok(WRITTEN.to_vec()), plot: None });
    set_write_as(|_, _, _| Ok(WRITTEN.to_vec()));
}

const WRITTEN: &[u8] = b"0\nSECTION\n0\nENDSEC\n0\nEOF\n";
const MINE: &[u8] = b"what was opened";
const THEIRS: &[u8] = b"what another program saved";

/// `name` opened from a file in `dir` and edited, with `services`.
fn opened(dir: &Folder, name: &str, services: Services) -> (CadApp, String) {
    hooks();
    let path = dir.file(name, MINE);
    let mut app = CadApp::new(Session::empty(), services);
    app.session.execute("open", &json!({ "path": path })).expect("open");
    app.run("line", json!({ "points": [[0, 0], [10, 0]] })).expect("draw");
    (app, path)
}

/// A folder of the test's own in the system temp directory, removed when the test ends. (The
/// shared `support/temp_dir.rs` is already a module of this binary, in `typed_open`.)
struct Folder(std::path::PathBuf);

impl Folder {
    fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("cadcraft-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create the test's folder");
        Folder(dir)
    }

    fn path_str(&self, name: &str) -> String {
        self.0.join(name).to_string_lossy().into_owned()
    }

    fn file(&self, name: &str, contents: &[u8]) -> String {
        let path = self.path_str(name);
        std::fs::write(&path, contents).expect("write a test file");
        path
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn on_disk(path: &str) -> Vec<u8> {
    std::fs::read(path).expect("read the file back")
}

fn dirty(app: &CadApp) -> bool {
    app.session.state().is_ok_and(|st| st.is_dirty())
}

#[test]
fn an_untouched_file_saves_without_asking() {
    let dir = Folder::new("disk-same");
    let (mut app, path) = opened(&dir, "plan.dxf", Services::default());
    menus::activate(&mut app, "qsave");
    assert!(!app.shows_modal());
    assert_eq!(on_disk(&path), WRITTEN);
    assert!(!dirty(&app));
}

#[test]
fn qsave_over_a_file_someone_else_saved_asks_and_overwrite_replaces_it() {
    let dir = Folder::new("disk-qsave");
    let (mut app, path) = opened(&dir, "plan.dxf", Services::default());
    std::fs::write(&path, THEIRS).unwrap();

    menus::activate(&mut app, "qsave");
    assert!(app.shows_modal(), "the save asks instead of refusing");
    let pending = app.save_changed.clone().expect("the save waits for an answer");
    assert_eq!(pending.path(), path);
    assert!(!pending.unchecked(), "the file was read and holds something else");
    assert_eq!(on_disk(&path), THEIRS, "nothing is written before the answer");

    app.answer_save_changed(Choice::Cancel);
    assert!(app.save_changed.is_none());
    assert_eq!(on_disk(&path), THEIRS, "cancel leaves their file");
    assert!(dirty(&app), "and the drawing keeps its changes");

    menus::activate(&mut app, "qsave");
    app.answer_save_changed(Choice::Overwrite);
    assert!(app.save_changed.is_none());
    assert_eq!(on_disk(&path), WRITTEN, "overwrite replaces it");
    assert!(!dirty(&app));

    // The answer covered that save: a later change on disk asks again.
    std::fs::write(&path, THEIRS).unwrap();
    app.run("line", json!({ "points": [[0, 5], [10, 5]] })).unwrap();
    menus::activate(&mut app, "qsave");
    assert!(app.save_changed.is_some(), "asked again");
}

#[test]
fn save_as_in_the_question_keeps_their_file() {
    let dir = Folder::new("disk-keep");
    let mine = dir.path_str("plan-mine.dxf");
    let to = mine.clone();
    let services = Services { pick_save: Some(Box::new(move |_| Some(to.clone()))), ..Services::default() };
    let (mut app, path) = opened(&dir, "plan.dxf", services);
    std::fs::write(&path, THEIRS).unwrap();

    menus::activate(&mut app, "qsave");
    app.answer_save_changed(Choice::SaveAs);
    assert!(app.save_changed.is_none());
    assert_eq!(on_disk(&path), THEIRS, "their file stays");
    assert_eq!(on_disk(&mine), WRITTEN, "the drawing went to the new file");
}

#[test]
fn save_as_onto_the_same_file_asks_too() {
    let dir = Folder::new("disk-saveas");
    let same = dir.path_str("plan.dxf");
    let services = Services { pick_save: Some(Box::new(move |_| Some(same.clone()))), ..Services::default() };
    let (mut app, path) = opened(&dir, "plan.dxf", services);
    std::fs::write(&path, THEIRS).unwrap();

    menus::activate(&mut app, "saveas");
    assert!(app.shows_modal(), "Save As onto the drawing's own file asks");
    assert_eq!(on_disk(&path), THEIRS);

    app.answer_save_changed(Choice::Overwrite);
    assert_eq!(on_disk(&path), WRITTEN);
    assert!(!dirty(&app));
}

#[test]
fn save_in_the_close_prompt_asks_too() {
    let dir = Folder::new("disk-close");
    let (mut app, path) = opened(&dir, "plan.dxf", Services::default());
    std::fs::write(&path, THEIRS).unwrap();

    app.request_close_all();
    assert!(app.close_prompt().is_some());
    app.answer_close(closing::Choice::Save);
    assert!(app.close_prompt().is_none());
    assert!(app.shows_modal(), "Save in the close prompt asks");
    assert_eq!(on_disk(&path), THEIRS);
    assert_eq!(app.session.docs.len(), 1, "the drawing stays open until the user answers");

    app.answer_save_changed(Choice::Overwrite);
    assert_eq!(on_disk(&path), WRITTEN);
    assert!(!dirty(&app));
}

#[test]
fn save_anyway_in_the_lossy_save_warning_asks_too() {
    let dir = Folder::new("disk-lossy");
    let (mut app, path) = opened(&dir, "plan.dwg", Services::default());
    let mline = EntityKind::Unknown(Unknown { dxf_type: "MLINE".into(), tags: vec![RawTag { code: 8, value: "0".into() }], graphics: Vec::new() });
    app.session.doc_mut().unwrap().add(&Space::Model, Common::default(), mline).unwrap();
    std::fs::write(&path, THEIRS).unwrap();

    menus::activate(&mut app, "qsave");
    assert!(app.save_loss.is_some(), "the lossy-save warning comes first");
    app.answer_save_loss(save_loss::Choice::SaveAnyway);
    assert!(app.shows_modal(), "then the changed file asks");
    assert_eq!(on_disk(&path), THEIRS);

    app.answer_save_changed(Choice::Overwrite);
    assert_eq!(on_disk(&path), WRITTEN);
}

/// Overwrite answers for the file the question named. A save under another name while the
/// question is up (the control channel, a script) moves the drawing to another file; QSAVE would
/// then write there, so the answer saves nothing.
#[test]
fn overwrite_never_writes_to_a_file_the_question_did_not_name() {
    let dir = Folder::new("disk-moved");
    let (mut app, path) = opened(&dir, "plan.dxf", Services::default());
    std::fs::write(&path, THEIRS).unwrap();
    menus::activate(&mut app, "qsave");
    assert!(app.save_changed.is_some());

    let other = dir.path_str("elsewhere.dxf");
    app.session.execute("saveas", &json!({ "path": other })).expect("a save under another name");
    let elsewhere: &[u8] = b"what is now in the other file";
    std::fs::write(&other, elsewhere).unwrap();
    app.run("line", json!({ "points": [[0, 5], [10, 5]] })).unwrap();

    app.answer_save_changed(Choice::Overwrite);
    assert!(app.save_changed.is_none());
    assert_eq!(on_disk(&other), elsewhere, "the drawing's new file was not named in the question");
    assert_eq!(on_disk(&path), THEIRS, "the file it named is no longer the drawing's");
    assert!(dirty(&app), "the drawing keeps its changes");
}

/// A DCL form owns the input: the engine refuses a save then, and a question about the file
/// would open above the form and take its clicks. File ▸ Save (Ctrl+S) and Save As onto the same
/// file ask nothing and change nothing on disk.
#[test]
fn a_save_during_a_dcl_form_asks_nothing() {
    let dir = Folder::new("disk-form");
    let target = dir.path_str("plan.dxf");
    let services = Services { pick_save: Some(Box::new(move |_| Some(target.clone()))), ..Services::default() };
    let (mut app, path) = opened(&dir, "plan.dxf", services);
    std::fs::write(&path, THEIRS).expect("another program saves");
    open_form(&mut app, &dir);
    for id in ["qsave", "ui.saveas"] {
        menus::activate(&mut app, id);
        assert!(app.save_changed.is_none() && app.save_loss.is_none(), "{id}: no question above the form");
        assert!(app.session.dialog_active(), "{id}: the form stays open");
    }
    assert_eq!(on_disk(&path), THEIRS);
}

/// Open a DCL form with OK and Cancel, as a routine does.
fn open_form(app: &mut CadApp, dir: &Folder) {
    let dcl = dir.file("probe.dcl", b"probe : dialog {\n  label = \"Probe\";\n  ok_cancel;\n}\n");
    let quoted = dcl.replace('\\', "\\\\").replace('"', "\\\"");
    assert!(app.cmdline(&format!("(progn (setq id (load_dialog \"{quoted}\")) (new_dialog \"probe\" id) (start_dialog))")).is_none());
    assert!(app.session.dialog_active(), "{:?}", app.session.log);
}

/// The host can show Save As without waiting for it (macOS), and a form can open before it
/// answers (a control request can open one). The answer then asks nothing above the form and
/// saves nothing.
#[test]
fn a_late_save_as_answer_asks_nothing_above_a_form() {
    type Done = Box<dyn FnOnce(Option<String>) + Send>;
    let dir = Folder::new("disk-form-late");
    let slot: std::rc::Rc<std::cell::RefCell<Option<Done>>> = std::rc::Rc::default();
    let s = slot.clone();
    let services = Services {
        pick_save: Some(Box::new(|_: &str| None)),
        start_pick: Some(Box::new(move |_, done| *s.borrow_mut() = Some(done))),
        ..Services::default()
    };
    let (mut app, path) = opened(&dir, "plan.dxf", services);
    menus::activate(&mut app, "ui.saveas");
    let answer = slot.borrow_mut().take().expect("the Save dialog is open");
    std::fs::write(&path, THEIRS).expect("another program saves");
    open_form(&mut app, &dir);

    answer(Some(path.clone()));
    app.logic(&egui::Context::default());
    assert!(app.save_changed.is_none() && app.save_loss.is_none(), "no question above the form");
    assert!(app.session.dialog_active(), "the form stays open");
    assert_eq!(on_disk(&path), THEIRS);
}

/// Whether one of the app's own questions (Drawing Recovery, the close prompt, the lossy-save
/// warning or the changed-file question) was drawn, as the modal on top.
fn question_drawn(app: &mut CadApp, ctx: &egui::Context) -> bool {
    let raw = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 600.0))), ..Default::default() };
    let mut out = ctx.run_ui(raw, |ui| {
        autosave::show(app, ui.ctx());
        closing::prompt(app, ui.ctx());
        save_loss::prompt(app, ui.ctx());
        save_changed::prompt(app, ui.ctx());
    });
    out.textures_delta.clear();
    // A modal shown in a pass is the top modal layer once that pass ends.
    ctx.memory(|memory| memory.top_modal_layer().is_some())
}

/// A question that is up when a form opens (a control request can open one) is a modal of its
/// own and would take the pointer from the form. It is not drawn while the form is open, keeps
/// waiting for its answer, and comes back when the form closes.
#[test]
fn a_question_up_when_a_form_opens_waits_behind_it() {
    let dir = Folder::new("disk-form-wait");
    let (mut app, path) = opened(&dir, "plan.dwg", Services::default());
    let mline = EntityKind::Unknown(Unknown { dxf_type: "MLINE".into(), tags: vec![RawTag { code: 8, value: "0".into() }], graphics: Vec::new() });
    app.session.doc_mut().unwrap().add(&Space::Model, Common::default(), mline).unwrap();
    std::fs::write(&path, THEIRS).unwrap();
    let ctx = egui::Context::default();
    let behind_a_form = |app: &mut CadApp, question: &str| {
        assert!(question_drawn(app, &ctx), "{question}: shown with no form open");
        open_form(app, &dir);
        assert!(!question_drawn(app, &ctx), "{question}: not drawn above the form");
        assert!(app.shows_modal(), "{question}: still waiting");
        app.session.cancel();
        assert!(!app.session.dialog_active());
        assert!(question_drawn(app, &ctx), "{question}: back after the form");
    };

    app.recovery.items.push(cadcraft_engine::autosave::Recoverable { path: dir.path_str("gone.sv$"), drawing: "Gone".into(), modified: 0, bytes: 1 });
    behind_a_form(&mut app, "Drawing Recovery");
    assert_eq!(app.recovery.items.len(), 1);
    app.recovery.items.clear();

    app.request_close_all();
    assert!(app.close_prompt().is_some());
    behind_a_form(&mut app, "the close prompt");
    assert!(app.close_prompt().is_some());
    app.answer_close(closing::Choice::Cancel);

    menus::activate(&mut app, "qsave");
    assert!(app.save_loss.is_some());
    behind_a_form(&mut app, "the lossy-save warning");
    app.answer_save_loss(save_loss::Choice::SaveAnyway);

    assert!(app.save_changed.as_ref().is_some_and(|q| q.path() == path));
    behind_a_form(&mut app, "the changed-file question");
    assert!(app.save_changed.as_ref().is_some_and(|q| q.path() == path));
    app.answer_save_changed(Choice::Cancel);
    assert_eq!(on_disk(&path), THEIRS);
}

/// A Save As answer is for the drawing that asked. When a form opened on another drawing while
/// the dialog was up, making the asking drawing active again would end that form: the answer is
/// refused instead, and the other drawing keeps its form.
#[test]
fn a_late_answer_for_another_drawing_leaves_its_form_alone() {
    type Done = Box<dyn FnOnce(Option<String>) + Send>;
    let dir = Folder::new("disk-form-other");
    let slot: std::rc::Rc<std::cell::RefCell<Option<Done>>> = std::rc::Rc::default();
    let s = slot.clone();
    let services = Services {
        pick_save: Some(Box::new(|_: &str| None)),
        start_pick: Some(Box::new(move |_, done| *s.borrow_mut() = Some(done))),
        ..Services::default()
    };
    let (mut app, path) = opened(&dir, "plan.dxf", services);
    menus::activate(&mut app, "ui.saveas");
    let answer = slot.borrow_mut().take().expect("the Save dialog is open");
    app.session.new_drawing(true);
    let other = app.session.state().map(|st| st.uid).expect("the other drawing");
    open_form(&mut app, &dir);

    answer(Some(path.clone()));
    app.logic(&egui::Context::default());
    assert!(app.session.dialog_active(), "the other drawing keeps its form: {:?}", app.session.log);
    assert_eq!(app.session.state().map(|st| st.uid).ok(), Some(other), "the other drawing stays active");
    assert!(app.save_changed.is_none() && app.save_loss.is_none());
    assert_eq!(on_disk(&path), MINE, "nothing was saved");
    let status = app.status.as_ref().map(|(s, _)| s.as_str()).unwrap_or_default();
    assert!(status.contains("nothing was done"), "{status}");
}

/// A close that waits for a form (it was asked for before the form opened) does nothing while
/// the form is open, even when the drawing it asked about was closed meanwhile: going on would
/// end the form and close its drawing. It goes on once the form closes.
#[test]
fn a_waiting_close_leaves_a_form_alone() {
    let dir = Folder::new("disk-form-close");
    let (mut app, _path) = opened(&dir, "plan.dxf", Services::default());
    app.session.new_drawing(true);
    app.request_close_all();
    assert!(app.close_prompt().is_some(), "Close All asks about the edited drawing");
    let asked = app.session.active;
    // A control request closes the drawing asked about and opens a form on the other one.
    app.session.execute("close", &json!({ "index": asked })).expect("close without asking");
    open_form(&mut app, &dir);
    let ctx = egui::Context::default();

    assert!(!question_drawn(&mut app, &ctx));
    assert!(app.session.dialog_active(), "the form stays open: {:?}", app.session.log);
    assert_eq!(app.session.docs.len(), 1, "its drawing stays open");

    app.session.cancel();
    let _ = question_drawn(&mut app, &ctx);
    assert!(app.session.docs.is_empty(), "Close All goes on after the form");
}
