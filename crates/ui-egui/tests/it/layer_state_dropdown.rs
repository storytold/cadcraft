//! The Layers palette's layer state dropdown (#4361): it lists the drawing's saved layer states and
//! picking one restores it, as the Layer Properties Manager's state list does.

use cadcraft_engine::Session;
use cadcraft_ui_egui::{CadApp, Services};
use egui::accesskit::Role;
use egui::{Key, Modifiers, vec2};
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

/// A state saved with a narrow mask matches whenever the properties it covers agree, so it matches
/// alongside a fuller state: the box names the state just picked, and only that row is marked.
#[test]
fn the_box_names_the_state_just_picked_when_several_match() {
    let mut app = CadApp::new(Session::default(), Services::default());
    app.run("layer.new", json!({ "name": "Walls" })).unwrap();
    app.run("layerstate.save", json!({ "name": "On only", "mask": 1 })).unwrap();
    app.run("layerstate.save", json!({ "name": "Plan" })).unwrap();
    app.run("layer.set", json!({ "name": "Walls", "on": false })).unwrap();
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
    h.get_by_role_and_label(Role::Button, "Plan").click();
    h.run_steps(3);
    assert!(layer_on(&h, "Walls"));
    assert!(h.query_by_role_and_label(Role::ComboBox, "Plan").is_some(), "the box names the picked state");
    // Picking the narrow one names it instead.
    h.get_by_role_and_label(Role::ComboBox, "Plan").click();
    h.run_steps(3);
    h.get_by_role_and_label(Role::Button, "On only").click();
    h.run_steps(3);
    assert!(h.query_by_role_and_label(Role::ComboBox, "On only").is_some(), "the box names the picked state");
}

/// An app with layer Walls and two saved states that match it together: "On only" (mask 1), saved
/// first, and the fuller "Plan".
fn two_matching_states() -> Harness<'static, CadApp> {
    let mut app = CadApp::new(Session::default(), Services::default());
    app.run("layer.new", json!({ "name": "Walls", "color": 1 })).unwrap();
    app.run("layerstate.save", json!({ "name": "On only", "mask": 1 })).unwrap();
    app.run("layerstate.save", json!({ "name": "Plan" })).unwrap();
    let mut h = Harness::builder().with_context_setup(cadcraft_ui_egui::framework::install_headless).with_size(SCREEN).build_ui_state(
        |ui, app: &mut CadApp| {
            app.logic(&ui.ctx().clone());
            app.ui(ui);
        },
        app,
    );
    h.run_steps(5);
    h
}

/// With no state restored, the fuller of the matching states is named.
#[test]
fn the_fuller_of_two_matching_states_is_named_when_none_was_picked() {
    let h = two_matching_states();
    assert!(h.query_by_role_and_label(Role::ComboBox, "Plan").is_some());
}

/// After the pick, a layer changes so that the picked state no longer matches: the state that still
/// matches (On only, which covers the On flag alone) is named, not the stale pick.
#[test]
fn a_picked_state_the_layers_no_longer_match_is_not_named() {
    let mut h = two_matching_states();
    h.state_mut().run("layerstate.restore", json!({ "name": "Plan" })).unwrap();
    h.run_steps(3);
    assert!(h.query_by_role_and_label(Role::ComboBox, "Plan").is_some());
    h.state_mut().run("layer.set", json!({ "name": "Walls", "color": 3 })).unwrap();
    h.run_steps(3);
    assert!(h.query_by_role_and_label(Role::ComboBox, "On only").is_some(), "only On only still matches");
}

/// A restore made outside the palette (the Layer Properties Manager's button, the command line)
/// and a rename of the restored state are followed too.
#[test]
fn the_box_follows_a_restore_made_elsewhere_and_a_rename() {
    let mut h = two_matching_states();
    h.state_mut().run("layerstate.restore", json!({ "name": "On only" })).unwrap();
    h.run_steps(3);
    assert!(h.query_by_role_and_label(Role::ComboBox, "On only").is_some());
    h.state_mut().run("layerstate.restore", json!({ "name": "Plan" })).unwrap();
    h.run_steps(3);
    assert!(h.query_by_role_and_label(Role::ComboBox, "Plan").is_some(), "the state restored last is named");
    h.state_mut().run("layerstate.restore", json!({ "name": "On only" })).unwrap();
    h.state_mut().run("layerstate.rename", json!({ "from": "On only", "to": "Visibility" })).unwrap();
    h.run_steps(3);
    assert!(h.query_by_role_and_label(Role::ComboBox, "Visibility").is_some(), "the rename keeps the pick");
}

/// Runs `n` frames as the desktop app does, each through its raw input hook.
fn steps(h: &mut Harness<'_, CadApp>, n: usize) {
    for _ in 0..n {
        let ctx = h.ctx.clone();
        let mut raw = std::mem::take(h.input_mut());
        h.state_mut().raw_input_hook(&ctx, &mut raw);
        h.state_mut().before_input(&ctx);
        *h.input_mut() = raw;
        h.run_steps(1);
    }
}

fn tap(h: &mut Harness<'_, CadApp>, key: Key) {
    for pressed in [true, false] {
        h.input_mut().events.push(egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE });
    }
    steps(h, 2);
}

fn focused(h: &Harness<'_, CadApp>, name: &str) -> bool {
    h.query_all_by_role_and_label(Role::Button, name).any(|n| n.is_focused())
}

/// The state list by keyboard, as the current layer list: Down from the box goes to the state in
/// force, and Up and Down move from state to state.
#[test]
fn arrow_keys_move_through_the_state_list() {
    let mut app = CadApp::new(Session::default(), Services::default());
    app.run("layer.new", json!({ "name": "Walls" })).unwrap();
    for name in ["First", "Second", "Third"] {
        app.run("layerstate.save", json!({ "name": name })).unwrap();
        app.run("layer.set", json!({ "name": "Walls", "on": false })).unwrap();
        app.run("layer.set", json!({ "name": "Walls", "on": true })).unwrap();
    }
    app.run("layer.set", json!({ "name": "Walls", "color": 3 })).unwrap();
    let mut h = Harness::builder().with_context_setup(cadcraft_ui_egui::framework::install_headless).with_size(SCREEN).build_ui_state(
        |ui, app: &mut CadApp| {
            app.logic(&ui.ctx().clone());
            app.ui(ui);
        },
        app,
    );
    steps(&mut h, 5);
    h.get_by_role_and_label(Role::ComboBox, "Unsaved Layer State").focus();
    steps(&mut h, 2);
    tap(&mut h, Key::Enter);
    assert!(h.query_by_role_and_label(Role::Button, "Third").is_some(), "Enter on the box opens the list");
    // Nothing is in force (the colour changed): Down from the box goes to the first row.
    tap(&mut h, Key::ArrowDown);
    assert!(focused(&h, "First"), "Down from the box goes to the first state");
    tap(&mut h, Key::ArrowDown);
    assert!(focused(&h, "Second"), "Down goes to the next state");
    tap(&mut h, Key::ArrowDown);
    tap(&mut h, Key::ArrowDown);
    assert!(focused(&h, "Third"), "Down stops at the last state");
    tap(&mut h, Key::ArrowUp);
    assert!(focused(&h, "Second"), "Up goes back one state");
}
