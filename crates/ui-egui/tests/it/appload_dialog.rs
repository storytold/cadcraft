//! APPLOAD & Startup Suite (#1820, #3939): typed or chosen from the menu it opens the Load
//! Application dialog with a `.lsp` browser and persistent Startup Suite list; `-APPLOAD` or
//! `FILEDIA = 0` prompts on the command line; JSON calls carry `path` or `startup` and never open
//! a file dialog; failed loads report clear errors.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use cadcraft_engine::Session;
use cadcraft_ui_egui::{CadApp, Services};
use egui_kittest::kittest::Queryable;
use serde_json::json;

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("cadcraft-appload-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a temporary directory");
    dir
}

fn write(dir: &Path, name: &str, text: &str) -> String {
    let path = dir.join(name);
    std::fs::write(&path, text).expect("a test file");
    path.to_string_lossy().to_string()
}

/// An app whose `.lsp` picker answers `answer` and records the directory it was given.
fn app_with_picker(answer: Option<String>) -> (CadApp, Rc<RefCell<Vec<String>>>) {
    let asked = Rc::new(RefCell::new(Vec::new()));
    let log = Rc::clone(&asked);
    let services = Services {
        pick_lisp: Some(Box::new(move |dir: &str| {
            log.borrow_mut().push(dir.to_string());
            answer.clone()
        })),
        ..Services::default()
    };
    (CadApp::new(Session::new(), services), asked)
}

fn harness(app: CadApp) -> egui_kittest::Harness<'static, CadApp> {
    egui_kittest::Harness::builder()
        .with_context_setup(cadcraft_ui_egui::framework::install_headless)
        .with_size(egui::vec2(1280.0, 800.0))
        .build_ui_state(
            |ui, app: &mut CadApp| {
                app.logic(ui.ctx());
                app.ui(ui);
            },
            app,
        )
}

