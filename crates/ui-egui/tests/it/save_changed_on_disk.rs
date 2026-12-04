//! A user's save over a drawing file that another program changed after it was opened asks what
//! to do. The engine refuses such a save unless it says `overwrite: true`
//! (`cadcraft_engine::cmd::file::on_disk`), and a user at the GUI has no way to say that: File ▸
//! Save, Save As onto the same file, Save in the close prompt and Save Anyway in the lossy-save
//! warning ask instead.

use cadcraft_engine::Session;
use cadcraft_engine::cmd::file::{IoHooks, set_io, set_write_as};
use cadcraft_engine::doc::{Common, EntityKind, RawTag, Space, Unknown};
use cadcraft_ui_egui::save_changed::Choice;
use cadcraft_ui_egui::{CadApp, Services, closing, menus, save_loss};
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
    let dcl = dir.file("probe.dcl", b"probe : dialog {\n  label = \"Probe\";\n  ok_cancel;\n}\n");
    let quoted = dcl.replace('\\', "\\\\").replace('"', "\\\"");
    assert!(app.cmdline(&format!("(progn (setq id (load_dialog \"{quoted}\")) (new_dialog \"probe\" id) (start_dialog))")).is_none());
    assert!(app.session.dialog_active(), "{:?}", app.session.log);
    for id in ["qsave", "ui.saveas"] {
        menus::activate(&mut app, id);
        assert!(app.save_changed.is_none() && app.save_loss.is_none(), "{id}: no question above the form");
        assert!(app.session.dialog_active(), "{id}: the form stays open");
    }
    assert_eq!(on_disk(&path), THEIRS);
}
