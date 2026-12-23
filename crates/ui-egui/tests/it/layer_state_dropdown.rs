//! The Layers palette's layer state dropdown (#4361): it lists the drawing's saved layer states and
//! picking one restores it, as the Layer Properties Manager's state list does.

use cadcraft_engine::Session;
use cadcraft_ui_egui::{CadApp, Services};
use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;

const SCREEN: egui::Vec2 = vec2(1600.0, 1000.0);

fn layer_on(h: &Harness<'_, CadApp>, name: &str) -> bool {
    h.state().session.doc().unwrap().layer(name).unwrap().on
}

#[test]
fn picking_a_saved_state_in_the_palette_restores_it() {
    let mut app = CadApp::new(Session::default(), Services::default());
    app.run("layer.new", json!({ "name": "Walls" })).unwrap();
    app.run("layerstate.save", json!({ "name": "Plan view" })).unwrap();
    app.run("layer.set", json!({ "name": "Walls", "on": false })).unwrap();
    let mut h = Harness::builder().with_context_setup(cadcraft_ui_egui::framework::install_headless).with_size(SCREEN).build_ui_state(
        |ui, app: &mut CadApp| {
            app.logic(&ui.ctx().clone());
            app.ui(ui);
        },
        app,
    );
    h.run_steps(5);
    assert!(!layer_on(&h, "Walls"));
    // The layers differ from the saved state, so the dropdown shows an unsaved state.
    h.get_by_role_and_label(Role::ComboBox, "Unsaved Layer State").click();
    h.run_steps(3);
    h.get_by_role_and_label(Role::Button, "Plan view").click();
    h.run_steps(3);
    assert!(layer_on(&h, "Walls"), "picking the state restored its layers");
    assert!(h.query_by_role_and_label(Role::ComboBox, "Plan view").is_some(), "the dropdown now names the state the layers match");
}

/// A state that only covers a layer's On flag still counts as the one in force after a restore,
/// even when other properties of that layer (here its colour) differ from when it was saved.
#[test]
fn a_state_covering_only_some_properties_is_shown_once_restored() {
    let mut app = CadApp::new(Session::default(), Services::default());
    app.run("layer.new", json!({ "name": "Walls", "color": 1 })).unwrap();
    app.run("layerstate.save", json!({ "name": "On only", "mask": 1 })).unwrap();
    app.run("layer.set", json!({ "name": "Walls", "on": false, "color": 3 })).unwrap();
    let mut h = Harness::builder().with_context_setup(cadcraft_ui_egui::framework::install_headless).with_size(SCREEN).build_ui_state(
        |ui, app: &mut CadApp| {
            app.logic(&ui.ctx().clone());
            app.ui(ui);
        },
        app,
    );
    h.run_steps(5);
    h.get_by_role_and_label(Role::ComboBox, "Unsaved Layer State").click();
    h.run_steps(3);
    h.get_by_role_and_label(Role::Button, "On only").click();
    h.run_steps(3);
    assert!(layer_on(&h, "Walls"));
    assert!(h.query_by_role_and_label(Role::ComboBox, "On only").is_some(), "the layers match what the state covers");
}

#[test]
fn the_dropdown_says_so_when_there_are_no_saved_states() {
    let app = CadApp::new(Session::default(), Services::default());
    let mut h = Harness::builder().with_context_setup(cadcraft_ui_egui::framework::install_headless).with_size(SCREEN).build_ui_state(
        |ui, app: &mut CadApp| {
            app.logic(&ui.ctx().clone());
            app.ui(ui);
        },
        app,
    );
    h.run_steps(5);
    h.get_by_role_and_label(Role::ComboBox, "Unsaved Layer State").click();
    h.run_steps(3);
    assert!(h.query_by_label("No saved layer states").is_some());
}

/// Where the text `text` was painted in the last frame.
fn painted_text_rects(shape: &egui::Shape, text: &str, out: &mut Vec<egui::Rect>) {
    match shape {
        egui::Shape::Text(t) if t.galley.text() == text => out.push(shape.visual_bounding_rect()),
        egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| painted_text_rects(s, text, out)),
        _ => {}
    }
}

#[test]
fn a_long_state_name_stays_inside_the_dropdown_and_is_shown_whole_on_hover() {
    let name = "Plan view with the furniture and ceiling grid and every annotation layer switched on for review";
    let mut app = CadApp::new(Session::default(), Services::default());
    app.run("layerstate.save", json!({ "name": name })).unwrap();
    let mut h = Harness::builder().with_context_setup(cadcraft_ui_egui::framework::install_headless).with_size(SCREEN).build_ui_state(
        |ui, app: &mut CadApp| {
            app.logic(&ui.ctx().clone());
            app.ui(ui);
        },
        app,
    );
    h.run_steps(5);
    // The accessible name stays the whole name.
    let combo = h.get_by_role_and_label(Role::ComboBox, name).rect();
    let mut texts = Vec::new();
    h.output().shapes.iter().for_each(|s| painted_text_rects(&s.shape, name, &mut texts));
    assert!(!texts.is_empty(), "the dropdown paints the state's name");
    assert!(texts.iter().all(|r| r.left() >= combo.left() && r.right() <= combo.right() - 18.0), "clear of the chevron: {texts:?} in {combo:?}");
    assert!(h.query_by_role_and_label(Role::Label, name).is_none(), "no tooltip before the hover");
    h.get_by_role_and_label(Role::ComboBox, name).hover();
    h.run_steps(10);
    assert!(h.query_by_role_and_label(Role::Label, name).is_some(), "the tooltip shows the whole name");
}