#[test]
fn a_json_path_loads_the_file_and_lists_its_commands_and_never_picks() {
    let dir = temp_dir("json");
    let path = write(&dir, "tools.lsp", "(defun c:hi () (princ \"hi\") (princ)) (defun c:bye () (princ))");
    let (mut app, asked) = app_with_picker(Some(path.clone()));

    let r = app.run("appload", json!({ "path": path })).unwrap();
    assert!(r.get("error").is_none(), "{r}");
    assert_eq!(r["commands"], json!(["BYE", "HI"]));
    assert!(asked.borrow().is_empty(), "a JSON call never opens a file dialog");
    assert!(app.session.log.iter().any(|l| l == "tools.lsp successfully loaded."), "{:?}", app.session.log);
    app.session.cmdline("HI").unwrap();
    assert_eq!(app.session.log.last().map(String::as_str), Some("hi"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn refused_and_failed_loads_are_ordinary_errors_and_never_pick() {
    let dir = temp_dir("errors");
    let (mut app, asked) = app_with_picker(Some(write(&dir, "picked.lsp", "")));

    // A file that is not a LISP routine is refused before it is read.
    let text = write(&dir, "notes.txt", "(defun c:no () (princ))");
    let e = app.run("appload", json!({ "path": text })).unwrap_err();
    assert!(e.contains(".lsp"), "{e}");
    assert!(app.session.log.iter().any(|l| l.contains(".lsp")), "reported on the command line: {:?}", app.session.log);

    // Compiled add-on formats explain that plain-text .lsp files are supported instead.
    let fas = write(&dir, "legacy.fas", "binary");
    let e = app.run("appload", json!({ "path": fas })).unwrap_err();
    assert!(e.contains("compiled add-ons") && e.contains(".lsp"), "{e}");

    // A missing file is an ordinary error, not a crash.
    let missing = dir.join("missing.lsp").to_string_lossy().to_string();
    let e = app.run("appload", json!({ "path": missing })).unwrap_err();
    assert!(e.contains("can't read"), "{e}");

    // A file that does not parse is reported too.
    let broken = write(&dir, "broken.lsp", "(defun c:oops (");
    let e = app.run("appload", json!({ "path": broken })).unwrap_err();
    assert!(!e.is_empty());
    assert!(app.session.log.iter().any(|l| l.contains("error")), "{:?}", app.session.log);

    assert!(asked.borrow().is_empty(), "failed loads never open a file dialog");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn appload_dialog_browses_loads_and_remembers_the_directory() {
    let dir = temp_dir("pick");
    let path = write(&dir, "tools.lsp", "(defun c:hi () (princ \"hi\") (princ))");
    let (mut app, asked) = app_with_picker(Some(path.clone()));

    app.cmdline("appload");
    assert_eq!(app.ui.dialog.as_deref(), Some("appload"));
    let mut h = harness(app);
    h.run_steps(2);
    h.get_by_label("Browse...").click();
    h.run_steps(2);
    assert_eq!(*asked.borrow(), vec![String::new()], "the first browse starts in the default directory");
    h.get_by_label("Load").click();
    h.run_steps(2);

    let app = h.state_mut();
    assert!(app.ui.dialog.is_none(), "loading closes the dialog");
    assert!(app.session.log.iter().any(|l| l == "tools.lsp successfully loaded."), "{:?}", app.session.log);
    app.session.cmdline("HI").unwrap();
    assert_eq!(app.session.log.last().map(String::as_str), Some("hi"));
    let dir_text = dir.to_string_lossy().to_string();
    assert_eq!(app.ui.last_lisp_dir.as_deref(), Some(dir_text.as_str()));

    // The directory is kept in the preferences and given to the picker next time (its alias too).
    let prefs = app.prefs_json();
    let (mut restarted, asked_again) = app_with_picker(None);
    restarted.load_prefs(&prefs);
    restarted.start("ap");
    let mut h2 = harness(restarted);
    h2.run_steps(2);
    h2.get_by_label("Browse...").click();
    h2.run_steps(2);
    assert_eq!(*asked_again.borrow(), vec![dir_text]);
    assert!(!h2.state().session.prompting(), "a cancelled picker leaves the dialog idle");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn appload_dialog_startup_suite_adds_persists_autoloads_and_removes() {
    let dir = temp_dir("startup-ui");
    let path = write(&dir, "auto.lsp", "(defun c:autogreet () (princ \"hello-startup\") (princ))");
    let suite_file = dir.join(cadcraft_engine::lisp::STARTUP_SUITE_FILE);
    let (mut app, _asked) = app_with_picker(Some(path.clone()));
    app.session.set_lisp_startup_file(Some(suite_file.clone()));

    app.cmdline("appload");
    let mut h = harness(app);
    h.run_steps(2);
    h.get_by_label("Add...").click();
    h.run_steps(2);
    assert_eq!(h.state().session.lisp_startup_suite(), std::slice::from_ref(&path));

    // A restarted app reading the same startup-suite.json auto-loads the routine on first frame.
    let mut restarted = CadApp::new(Session::new(), Services::default());
    restarted.session.set_lisp_startup_file(Some(suite_file.clone()));
    let mut h2 = harness(restarted);
    h2.run_steps(2);
    h2.state_mut().session.cmdline("AUTOGREET").unwrap();
    assert_eq!(h2.state().session.log.last().map(String::as_str), Some("hello-startup"));

    // Remove the selected entry from the dialog and verify persistence.
    h2.state_mut().cmdline("appload");
    h2.run_steps(2);
    h2.get_by_label("auto.lsp").click();
    h2.run_steps(2);
    h2.get_by_label("Remove").click();
    h2.run_steps(2);
    assert!(h2.state().session.lisp_startup_suite().is_empty());

    let mut s3 = Session::new();
    s3.set_lisp_startup_file(Some(suite_file));
    assert!(s3.lisp_startup_suite().is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_picked_file_that_asks_for_a_point_waits_for_the_user() {
    let dir = temp_dir("interactive");
    let path = write(&dir, "ask.lsp", "(setq picked (getpoint \"\\nPick a point: \")) (princ picked)");
    let (mut app, asked) = app_with_picker(Some(path));

    app.cmdline("appload");
    let mut h = harness(app);
    h.run_steps(2);
    h.get_by_label("Browse...").click();
    h.run_steps(2);
    h.get_by_label("Load").click();
    h.run_steps(2);

    assert_eq!(asked.borrow().len(), 1);
    assert!(h.state().session.lisp_running(), "the load waits for the point instead of getting nil");
    assert_eq!(h.state().session.prompt_text(), "Pick a point: ");
    h.state_mut().cmdline("3,4");
    assert!(!h.state().session.lisp_running());
    assert!(h.state().session.lisp_var("PICKED").as_point().is_some(), "the picked point reached the routine");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn where_there_is_no_file_system_appload_says_to_drop_the_file() {
    let mut app = CadApp::new(Session::new(), Services { no_file_system: true, ..Services::default() });
    app.cmdline("appload");
    assert!(!app.session.prompting(), "it never asks for a name it cannot read");
    assert!(app.session.log.iter().any(|l| l.contains("drop a .lsp file")), "{:?}", app.session.log);
    assert!(app.status.as_ref().is_some_and(|(s, _)| s.contains("drop a .lsp file")), "{:?}", app.status);
}

#[test]
fn a_cancelled_picker_leaves_state_unchanged() {
    let (mut app, asked) = app_with_picker(None);
    let before = app.session.log.len();
    app.start("appload");
    let mut h = harness(app);
    h.run_steps(2);
    h.get_by_label("Browse...").click();
    h.run_steps(2);
    assert_eq!(asked.borrow().len(), 1);
    assert_eq!(h.state().session.log.len(), before, "a cancelled picker says nothing");
    assert!(!h.state().session.prompting());
    assert!(h.state().ui.last_lisp_dir.is_none());
}

#[test]
fn dash_appload_and_filedia_zero_prompt_on_the_command_line() {
    let dir = temp_dir("prompt");
    let path = write(&dir, "tools.lsp", "(defun c:hi () (princ \"hi\") (princ))");

    // `-appload` always prompts on the command line.
    let mut app = CadApp::new(Session::new(), Services::default());
    app.start("-appload");
    assert!(app.session.prompting());
    assert!(app.session.prompt_text().contains("Enter name of LISP file to load"), "{}", app.session.prompt_text());
    app.cmdline(&path);
    assert!(!app.session.prompting());
    assert!(app.session.log.iter().any(|l| l == "tools.lsp successfully loaded."), "{:?}", app.session.log);
    app.session.cmdline("HI").unwrap();
    assert_eq!(app.session.log.last().map(String::as_str), Some("hi"));

    // `FILEDIA = 0` sends plain `appload` to the command-line prompt too.
    let mut app2 = CadApp::new(Session::new(), Services::default());
    app2.session.settings.filedia = false;
    app2.start("appload");
    assert!(app2.ui.dialog.is_none());
    assert!(app2.session.prompting());
    assert!(app2.session.prompt_text().contains("Enter name of LISP file to load"), "{}", app2.session.prompt_text());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn loading_from_dialog_cancels_a_command_started_before_the_dialog_opened() {
    let dir = temp_dir("cancel-prior");
    let path = write(&dir, "draw_circle.lsp", "(command \"_.CIRCLE\" \"0,0\" 5)");
    let (mut app, _asked) = app_with_picker(Some(path));

    // Start LINE first, then open APPLOAD from the menu/toolbar and load the file.
    app.start("line");
    assert_eq!(app.session.running.as_ref().map(|r| r.id.as_str()), Some("line"));
    app.start("appload");
    assert_eq!(app.ui.dialog.as_deref(), Some("appload"));
    let mut h = harness(app);
    h.run_steps(2);
    h.get_by_label("Browse...").click();
    h.run_steps(2);
    h.get_by_label("Load").click();
    h.run_steps(2);

    let app = h.state();
    assert!(app.ui.dialog.is_none(), "loading closed the dialog");
    assert!(!app.session.prompting(), "LINE was cancelled");
    let circles = app.session.doc().unwrap().model.iter().filter(|e| matches!(e.kind, cadcraft_engine::doc::EntityKind::Circle(_))).count();
    assert_eq!(circles, 1, "the circle from the loaded routine was drawn: {:?}", app.session.log);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn loading_from_dialog_does_not_cancel_command_that_replaced_prior_command() {
    let dir = temp_dir("replace-prior");
    let path = write(&dir, "simple.lsp", "(setq loaded 1)");
    let (mut app, _asked) = app_with_picker(Some(path));

    // Start LINE, open APPLOAD, then replace LINE with CIRCLE before clicking Load.
    app.start("line");
    app.start("appload");
    assert_eq!(app.ui.dialog.as_deref(), Some("appload"));
    app.start("circle");
    assert_eq!(app.session.running.as_ref().map(|r| r.id.as_str()), Some("circle"));
    let mut h = harness(app);
    h.run_steps(2);
    h.get_by_label("Browse...").click();
    h.run_steps(2);
    h.get_by_label("Load").click();
    h.run_steps(2);

    let app = h.state();
    assert_eq!(app.session.running.as_ref().map(|r| r.id.as_str()), Some("circle"), "CIRCLE was not cancelled");
    assert!(app.ui.dialog.as_deref() == Some("appload"), "dialog stays open with refusal");
    let _ = std::fs::remove_dir_all(&dir);
}
