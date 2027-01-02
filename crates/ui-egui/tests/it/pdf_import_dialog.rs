//! PDF import exposes named placement controls and gives the page field initial keyboard focus.

use cadcraft_engine::cmd::exchange::set_pdf_import;
use cadcraft_engine::doc::{Common, Drawing, EntityKind, Line, Space};
use cadcraft_engine::geom::{Vec2, Vec3};
use cadcraft_engine::{Input, Session};
use cadcraft_ui_egui::{CadApp, Services};
use egui::accesskit::{Action, ActionData, ActionRequest, Live, Role};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;
use std::sync::atomic::{AtomicUsize, Ordering};

static NEXT_FILE: AtomicUsize = AtomicUsize::new(0);

fn read_pdf(_: &[u8], options: &serde_json::Value) -> Result<(Drawing, usize), String> {
    // OPEN names no page.
    if options["page"].as_u64().is_some_and(|page| page != 2) {
        return Err("expected page 2".into());
    }
    let mut drawing = Drawing::new_metric();
    drawing
        .add(&Space::Model, Common::default(), EntityKind::Line(Line { a: Vec3::ZERO, b: Vec3::new(10.0, 0.0, 0.0) }))
        .map_err(|e| e.to_string())?;
    Ok((drawing, 4))
}

fn harness(path: String) -> Harness<'static, CadApp> {
    let services = Services { pick_open: Some(Box::new(move || Some(path.clone()))), ..Services::default() };
    let mut app = CadApp::new(Session::new(), services);
    app.start("pdfimport");
    Harness::builder().with_context_setup(cadcraft_ui_egui::framework::install_headless).with_size(egui::vec2(900.0, 700.0)).build_ui_state(
        |ui, app: &mut CadApp| {
            app.logic(&ui.ctx().clone());
            app.ui(ui);
        },
        app,
    )
}

fn set_number(h: &mut Harness<'_, CadApp>, name: &str, value: f64) {
    let (target_node, target_tree) = h.get_by_role_and_label(Role::SpinButton, name).accesskit_node().locate();
    h.event(egui::Event::AccessKitActionRequest(ActionRequest {
        action: Action::SetValue,
        target_node,
        target_tree,
        data: Some(ActionData::NumericValue(value)),
    }));
    h.run_steps(2);
}

fn pdf_path() -> (std::path::PathBuf, String) {
    let name = format!("cadcraft-import-{}-{}.pdf", std::process::id(), NEXT_FILE.fetch_add(1, Ordering::Relaxed));
    let path = std::env::temp_dir().join(name);
    std::fs::write(&path, b"%PDF-1.7\nsynthetic\n").unwrap();
    (path.clone(), path.to_string_lossy().into_owned())
}

#[test]
fn page_focus_placement_acceptance_and_escape_cancellation_work() {
    set_pdf_import(read_pdf);
    let (path, name) = pdf_path();
    let mut h = harness(name.clone());
    h.run_steps(3);
    assert!(h.get_by_role_and_label(Role::SpinButton, "Page number").is_focused());
    for label in ["Page number", "Scale factor", "Insertion X", "Insertion Y"] {
        h.get_by_role_and_label(Role::SpinButton, label);
    }
    h.get_by_role_and_label(Role::PasswordInput, "Password");
    for label in ["Import text as TEXT", "Import filled shapes as solid hatches", "Use the PDF's line widths"] {
        h.get_by_role_and_label(Role::CheckBox, label);
    }
    h.get_by_role_and_label(Role::Button, "Import Page");
    h.get_by_role_and_label(Role::Button, "Cancel");

    // The reader refuses page 1: the window stays open and announces the failure.
    h.get_by_role_and_label(Role::Button, "Import Page").click();
    h.run_steps(3);
    assert!(h.state().ui.dialog.is_some(), "a failed import keeps the options window open");
    let message = h.get_by_label_contains("Import failed");
    assert_eq!(message.accesskit_node().live(), Live::Assertive);
    let window = h.get_by_role_and_label(Role::Dialog, "Import PDF").rect();
    assert!(window.contains_rect(message.rect()), "the reader error must be visible without scrolling");

    set_number(&mut h, "Page number", 2.0);
    set_number(&mut h, "Scale factor", 2.0);
    set_number(&mut h, "Insertion X", 10.0);
    set_number(&mut h, "Insertion Y", 20.0);
    h.get_by_role_and_label(Role::Button, "Import Page").click();
    h.run_steps(3);
    let drawing = h.state().session.doc().unwrap();
    let Some(entity) = drawing.model.iter().next() else { panic!("the page was imported") };
    let EntityKind::Line(line) = &entity.kind else { panic!("the line remains editable geometry") };
    assert_eq!(line.a, Vec3::new(10.0, 20.0, 0.0));
    assert_eq!(line.b, Vec3::new(30.0, 20.0, 0.0));
    assert!(h.state().ui.dialog.is_none(), "successful import closes the options window");

    let mut cancelled = harness(name);
    cancelled.run_steps(3);
    cancelled.key_press(egui::Key::Escape);
    cancelled.run_steps(3);
    assert!(cancelled.state().ui.dialog.is_none(), "Escape closes the PDF options window");
    assert!(cancelled.state().session.doc().unwrap().model.is_empty(), "cancelling leaves the drawing unchanged");
    std::fs::remove_file(path).unwrap();
}

