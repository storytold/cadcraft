//! The storey setup (start storeys, blueprint, naming) is a preference: it is kept across
//! restarts and survives Reset Palettes.

use cadcraft_engine::Session;
use cadcraft_ui_egui::storeys::{Naming, StoreySetup};
use cadcraft_ui_egui::{CadApp, Services};

fn changed() -> StoreySetup {
    StoreySetup {
        auto: true,
        template: cadcraft_doc::StoreyTemplate::building(),
        blueprint_dark: [1, 2, 3],
        blueprint_light: [4, 5, 6],
        blueprint_hatches: false,
        blueprint_per_storey: false,
        naming: Naming::Storeys,
    }
}

#[test]
fn the_storey_setup_is_kept_across_restarts() {
    let mut a = CadApp::new(Session::new(), Services::default());
    assert!(!a.prefs_json().contains("storeySetup"), "the default is not written");
    a.ui.storey_setup = changed();
    let mut b = CadApp::new(Session::new(), Services::default());
    b.load_prefs(&a.prefs_json());
    assert_eq!(b.ui.storey_setup, changed());
    // A malformed value keeps what is there.
    b.load_prefs(r#"{"storeySetup": "Storeys"}"#);
    assert_eq!(b.ui.storey_setup, changed());
}

#[test]
fn reset_palettes_keeps_the_storey_setup() {
    let mut app = CadApp::new(Session::new(), Services::default());
    app.ui.storey_setup = changed();
    app.run("ui.resetpalettes", serde_json::json!({})).unwrap();
    assert_eq!(app.ui.storey_setup, changed());
}

#[test]
fn a_drawing_opened_before_the_first_frame_gets_the_setup() {
    let mut a = CadApp::new(Session::new(), Services::default());
    a.ui.storey_setup = changed();
    let mut b = CadApp::new(Session::new(), Services::default());
    b.load_prefs(&a.prefs_json());
    // A file named on the command line opens before any frame was drawn.
    b.session.open_drawing(cadcraft_doc::Drawing::new_metric(), "Plan.dxf", Some("Plan.dxf".into()));
    assert_eq!(b.session.doc().unwrap().storeys.list.len(), changed().template.names.len());
}

#[test]
fn reset_to_defaults_keeps_the_storey_setup() {
    let mut app = CadApp::new(Session::new(), Services::default());
    app.ui.storey_setup = changed();
    app.run("options", serde_json::json!({ "reset": true })).unwrap();
    assert_eq!(app.ui.storey_setup, changed());
}
