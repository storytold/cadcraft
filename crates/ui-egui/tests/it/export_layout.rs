//! File > Export Layout to Model...: the save dialog, then the question whether to open the file.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use cadcraft_engine::Session;
use cadcraft_engine::cmd::file::{IoHooks, set_io};
use cadcraft_ui_egui::{CadApp, Services};
use serde_json::json;

/// The hooks the other modules of this binary install, so whichever runs first works.
fn hooks() {
    set_io(IoHooks {
        read: |_, _| Ok(cadcraft_engine::doc::Drawing::new_metric()),
        write: |_, _| Ok(b"0\nSECTION\n0\nENDSEC\n0\nEOF\n".to_vec()),
        plot: None,
    });
}

/// An app with a line on its layout, whose save dialog records the name it suggests and answers
/// `answer`.
fn app(answer: Option<&Path>) -> (CadApp, Rc<RefCell<Vec<String>>>) {
    hooks();
    let asked = Rc::new(RefCell::new(Vec::new()));
    let log = Rc::clone(&asked);
    let answer = answer.map(|p| p.to_string_lossy().into_owned());
    let pick = move |name: &str| {
        log.borrow_mut().push(name.to_string());
        answer.clone()
    };
    let mut app = CadApp::new(Session::new(), Services { pick_save: Some(Box::new(pick)), ..Services::default() });
    app.session.execute("layout.set", &json!({ "name": "Layout1" })).expect("show the layout");
    app.session.execute("line", &json!({ "points": [[0, 0], [100, 0]] })).expect("draw on the sheet");
    (app, asked)
}

fn prompt(app: &CadApp) -> String {
    app.session.current_prompt().map(|p| p.message).unwrap_or_default()
}

/// A file of the test's own, removed when the test ends.
struct File(PathBuf);

impl File {
    fn new(name: &str) -> File {
        File(std::env::temp_dir().join(format!("cadcraft-export-layout-{}-{name}", std::process::id())))
    }
}

impl Drop for File {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

#[test]
fn the_dialogs_file_is_written_and_opened_on_request() {
    let file = File::new("new.dwg");
    let (mut app, asked) = app(Some(&file.0));
    app.start("exportlayout");
    assert!(asked.borrow().iter().all(|n| n.contains("Layout1") && !n.contains(['/', '\\'])), "a file name: {asked:?}");
    assert!(file.0.exists(), "{:?}", app.session.log);
    assert!(prompt(&app).starts_with("Open the new drawing"), "{}", prompt(&app));
    app.cmdline("");
    assert!(!app.session.prompting());
    assert_eq!(app.session.docs.len(), 1, "Enter leaves it closed");

    app.start("exportlayout");
    app.cmdline("y");
    assert_eq!(app.session.docs.len(), 2);
    assert_eq!(app.session.state().unwrap().path.as_deref(), file.0.to_str());
}

/// The dialog asked before giving a file that is there; it did not for one whose extension the
/// command adds.
#[test]
fn replacing_a_file_is_asked_once() {
    let file = File::new("old.dwg");
    std::fs::write(&file.0, "older").unwrap();
    let (mut picked, _) = app(Some(&file.0));
    picked.start("exportlayout");
    assert!(prompt(&picked).starts_with("Open the new drawing"), "{}", prompt(&picked));
    assert_ne!(std::fs::read(&file.0).unwrap(), b"older");

    std::fs::write(&file.0, "older").unwrap();
    let (mut bare, _) = app(Some(&file.0.with_extension("")));
    bare.start("exportlayout");
    assert!(prompt(&bare).contains("already exists"), "{}", prompt(&bare));
    assert_eq!(std::fs::read(&file.0).unwrap(), b"older");
}

/// A sheet with nothing on it: the reason shows, and no prompt is left behind.
#[test]
fn a_refused_export_says_why() {
    let file = File::new("none.dwg");
    let (mut app, _) = app(Some(&file.0));
    app.session.execute("layout.new", &json!({ "name": "Empty", "viewport": false })).unwrap();
    app.session.execute("layout.set", &json!({ "name": "Empty" })).unwrap();
    app.start("exportlayout");
    assert!(!app.session.prompting() && !file.0.exists());
    assert!(app.status.as_ref().is_some_and(|s| format!("{s:?}").contains("nothing to export")), "{:?}", app.status);
}

#[test]
fn without_an_answer_nothing_is_written() {
    let (mut cancelled, asked) = app(None);
    cancelled.start("exportlayout");
    assert!(!cancelled.session.prompting());
    assert!(cancelled.run("exportlayout", json!({})).is_err(), "a call with parameters opens no dialog");
    assert_eq!(asked.borrow().len(), 1);

    // No dialog in this host: the command line asks.
    let mut plain = CadApp::new(Session::new(), Services::default());
    plain.start("exportlayout");
    assert!(prompt(&plain).contains("name of drawing"), "{}", prompt(&plain));
}
