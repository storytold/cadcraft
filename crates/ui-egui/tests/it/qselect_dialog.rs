//! Quick Select finds objects by a layer whose name is a number, such as the default layer "0"
//! (#3789): the value typed in the dialog reaches the engine as the text the user typed, and is
//! compared as a layer name, not as the colour with that index.

use cadcraft_engine::Session;
use cadcraft_ui_egui::{CadApp, Services, dialogs, theme};
use egui_kittest::Harness;
use egui_kittest::kittest::{Queryable, by};
use serde_json::json;

#[test]
fn quick_select_finds_text_on_a_layer_named_with_digits() {
    let mut app = CadApp::new(Session::new(), Services::default());
    let on_zero = app.run("text", json!({ "at": [0, 0], "text": "a", "height": 2.5 })).unwrap();
    app.run("layer.new", json!({ "name": "Notes", "current": true })).unwrap();
    app.run("text", json!({ "at": [0, 10], "text": "b", "height": 2.5 })).unwrap();
    // A layer named like the colour with index 0: the typed `0` is a layer name, not a colour.
    app.run("layer.new", json!({ "name": "ByBlock", "current": true })).unwrap();
    app.run("text", json!({ "at": [0, 20], "text": "c", "height": 2.5 })).unwrap();
    app.ui.dialog = Some("qselect".into());
    // The dialog's three drop-downs have no accessible name yet; that is not what this test is about.
    let mut h = Harness::builder()
        .with_size(egui::vec2(900.0, 700.0))
        .with_accessibility_check(false)
        .with_context_setup(|ctx| theme::install_fonts(ctx, "en"))
        .build_ui_state(
            |ui, app: &mut CadApp| {
                theme::apply(ui.ctx(), egui::Theme::Dark, false);
                dialogs::show(app, ui.ctx());
            },
            app,
        );
    h.run_steps(3);
    h.get_by_label("Layer").click();
    h.run_steps(2);
    let value = || by().role(egui::accesskit::Role::TextInput).label("Value:");
    h.get(value()).focus();
    h.run_steps(2);
    h.get(value()).type_text("0");
    h.run_steps(2);
    h.get_by_label("  OK  ").click();
    h.run_steps(3);

    let picked: Vec<String> = h.state().session.selection().iter().map(|h| h.hex()).collect();
    assert_eq!(picked, vec![on_zero["handle"].as_str().unwrap().to_string()], "only the text on layer 0 is selected");
}
