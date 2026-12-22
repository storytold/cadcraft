//! Storeys come only when asked for: an untouched app has neither storeys nor their palette, and
//! the menu entries that need a name or a file supply or ask for it.

use std::cell::Cell;
use std::rc::Rc;

use cadcraft_engine::Session;
use cadcraft_ui_egui::docking::{Panel, default_workspace};
use cadcraft_ui_egui::{CadApp, Services};
use serde_json::{Value, json};

fn storeys(app: &CadApp) -> Vec<String> {
    app.session.doc().unwrap().storeys.list.iter().map(|s| s.name.clone()).collect()
}

#[test]
fn an_untouched_app_has_no_storeys_and_no_storeys_palette() {
    assert!(!default_workspace().layout().contains(&Panel::Storeys));
    let mut app = CadApp::new(Session::new(), Services::default());
    app.run("new", json!({ "metric": true })).unwrap();
    // The setup is handed over as keys are read, each frame.
    cadcraft_ui_egui::storeys::sync(&mut app);
    app.run("new", json!({ "metric": true })).unwrap();
    app.run("line", json!({ "points": [[0, 0], [10, 0]] })).unwrap();
    assert!(storeys(&app).is_empty());
    assert!(!app.ui.docking.layout().contains(&Panel::Storeys));
}

#[test]
fn the_storeys_palette_opens_on_request_and_new_storey_names_itself() {
    let mut app = CadApp::new(Session::new(), Services::default());
    app.run("new", json!({ "metric": true })).unwrap();
    app.run("ui.panel.storeys", json!({})).unwrap();
    assert!(app.ui.docking.layout().contains(&Panel::Storeys));
    app.run("ui.resetpalettes", json!({})).unwrap();
    assert!(!app.ui.docking.layout().contains(&Panel::Storeys));
    // From the menu (no parameters): a free name, and the palette to rename it in.
    app.run("storey.new", Value::Null).unwrap();
    app.run("storey.new", Value::Null).unwrap();
    let names = storeys(&app);
    assert_eq!(names.len(), 2);
    assert_ne!(names[0], names[1]);
    assert!(app.ui.docking.layout().contains(&Panel::Storeys));
    // A script gets the engine's answer instead.
    assert!(app.run("storey.new", json!({})).is_err());
}

#[test]
fn importing_a_plan_from_the_menu_asks_for_the_file() {
    let asked = Rc::new(Cell::new(0));
    let count = asked.clone();
    let services = Services {
        pick_open: Some(Box::new(move || {
            count.set(count.get() + 1);
            None
        })),
        ..Services::default()
    };
    let mut app = CadApp::new(Session::new(), services);
    app.run("new", json!({ "metric": true })).unwrap();
    app.run("storey.import", Value::Null).unwrap();
    assert_eq!(asked.get(), 1);
    assert!(storeys(&app).is_empty(), "cancelled: nothing changed");
    assert!(app.run("storey.import", json!({})).is_err(), "a script is told the file is missing");
    assert_eq!(asked.get(), 1, "and never opens a dialog");
}

#[test]
fn the_blueprint_menu_entry_leaves_the_command_running() {
    let mut app = CadApp::new(Session::new(), Services::default());
    app.run("new", json!({ "metric": true })).unwrap();
    for name in ["Below", "Above"] {
        app.run("storey.new", json!({ "name": name })).unwrap();
    }
    app.session.cmdline("pline").unwrap();
    app.session.cmdline("0,0").unwrap();
    cadcraft_ui_egui::menus::activate(&mut app, "storey.ghost.toggle");
    assert_eq!(app.session.active_command_id(), Some("pline"));
    assert!(app.session.doc().unwrap().ghost_storey.is_some());
}
