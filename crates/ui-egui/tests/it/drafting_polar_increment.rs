//! Drafting Settings shows the polar increment angle as picked, not its radians round trip (#1237).

use cadcraft_engine::Session;
use cadcraft_ui_egui::{CadApp, Services, dialogs, theme};
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

fn shown_increment(degrees: f64) -> (String, f64, f64) {
    let mut app = CadApp::new(Session::new(), Services::default());
    app.run("setvar", json!({"name": "POLARANG", "value": degrees})).unwrap();
    let stored = app.session.settings.polarang;
    app.ui.dialog = Some("dsettings".into());
    let mut h =
        Harness::builder().with_context_setup(cadcraft_ui_egui::framework::install_headless).with_size(egui::vec2(800.0, 600.0)).build_ui_state(
            |ui, app: &mut CadApp| {
                theme::apply(ui.ctx(), egui::Theme::Dark, false);
                dialogs::show(app, ui.ctx());
            },
            app,
        );
    h.run_steps(5);
    let combo = h.get_by_role(Role::ComboBox).accesskit_node().value().unwrap_or_default().to_string();
    (combo, stored, h.state().session.settings.polarang)
}

#[test]
fn polar_increment_angles_show_as_picked() {
    for (degrees, text) in [(15.0, "15"), (30.0, "30"), (22.5, "22.5"), (45.0, "45")] {
        let (shown, stored, after) = shown_increment(degrees);
        assert_eq!(shown, text, "POLARANG {degrees}");
        assert_eq!(after, stored, "opening the dialog must not change POLARANG {degrees}");
    }
}

#[test]
fn a_finer_polar_increment_is_shown_rounded_and_kept() {
    let (shown, stored, after) = shown_increment(12.3456789);
    assert_eq!(shown, "12.345679");
    assert_eq!(after, stored, "opening the dialog must not round POLARANG");
}

#[test]
fn browsing_increment_angle_with_arrows_does_not_change_polarang_until_commit() {
    let mut app = CadApp::new(Session::new(), Services::default());
    app.run("setvar", json!({"name": "POLARANG", "value": 90.0})).unwrap();
    let before = app.session.settings.polarang;
    app.ui.dialog = Some("dsettings".into());
    let mut h =
        Harness::builder().with_context_setup(cadcraft_ui_egui::framework::install_headless).with_size(egui::vec2(1200.0, 1000.0)).build_ui_state(
            |ui, app: &mut CadApp| {
                app.logic(&ui.ctx().clone());
                app.ui(ui);
            },
            app,
        );
    h.run_steps(5);
    h.get_by_role_and_label(Role::ComboBox, "Increment angle").click();
    h.run_steps(3);
    assert!(h.query_by_role_and_label(Role::ListBoxOption, "45").is_some(), "first click opens list");
    h.key_press(egui::Key::ArrowDown);
    h.run_steps(3);
    assert_eq!(h.state().session.settings.polarang, before, "Down arrow in open list must not change POLARANG");
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert_eq!(h.state().session.settings.polarang, before, "Escape leaves POLARANG unchanged");
    assert!(h.query_by_role_and_label(Role::ListBoxOption, "45").is_none(), "Escape closes list");

    // Enter commits the newly highlighted angle.
    h.get_by_role_and_label(Role::ComboBox, "Increment angle").click();
    h.run_steps(3);
    assert!(h.query_by_role_and_label(Role::ListBoxOption, "45").is_some(), "second click opens list");
    h.key_press(egui::Key::ArrowDown);
    h.run_steps(3);
    let shown = h.get_by_role_and_label(Role::ComboBox, "Increment angle").value();
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
    let deg = h.state().session.settings.polarang.to_degrees();
    assert!((deg - 45.0).abs() < 1e-6, "Enter commits 45°, got {deg} (shown before Enter: {shown:?})");
}

