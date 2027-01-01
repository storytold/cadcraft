//! The Find and Replace window: Replace goes through the matches one after another (#4805).

use cadcraft_engine::Session;
use cadcraft_engine::doc::EntityKind;
use cadcraft_ui_egui::{CadApp, Services, dialogs, menus};
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;

/// The window over a drawing with these texts, the first on a locked layer, which has found `old`
/// in them, and `new` to replace it with.
fn found(texts: &[&str], old: &str, new: &str) -> Harness<'static, CadApp> {
    let mut app = CadApp::new(Session::new(), Services::default());
    app.run("layer.new", json!({ "name": "KEEP" })).unwrap();
    for (i, text) in texts.iter().enumerate() {
        let at = app.run("text", json!({ "at": [0, i * 5], "height": 1, "text": text })).unwrap();
        if i == 0 {
            app.run("properties.set", json!({ "handles": [at["handle"]], "layer": "KEEP" })).unwrap();
        }
    }
    app.run("layer.set", json!({ "name": "KEEP", "locked": true })).unwrap();
    menus::activate(&mut app, "find");
    let mut h = Harness::builder()
        .with_context_setup(cadcraft_ui_egui::framework::install_headless)
        .with_size(egui::vec2(900.0, 700.0))
        .build_ui_state(|ui, app: &mut CadApp| dialogs::show(app, ui.ctx()), app);
    h.run_steps(3);
    for (label, typed) in [("Find what:", old), ("Replace with:", new)] {
        h.get_by_role_and_label(Role::TextInput, label).focus();
        h.run_steps(2);
        h.get_by_role_and_label(Role::TextInput, label).type_text(typed);
        h.run_steps(2);
    }
    press(&mut h, "Find All");
    h
}

fn press(h: &mut Harness<'static, CadApp>, button: &str) {
    h.get_by_role_and_label(Role::Button, button).click();
    h.run_steps(3);
}

fn texts(h: &Harness<'static, CadApp>) -> Vec<String> {
    let d = h.state().session.doc().unwrap();
    d.model.iter().filter_map(|e| if let EntityKind::Text(t) = &e.kind { Some(t.value.clone()) } else { None }).collect()
}

/// A first match on a locked layer stays as it is, and Replace goes on to the others.
#[test]
fn replace_goes_past_a_match_on_a_locked_layer() {
    let mut h = found(&["door 1", "door 2", "door 3"], "door", "gate");
    for _ in 0..3 {
        press(&mut h, "Replace");
    }
    assert_eq!(texts(&h), ["door 1", "gate 2", "gate 3"]);
}

/// Texts that still match once replaced get it once each, not the first of them every time.
#[test]
fn replace_goes_on_where_the_new_text_holds_the_old() {
    let mut h = found(&["wall", "door", "door", "door"], "door", "doors");
    for _ in 0..3 {
        press(&mut h, "Replace");
    }
    assert_eq!(texts(&h), ["wall", "doors", "doors", "doors"]);
}