#[test]
fn the_page_goes_to_the_drawing_the_window_was_opened_for() {
    set_pdf_import(read_pdf);
    let (path, name) = pdf_path();
    let mut h = harness(name);
    h.run_steps(3);
    // Another drawing is made active while the window is still open.
    h.state_mut().run("new", serde_json::json!({ "template": "." })).unwrap();
    h.run_steps(2);
    assert_eq!(h.state().session.active, 1);
    set_number(&mut h, "Page number", 2.0);
    h.get_by_role_and_label(Role::Button, "Import Page").click();
    h.run_steps(3);
    let docs = &h.state().session.docs;
    assert!(!docs[0].doc.model.is_empty(), "the page went into the drawing that asked for it");
    assert!(docs[1].doc.model.is_empty(), "the drawing shown meanwhile is unchanged");
    std::fs::remove_file(path).unwrap();
}

/// A file as the window system hands it over when it is dropped on the window.
#[derive(Debug)]
struct Dropped(std::path::PathBuf);

impl egui::DroppedFile for Dropped {
    fn path(&self) -> &std::path::Path {
        &self.0
    }
    fn bytes(&self) -> Result<Vec<u8>, String> {
        std::fs::read(&self.0).map_err(|e| e.to_string())
    }
}

/// The whole window of `app`, which files are dropped on.
pub(super) fn drop_harness(app: CadApp) -> Harness<'static, CadApp> {
    Harness::builder().with_context_setup(cadcraft_ui_egui::framework::install_headless).with_size(egui::vec2(900.0, 700.0)).build_ui_state(
        |ui, app: &mut CadApp| {
            app.logic(&ui.ctx().clone());
            app.ui(ui);
        },
        app,
    )
}

pub(super) fn drop_files(h: &mut Harness<'_, CadApp>, paths: &[&std::path::Path]) {
    for path in paths {
        h.input_mut().dropped_files.push(std::sync::Arc::new(Dropped(path.to_path_buf())));
    }
    h.run_steps(3);
}

#[test]
fn a_pdf_dropped_on_a_drawing_is_imported_into_it() {
    set_pdf_import(read_pdf);
    let (path, _) = pdf_path();
    let mut h = drop_harness(CadApp::new(Session::new(), Services::default()));
    h.run_steps(3);
    drop_files(&mut h, &[&path]);
    set_number(&mut h, "Page number", 2.0);
    h.get_by_role_and_label(Role::Button, "Import Page").click();
    h.run_steps(3);
    let docs = &h.state().session.docs;
    assert_eq!(docs.len(), 1, "no second drawing is opened");
    assert!(!docs[0].doc.model.is_empty(), "the page is in the drawing it was dropped on");
    std::fs::remove_file(path).unwrap();
}

#[test]
fn a_dropped_pdf_does_not_replace_an_open_window() {
    set_pdf_import(read_pdf);
    let ((first, first_name), (second, second_name)) = (pdf_path(), pdf_path());
    let base = |p: &str| std::path::Path::new(p).file_name().unwrap().to_string_lossy().into_owned();
    let mut h = drop_harness(CadApp::new(Session::new(), Services::default()));
    h.run_steps(3);
    drop_files(&mut h, &[&first, &second]);
    assert!(h.query_by_label(&base(&first_name)).is_some(), "the first file keeps its window");
    let (status, _) = h.state().status.clone().unwrap_or_default();
    assert!(status.contains(&base(&second_name)), "the file left out is named: {status}");
    for path in [first, second] {
        std::fs::remove_file(path).unwrap();
    }
}

