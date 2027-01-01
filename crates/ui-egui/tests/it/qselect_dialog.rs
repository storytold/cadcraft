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
    let mut h = Harness::builder()
        .with_size(egui::vec2(900.0, 700.0))
        .with_context_setup(|ctx| {
            cadcraft_ui_egui::framework::install_headless(ctx);
            theme::install_fonts(ctx, "en");
        })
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
    let value = || by().role(egui::accesskit::Role::ComboBox).label("Value:");
    h.get(value()).focus();
    h.run_steps(2);
    h.get(value()).type_text("0");
    h.run_steps(2);
    h.get_by_label("  OK  ").click();
    h.run_steps(3);

    let picked: Vec<String> = h.state().session.selection().iter().map(|h| h.hex()).collect();
    assert_eq!(picked, vec![on_zero["handle"].as_str().unwrap().to_string()], "only the text on layer 0 is selected");
}

#[test]
fn browsing_apply_to_and_object_type_does_not_apply_until_commit() {
    use egui::accesskit::Role;

    let mut app = CadApp::new(Session::new(), Services::default());
    let line = app.run("line", json!({ "points": [[0, 0], [10, 0]] })).unwrap()["handles"][0].as_str().unwrap().to_string();
    app.run("circle", json!({ "center": [5, 5], "radius": 2 })).unwrap();
    app.run("select", json!({ "handles": [line] })).unwrap();
    app.ui.dialog = Some("qselect".into());
    let mut h = Harness::builder()
        .with_size(egui::vec2(900.0, 700.0))
        .with_context_setup(|ctx| {
            cadcraft_ui_egui::framework::install_headless(ctx);
            theme::install_fonts(ctx, "en");
        })
        .build_ui_state(
            |ui, app: &mut CadApp| {
                theme::apply(ui.ctx(), egui::Theme::Dark, false);
                dialogs::show(app, ui.ctx());
            },
            app,
        );
    h.run_steps(4);

    // 1. Apply to: Down moves highlight to Current selection (which has only the Line) without
    // re-running qselect.info before commit; Escape restores Entire drawing.
    let apply_before = h.get_by_role_and_label(Role::ComboBox, "Apply to:").value();
    assert!(h.query_by_label("Radius").is_some(), "Entire drawing includes Circle's Radius property");
    h.get_by_role_and_label(Role::ComboBox, "Apply to:").click();
    h.run_steps(3);
    h.key_press(egui::Key::ArrowDown);
    h.run_steps(3);
    assert_ne!(h.get_by_role_and_label(Role::ComboBox, "Apply to:").value(), apply_before, "Down moves Apply to highlight");
    assert!(h.query_by_label("Radius").is_some(), "Down on Apply to must not re-query properties before commit");
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert_eq!(h.get_by_role_and_label(Role::ComboBox, "Apply to:").value(), apply_before, "Escape restores Apply to");

    // 2. Object type: stepping to Line moves highlight without re-querying properties before commit;
    // Escape restores Multiple, while Enter commits Line and drops Circle's Radius property.
    let type_before = h.get_by_role_and_label(Role::ComboBox, "Object type:").value();
    h.get_by_role_and_label(Role::ComboBox, "Object type:").click();
    h.run_steps(3);
    h.key_press(egui::Key::ArrowDown);
    h.run_steps(2);
    h.key_press(egui::Key::ArrowDown);
    h.run_steps(3);
    let highlighted = h.get_by_role_and_label(Role::ComboBox, "Object type:").value();
    assert!(highlighted.as_deref().is_some_and(|s| s.starts_with("Line")), "two Down steps highlight Line, got {highlighted:?}");
    assert!(h.query_by_label("Radius").is_some(), "Down on Object type must not re-query properties before commit");
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert_eq!(h.get_by_role_and_label(Role::ComboBox, "Object type:").value(), type_before, "Escape restores Object type");

    // Enter commits Line and refreshes the properties list (Radius is no longer offered).
    h.get_by_role_and_label(Role::ComboBox, "Object type:").click();
    h.run_steps(3);
    h.key_press(egui::Key::ArrowDown);
    h.run_steps(2);
    h.key_press(egui::Key::ArrowDown);
    h.run_steps(3);
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
    assert_eq!(h.get_by_role_and_label(Role::ComboBox, "Object type:").value(), highlighted, "Enter commits Object type");
    assert!(h.query_by_label("Radius").is_none(), "committing Line refreshes properties and drops Radius");
}
