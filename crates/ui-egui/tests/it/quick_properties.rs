//! Quick Properties keeps a field's unconfirmed text with the drawing it was typed in.

use cadcraft_engine::Session;
use cadcraft_engine::doc::EntityKind;
use cadcraft_ui_egui::{CadApp, Services};
use egui::{Key, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{Queryable, by};
use serde_json::json;

fn texts(app: &CadApp) -> Vec<(String, String)> {
    app.session
        .doc()
        .unwrap()
        .model
        .iter()
        .filter_map(|e| if let EntityKind::Text(t) = &e.kind { Some((e.handle.hex(), t.value.clone())) } else { None })
        .collect()
}

fn field<'h>(h: &'h Harness<'static, CadApp>, shown: &'h str) -> egui_kittest::Node<'h> {
    h.get(by().role(egui::accesskit::Role::TextInput).value(shown).predicate(|node| !node.is_hidden()))
}

#[test]
fn text_typed_in_one_drawing_never_reaches_another() {
    let mut app = CadApp::new(Session::default(), Services::default());
    app.run("qpmode", json!({ "on": true })).unwrap();
    app.run("text", json!({ "at": [0, 0], "text": "First", "height": 1 })).unwrap();
    let handle = texts(&app)[0].0.clone();
    app.run("select", json!({ "handles": [handle] })).unwrap();
    let first = app.session.active;
    // Quick Properties' Layer and Linetype boxes have no accessible name yet, which this test
    // does not cover.
    let mut h = Harness::builder()
        .with_context_setup(cadcraft_ui_egui::framework::install_headless)
        .with_size(vec2(1200.0, 900.0))
        .with_accessibility_check(false)
        .build_ui_state(
            |ui, app: &mut CadApp| {
                app.logic(ui.ctx());
                cadcraft_ui_egui::quick::quick_properties(app, ui.ctx());
            },
            app,
        );
    h.run_steps(4);
    // Typed into the Contents field, not confirmed yet.
    field(&h, "First").focus();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, Key::A);
    h.run_steps(1);
    field(&h, "First").type_text("Typed");
    h.run_steps(2);
    // Meanwhile a script or an agent opens another drawing and selects a text there with the
    // same handle (handles repeat across drawings).
    h.state_mut().run("new", json!({})).unwrap();
    h.state_mut().run("text", json!({ "at": [0, 0], "text": "Second", "height": 1 })).unwrap();
    h.state_mut().run("select", json!({ "handles": [handle] })).unwrap();
    h.run_steps(3);
    // Enter, as the field had focus: the second drawing keeps its text.
    h.key_press(Key::Enter);
    h.run_steps(3);
    assert_eq!(texts(h.state()), [(handle.clone(), "Second".to_string())]);
    h.state_mut().run("document.switch", json!({ "index": first })).unwrap();
    h.run_steps(3);
    assert_eq!(texts(h.state()), [(handle, "First".to_string())]);
}