#[test]
fn a_dropped_pdf_waits_for_a_prompt_or_a_file_dialog() {
    set_pdf_import(read_pdf);
    let (path, name) = pdf_path();
    let name = std::path::Path::new(&name).file_name().unwrap().to_str().unwrap();
    let mut asking = CadApp::new(Session::new(), Services::default());
    asking.run("line", json!({ "points": [[0, 0], [1, 1]] })).unwrap();
    asking.request_close_all();
    assert!(asking.close_prompt().is_some(), "the changed drawing is asked about");
    // The answer is kept: the file dialog stays open.
    let answer = std::rc::Rc::new(std::cell::RefCell::new(None));
    let kept = answer.clone();
    let mut picking = CadApp::new(
        Session::new(),
        Services {
            pick_pdf: Some(Box::new(|| None)),
            start_pick: Some(Box::new(move |_, done| *kept.borrow_mut() = Some(done))),
            ..Services::default()
        },
    );
    picking.start("pdfimport");
    assert!(answer.borrow().is_some(), "PDFIMPORT asks for a file");
    for (what, app) in [("Save changes?", asking), ("a file dialog", picking)] {
        let mut h = drop_harness(app);
        h.run_steps(3);
        drop_files(&mut h, &[&path]);
        assert!(h.state().ui.dialog.is_none(), "{what}: no window opens beside it");
        let (status, _) = h.state().status.clone().unwrap_or_default();
        assert!(status.contains(name), "{what}: the file left out is named: {status}");
    }
    std::fs::remove_file(path).unwrap();
}

#[test]
fn a_dropped_pdf_waits_for_the_attributes_of_an_insert() {
    set_pdf_import(read_pdf);
    let (path, name) = pdf_path();
    let mut app = CadApp::new(Session::new(), Services::default());
    app.run("setvar", json!({ "name": "ATTDIA", "value": 1 })).unwrap();
    let tag = app.run("attdef", json!({ "tag": "A", "prompt": "Room", "default": "101", "at": [0, 2] })).unwrap();
    app.run("block", json!({ "name": "T", "base": [0, 0], "handles": [tag["handle"]], "keep": "delete" })).unwrap();
    app.start("insert");
    app.cmdline("T");
    for input in [Input::Point(Vec2::new(50.0, 0.0)), Input::Enter, Input::Enter, Input::Enter] {
        app.session.input(input).unwrap();
    }
    assert!(app.session.attribute_entry().is_some(), "INSERT asks for its attributes");
    let mut h = drop_harness(app);
    h.run_steps(3);
    drop_files(&mut h, &[&path]);
    let app = h.state();
    assert!(app.ui.dialog.is_none() && app.session.attribute_entry().is_some(), "Edit Attributes keeps the screen");
    let (status, _) = app.status.clone().unwrap_or_default();
    assert!(status.contains(std::path::Path::new(&name).file_name().unwrap().to_str().unwrap()), "the file left out is named: {status}");
    std::fs::remove_file(path).unwrap();
}

#[test]
fn a_pdf_dropped_on_the_start_page_opens_as_a_drawing() {
    set_pdf_import(read_pdf);
    let (path, _) = pdf_path();
    let mut app = CadApp::new(Session::new(), Services::default());
    app.ui.start_tab = true;
    let mut h = drop_harness(app);
    h.run_steps(3);
    drop_files(&mut h, &[&path]);
    let started = std::time::Instant::now();
    while h.state().opening.busy() && started.elapsed() < std::time::Duration::from_secs(10) {
        std::thread::sleep(std::time::Duration::from_millis(5));
        h.run_steps(1);
    }
    let app = h.state();
    assert!(app.ui.dialog.is_none(), "there is no drawing to import it into");
    assert!(!app.ui.start_tab, "the drawing it opened as is shown");
    assert!(!app.session.doc().unwrap().model.is_empty(), "the page is in that drawing");
    std::fs::remove_file(path).unwrap();
}

#[test]
fn escape_closes_import_pdf_while_an_untouched_other_field_is_focused() {
    set_pdf_import(read_pdf);
    let (path, name) = pdf_path();
    let mut h = harness(name);
    h.run_steps(3);
    h.get_by_role_and_label(Role::SpinButton, "Scale factor").focus();
    h.run_steps(2);
    assert!(h.get_by_role_and_label(Role::SpinButton, "Scale factor").is_focused());
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert!(h.state().ui.dialog.is_none(), "Escape closes Import PDF from an untouched Scale factor field");
    std::fs::remove_file(path).unwrap();
}
