//! A user's save over a drawing file that another program changed after it was opened asks what
//! to do. The engine refuses such a save unless it says `overwrite: true`
//! (`cadcraft_engine::cmd::file::on_disk`), and a user at the GUI has no way to say that: File ▸
//! Save, Save As onto the same file, Save in the close prompt and Save Anyway in the lossy-save
//! warning ask instead.

use cadcraft_engine::Session;
use cadcraft_engine::cmd::file::{IoHooks, set_io, set_write_as};
use cadcraft_engine::doc::{Common, EntityKind, RawTag, Space, Unknown};
use cadcraft_ui_egui::save_changed::Choice;
use cadcraft_ui_egui::{CadApp, Services, closing, menus, save_loss, saveas};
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
pub(crate) const THEIRS: &[u8] = b"what another program saved";

/// `name` opened from a file in `dir` and edited, with `services`.
pub(crate) fn opened(dir: &Folder, name: &str, services: Services) -> (CadApp, String) {
    hooks();
    let path = dir.file(name, MINE);
    let mut app = CadApp::new(Session::empty(), services);
    app.session.execute("open", &json!({ "path": path })).expect("open");
    app.run("line", json!({ "points": [[0, 0], [10, 0]] })).expect("draw");
    (app, path)
}

/// A folder of the test's own in the system temp directory, removed when the test ends. (The
/// shared `support/temp_dir.rs` is already a module of this binary, in `typed_open`.)
pub(crate) struct Folder(std::path::PathBuf);