#[test]
fn escape_in_additional_angles_does_not_keep_typed_angles() {
    let mut app = CadApp::new(Session::new(), Services::default());
    app.run("setvar", json!({"name": "POLARADDANG", "value": "15"})).unwrap();
    app.session.settings.polar_flags |= cadcraft_engine::snap::tracking::polarmode::ADDITIONAL;
    let initial = app.session.settings.polaraddang.clone();
    assert_eq!(initial.len(), 1);
    app.ui.dialog = Some("dsettings".into());
    let mut h =
        Harness::builder().with_context_setup(cadcraft_ui_egui::framework::install_headless).with_size(egui::vec2(1200.0, 1000.0)).build_ui_state(
            |ui, app: &mut CadApp| {
                app.logic(&ui.ctx().clone());
                app.ui(ui);
            },
            app,
        );
    h.run_steps(5);

    // Type a parseable new list of angles and press Escape: intermediate text must not be stored.
    h.get_by_role_and_label(Role::TextInput, "Additional angles").focus();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_steps(1);
    h.event(egui::Event::Text("30; 45".into()));
    h.run_steps(3);
    assert_eq!(h.state().session.settings.polaraddang, initial, "typing before commit must not store intermediate angles");
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert_eq!(h.state().session.settings.polaraddang, initial, "Escape discards typed additional angles");
    assert_eq!(h.get_by_role_and_label(Role::TextInput, "Additional angles").value().as_deref(), Some("15"));

    // Committing with Enter stores the new list.
    h.get_by_role_and_label(Role::TextInput, "Additional angles").focus();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_steps(1);
    h.event(egui::Event::Text("30; 45".into()));
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
    let degs: Vec<f64> = h.state().session.settings.polaraddang.iter().map(|a| a.to_degrees()).collect();
    assert_eq!(degs.len(), 2);
    assert!((degs[0] - 30.0).abs() < 1e-6 && (degs[1] - 45.0).abs() < 1e-6, "Enter commits additional angles: {degs:?}");

    // Committing by losing focus (Tab) also stores the new list.
    h.get_by_role_and_label(Role::TextInput, "Additional angles").focus();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_steps(1);
    h.event(egui::Event::Text("60".into()));
    h.run_steps(2);
    h.key_press(egui::Key::Tab);
    h.run_steps(3);
    let degs: Vec<f64> = h.state().session.settings.polaraddang.iter().map(|a| a.to_degrees()).collect();
    assert_eq!(degs.len(), 1);
    assert!((degs[0] - 60.0).abs() < 1e-6, "Tab blur commits additional angles: {degs:?}");
}

