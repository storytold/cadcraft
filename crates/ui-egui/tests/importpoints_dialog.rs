//! Import Points file loading: a typed path loads on the desktop, while a host without a file
//! dialog or file system reports what works there instead of silently doing nothing.

use cadcraft_engine::Session;
use cadcraft_ui_egui::importpoints::{self, ImportPointsState};
use cadcraft_ui_egui::{CadApp, Services};

fn app(services: Services) -> CadApp {
    let mut app = CadApp::new(Session::new(), services);
    app.ui.import_points = Some(ImportPointsState::default());
    app
}

#[test]
fn browse_without_a_file_dialog_reports_the_text_form() {
    let mut app = app(Services::default());

    importpoints::pick_file(&mut app);

    let state = app.ui.import_points.as_ref().expect("the dialog state");
    let error = state.load_error.as_deref().expect("Browse explains why it cannot open a dialog");
    assert!(error.contains("text parameter"), "{error}");
    assert!(state.text.is_empty(), "nothing was loaded");
}

#[test]
fn the_web_reports_that_a_typed_path_cannot_be_read() {
    let mut app = app(Services { no_file_system: true, ..Services::default() });

    importpoints::load_file(&mut app, "points.csv");

    let state = app.ui.import_points.as_ref().expect("the dialog state");
    assert_eq!(state.path, "points.csv");
    let error = state.load_error.as_deref().expect("Update explains that paths are not readable");
    assert!(error.contains("text parameter"), "{error}");
    assert!(state.text_path.is_none(), "no text belongs to the path");
    assert!(state.text.is_empty());
}

#[test]
fn update_loads_a_path_and_ties_the_text_to_it() {
    let dir = std::env::temp_dir().join(format!("cadcraft-importpoints-dialog-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("points.csv");
    std::fs::write(&file, "1,2,3\n").unwrap();
    let path = file.to_string_lossy().to_string();
    let mut app = app(Services::default());

    importpoints::load_file(&mut app, &path);

    let state = app.ui.import_points.as_ref().expect("the dialog state");
    assert!(state.load_error.is_none(), "{:?}", state.load_error);
    assert_eq!(state.text, "1,2,3\n");
    assert_eq!(state.text_path.as_deref(), Some(path.as_str()));
    let _ = std::fs::remove_dir_all(&dir);
}