impl Folder {
    pub(crate) fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("cadcraft-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create the test's folder");
        Folder(dir)
    }

    pub(crate) fn path_str(&self, name: &str) -> String {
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

fn control(app: &mut CadApp, method: &str, params: serde_json::Value) -> serde_json::Value {
    use cadcraft_ui_egui::control::{ControlRequest, Outcome, handle};

    let (request, _reply) = ControlRequest::new(method, params);
    let Outcome::Done(r) = handle(app, &egui::Context::default(), &request) else { panic!("expected a command reply") };
    r
}

#[test]
fn a_window_refuses_automated_saves_over_another_lock_but_a_person_can_save() {
    let dir = Folder::new("disk-control-lock");
    let (mut app, path) = opened(&dir, "plan.dxf", Services::default());
    app.session.lock_instance = Some("this-window".into());
    dir.file(".plan.dxf.cadcraft-lock", br#"{"user":"anna","host":"WS1","instance":"another-window","opened":1}"#);

    for (method, params) in [
        ("app.save", json!({})),
        ("engine.execute", json!({"command": "saveas", "params": {"path": path}})),
        ("engine.execute", json!({"command": "qsave"})),
    ] {
        let r = control(&mut app, method, params);
        assert_eq!(r["ok"], false, "{r}");
        assert!(r["error"].as_str().unwrap().contains("anna on WS1"), "{r}");
        assert_eq!(on_disk(&path), MINE);
        assert!(dirty(&app));
    }

    let typed = control(&mut app, "cmdline.input", json!({"text": "QSAVE"}));
    assert!(typed.to_string().contains("anna on WS1"), "{typed}");
    assert_eq!(on_disk(&path), MINE);
    control(&mut app, "ui.menu.invoke", json!({"command": "qsave"}));
    assert_eq!(on_disk(&path), MINE);
    assert!(dirty(&app));

    // An unconfined control client can also queue a shortcut, handled in the next frame.
    let ctx = egui::Context::default();
    cadcraft_ui_egui::framework::install_headless(&ctx);
    let before = app.session.log_mark();
    assert_eq!(control(&mut app, "ui.key", json!({"key": "S", "cmd": true}))["ok"], true);
    let mut raw = egui::RawInput::default();
    app.raw_input_hook(&ctx, &mut raw);
    app.before_input(&ctx);
    let mut output = ctx.run_ui(raw, |ui| {
        app.logic(ui.ctx());
        app.ui(ui);
    });
    output.textures_delta.clear(); // This headless frame has no renderer.
    assert!(app.session.log_since(before).iter().any(|line| line.contains("anna on WS1")));
    assert_eq!(on_disk(&path), MINE);
    assert!(dirty(&app));

    // The failed request must not change the policy for the next action at the window.
    let before = app.session.log_mark();
    menus::activate(&mut app, "qsave");
    assert_eq!(on_disk(&path), WRITTEN);
    assert!(!dirty(&app));
    assert!(app.session.log_since(before).iter().any(|line| line.contains("anna on WS1")));
    app.run("line", json!({"points": [[1, 0], [1, 1]]})).unwrap();
    let r = control(&mut app, "app.save", json!({"overwrite": true}));
    assert_eq!(r["ok"], true, "{r}");
    assert!(!dirty(&app));
}

#[test]
fn control_save_never_treats_an_invalid_save_as_request_as_an_in_place_save() {
    let dir = Folder::new("disk-control-save");
    let (mut app, path) = opened(&dir, "plan.dxf", Services::default());
    for p in [
        json!({"path": null}),
        json!({"path": 42}),
        json!({"path": " "}),
        json!({"version": 2000}),
        json!({"binary": false}),
        json!({"portableFonts": true}),
    ] {
        let r = control(&mut app, "app.save", p);
        assert_eq!(r["ok"], false, "{r}");
        assert_eq!(on_disk(&path), MINE);
        assert!(dirty(&app));
    }
    assert_eq!(control(&mut app, "app.save", json!({}))["ok"], true);
    assert_eq!(on_disk(&path), WRITTEN);
    assert!(!dirty(&app));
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
    // Save As asks the file type and version first; its Save… opens the picker.
    saveas::save(&mut app);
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
    // Save As asks the file type and version first; its Save… opens the picker.
    saveas::save(&mut app);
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

/// Overwrite is no answer about content the save came to lose while the question was up: that is
/// asked before anything is written (#4933).
#[test]
fn overwrite_asks_about_a_loss_that_came_up_meanwhile() {
    let dir = Folder::new("disk-new-loss");
    let (mut app, path) = opened(&dir, "plan.dwg", Services::default());
    std::fs::write(&path, THEIRS).unwrap();
    menus::activate(&mut app, "qsave");
    assert!(app.save_changed.is_some());
    let mline = EntityKind::Unknown(Unknown { dxf_type: "MLINE".into(), tags: vec![RawTag { code: 8, value: "0".into() }], graphics: Vec::new() });
    app.session.doc_mut().unwrap().add(&Space::Model, Common::default(), mline).unwrap();

    app.answer_save_changed(Choice::Overwrite);
    assert!(app.save_loss.is_some());
    assert_eq!(on_disk(&path), THEIRS);

    app.answer_save_loss(save_loss::Choice::SaveAnyway);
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

#[test]
fn enter_does_not_answer_save_changed_or_save_loss_prompts() {
    use egui::{Key, vec2};
    use egui_kittest::Harness;

    let run = |app: CadApp| {
        let mut h =
            Harness::builder().with_context_setup(cadcraft_ui_egui::framework::install_headless).with_size(vec2(1000.0, 700.0)).build_ui_state(
                |ui, app: &mut CadApp| {
                    app.logic(&ui.ctx().clone());
                    app.ui(ui);
                },
                app,
            );
        h.run_steps(5);
        h
    };

    // 1. Changed-on-disk prompt ignores Enter and cancels on Escape.
    let dir = Folder::new("disk-enter-off");
    let (mut app, path) = opened(&dir, "plan.dxf", Services::default());
    std::fs::write(&path, THEIRS).unwrap();
    menus::activate(&mut app, "qsave");
    assert!(app.save_changed.is_some());
    let mut h = run(app);
    h.key_press(Key::Enter);
    h.run_steps(4);
    assert!(h.state().save_changed.is_some(), "Enter must not pick Save As on changed-on-disk prompt");
    h.key_press(Key::Escape);
    h.run_steps(4);
    assert!(h.state().save_changed.is_none(), "Escape cancels changed-on-disk prompt");

    // 2. Content-loss prompt ignores Enter and cancels on Escape.
    let dir2 = Folder::new("loss-enter-off");
    let (mut app, _) = opened(&dir2, "plan.dwg", Services::default());
    let mline = EntityKind::Unknown(Unknown { dxf_type: "MLINE".into(), tags: vec![RawTag { code: 8, value: "0".into() }], graphics: Vec::new() });
    app.session.doc_mut().unwrap().add(&Space::Model, Common::default(), mline).unwrap();
    menus::activate(&mut app, "qsave");
    assert!(app.save_loss.is_some());
    let mut h = run(app);
    h.key_press(Key::Enter);
    h.run_steps(4);
    assert!(h.state().save_loss.is_some(), "Enter must not pick Save As on content-loss prompt");
    h.key_press(Key::Escape);
    h.run_steps(4);
    assert!(h.state().save_loss.is_none(), "Escape cancels content-loss prompt");
}