#[test]
fn invalid_additional_angles_keep_typed_text_and_report_error() {
    let mut app = CadApp::new(Session::new(), Services::default());
    app.run("setvar", json!({"name": "POLARADDANG", "value": "15"})).unwrap();
    app.session.settings.polar_flags |= cadcraft_engine::snap::tracking::polarmode::ADDITIONAL;
    let initial = app.session.settings.polaraddang.clone();
    app.ui.dialog = Some("dsettings".into());
    let mut h =
        Harness::builder().with_context_setup(cadcraft_ui_egui::framework::install_headless).with_size(egui::vec2(1200.0, 1000.0)).build_ui_state(
            |ui, app: &mut CadApp| {
                app.logic(&ui.ctx().clone());
                app.ui(ui);
            },
            app,
        );
    h.run_steps(5);

    let replace_and_enter = |h: &mut Harness<'_, CadApp>, text: &str| {
        h.get_by_role_and_label(Role::TextInput, "Additional angles").focus();
        h.run_steps(2);
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        h.run_steps(1);
        if text.is_empty() {
            h.key_press(egui::Key::Backspace);
        } else {
            h.event(egui::Event::Text(text.into()));
        }
        h.run_steps(2);
        h.key_press(egui::Key::Enter);
        h.run_steps(3);
    };

    // An invalid entry keeps the typed text, marks the field invalid with the message for screen
    // readers, and shows the visible explanation below the row.
    replace_and_enter(&mut h, "10;2x");
    assert_eq!(h.state().session.settings.polaraddang, initial, "invalid list does not overwrite POLARADDANG");
    let field = h.get_by_role_and_label(Role::TextInput, "Additional angles");
    assert_eq!(field.value().as_deref(), Some("10;2x"), "typed text is kept");
    assert_eq!(field.accesskit_node().data().invalid(), Some(egui::accesskit::Invalid::True), "invalid field is marked for screen readers");
    assert!(
        field.accesskit_node().description().as_deref().is_some_and(|d| d.contains("2x is not a number.")),
        "invalid field attaches the error message: {:?}",
        field.accesskit_node().description()
    );
    assert!(h.query_by_role_and_label(Role::Label, "2x is not a number.").is_some(), "error names the invalid entry");

    // Fixing the entry clears the error, clears invalid state, and updates POLARADDANG.
    replace_and_enter(&mut h, "10;20");
    let degs: Vec<f64> = h.state().session.settings.polaraddang.iter().map(|a| a.to_degrees()).collect();
    assert_eq!(degs.len(), 2);
    assert!((degs[0] - 10.0).abs() < 1e-6 && (degs[1] - 20.0).abs() < 1e-6, "fixed list updates POLARADDANG: {degs:?}");
    assert!(h.query_by_role_and_label(Role::Label, "2x is not a number.").is_none(), "error clears after valid edit");
    assert_eq!(
        h.get_by_role_and_label(Role::TextInput, "Additional angles").accesskit_node().data().invalid(),
        None,
        "valid list clears invalid state"
    );

    // More than ten angles keeps the typed text and reports the ten-angle limit.
    let too_many = "1;2;3;4;5;6;7;8;9;10;11";
    let before_too_many = h.state().session.settings.polaraddang.clone();
    replace_and_enter(&mut h, too_many);
    assert_eq!(h.state().session.settings.polaraddang, before_too_many, "over-limit list does not overwrite POLARADDANG");
    assert_eq!(h.get_by_role_and_label(Role::TextInput, "Additional angles").value().as_deref(), Some(too_many), "over-limit text is kept");
    assert!(h.query_by_role_and_label(Role::Label, "Enter at most 10 angles.").is_some(), "error explains the ten-angle limit");

    // Clearing the field clears the error and empties POLARADDANG.
    replace_and_enter(&mut h, "");
    assert!(h.state().session.settings.polaraddang.is_empty(), "clearing empties POLARADDANG");
    assert!(h.query_by_role_and_label(Role::Label, "Enter at most 10 angles.").is_none(), "error clears after clearing input");
}

#[test]
fn rejected_additional_angles_clear_when_another_dialog_replaces_drafting_settings() {
    let mut app = CadApp::new(Session::new(), Services::default());
    app.run("setvar", json!({"name": "POLARADDANG", "value": "15"})).unwrap();
    app.session.settings.polar_flags |= cadcraft_engine::snap::tracking::polarmode::ADDITIONAL;
    app.ui.dialog = Some("dsettings".into());
    let mut h =
        Harness::builder().with_context_setup(cadcraft_ui_egui::framework::install_headless).with_size(egui::vec2(1200.0, 1000.0)).build_ui_state(
            |ui, app: &mut CadApp| {
                app.logic(&ui.ctx().clone());
                app.ui(ui);
            },
            app,
        );
    h.run_steps(5);

    h.get_by_role_and_label(Role::TextInput, "Additional angles").focus();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_steps(1);
    h.event(egui::Event::Text("10;2x".into()));
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
    assert!(h.query_by_role_and_label(Role::Label, "2x is not a number.").is_some(), "rejected text shows error");

    // Replacing Drafting Settings with Drawing Units discards the rejected angle text.
    h.state_mut().ui.dialog = Some("units".into());
    h.run_steps(4);
    h.state_mut().ui.dialog = Some("dsettings".into());
    h.run_steps(5);

    let field = h.get_by_role_and_label(Role::TextInput, "Additional angles");
    assert_eq!(field.value().as_deref(), Some("15"), "reopening shows saved angles instead of stale rejected text");
    assert_eq!(field.accesskit_node().data().invalid(), None, "reopened field is no longer marked invalid");
    assert!(h.query_by_role_and_label(Role::Label, "2x is not a number.").is_none(), "stale error message is cleared");
}
