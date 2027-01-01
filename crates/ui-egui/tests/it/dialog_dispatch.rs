//! Which calls open dialogs and file pickers: typed and menu-invoked commands do, JSON calls never.

use std::cell::Cell;
use std::rc::Rc;

use cadcraft_engine::Session;
use cadcraft_ui_egui::{CadApp, Services, menus};
use egui::{PointerButton, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;

/// An app whose file pickers count their calls and cancel.
fn app() -> (CadApp, Rc<Cell<u32>>) {
    let picks = Rc::new(Cell::new(0));
    let (a, b) = (picks.clone(), picks.clone());
    let services = Services {
        pick_open: Some(Box::new(move || {
            a.set(a.get() + 1);
            None
        })),
        pick_save: Some(Box::new(move |_| {
            b.set(b.get() + 1);
            None
        })),
        ..Services::default()
    };
    (CadApp::new(Session::new(), services), picks)
}

#[test]
fn drafting_settings_menu_opens_the_dialog() {
    let (mut app, _) = app();
    menus::activate(&mut app, "dsettings");
    assert_eq!(app.ui.dialog.as_deref(), Some("dsettings"));
    app.ui.dialog = None;
    app.cmdline("DS");
    assert_eq!(app.ui.dialog.as_deref(), Some("dsettings"));
    app.ui.dialog = None;
    app.run("dsettings", json!({ "gridmajor": 10 })).unwrap();
    assert!(app.ui.dialog.is_none());
    assert_eq!(app.session.settings.gridmajor, 10);
}

/// PARAMETERS opens the Parameters Manager and PARAMETERSCLOSE closes it, and no other dialog.
#[test]
fn parameters_commands_open_and_close_the_dialog() {
    let (mut app, _) = app();
    app.cmdline("PAR");
    assert_eq!(app.ui.dialog.as_deref(), Some("parameters"));
    app.cmdline("PARAMETERSCLOSE");
    assert!(app.ui.dialog.is_none());
    app.ui.dialog = Some("units".into());
    app.cmdline("PARAMETERSCLOSE");
    assert_eq!(app.ui.dialog.as_deref(), Some("units"));
}

/// The Properties menu item shows the Properties palette.
#[test]
fn properties_menu_shows_the_palette() {
    let (mut app, _) = app();
    app.ui.show_palettes = false;
    app.run("properties", json!({})).unwrap();
    assert!(!app.ui.show_palettes, "JSON calls only read properties");
    menus::activate(&mut app, "properties");
    assert!(app.ui.show_palettes);
}

/// File commands with JSON parameters never open a picker; typed or from a menu they ask, Save As
/// with its dialog first and QSAVE of an untitled drawing with the picker straight away.
#[test]
fn json_file_commands_never_open_pickers() {
    let (mut app, picks) = app();
    for c in ["open", "saveas", "qsave"] {
        assert!(app.run(c, json!({})).is_err(), "{c} {{}} reports the missing path");
    }
    app.cmdline("open {}");
    assert_eq!(picks.get(), 0);
    // Typed, chosen from the menu or the ui.* shortcut commands: the pickers — Save As first
    // its dialog (file type, version), QSAVE of an untitled drawing the picker straight away.
    for c in ["open", "saveas", "qsave"] {
        app.start(c);
    }
    assert_eq!(picks.get(), 2);
    assert_eq!(app.ui.dialog.as_deref(), Some("saveas"));
    app.ui.dialog = None;
    app.run("ui.open", json!({})).unwrap();
    app.run("ui.saveas", json!({})).unwrap();
    assert_eq!(picks.get(), 3);
    assert_eq!(app.ui.dialog.as_deref(), Some("saveas"));
}

/// The web has no file system to read a typed name from: `OPEN plan.dxf` still shows the
/// picker there, and the command line says the name was not used instead of dropping it unseen.
#[test]
fn without_a_file_system_a_typed_open_name_is_reported_not_dropped() {
    let (mut app, picks) = app();
    app.services.no_file_system = true;
    let reported = |app: &CadApp, before: usize| app.session.log[before..].iter().any(|l| l.contains("plan.dxf") && l.contains("no file system"));
    let before = app.session.log.len();
    app.cmdline("OPEN plan.dxf");
    assert_eq!(picks.get(), 1, "the picker is shown as before");
    assert!(reported(&app, before), "{:?}", app.session.log);
    // Typed with the Greek keyboard layout active, it is the same OPEN.
    let before = app.session.log.len();
    app.cmdline("ΟΠΕΝ plan.dxf");
    assert_eq!(picks.get(), 2, "the picker is shown");
    assert!(reported(&app, before), "{:?}", app.session.log);
    // A bare OPEN names no file, so there is nothing to report.
    let before = app.session.log.len();
    app.cmdline("OPEN");
    assert_eq!(picks.get(), 3);
    assert!(!app.session.log[before..].iter().any(|l| l.contains("no file system")), "{:?}", app.session.log);
}

/// The engine leaves a plotted file out of the command history where the host has no file system
/// (`Session::no_file_system`), so the app has to pass its host's flag on.
#[test]
fn a_typed_plot_keeps_to_whether_the_host_has_a_file_system() {
    for no_file_system in [false, true] {
        let app = CadApp::new(Session::new(), Services { no_file_system, ..Services::default() });
        assert_eq!(app.session.no_file_system, no_file_system);
    }
}

/// A command typed with the Greek keyboard layout active is the Latin name's keys for the
/// interface's own commands too: ΛΑΥΕΡ opens the Layers dialog and `;ΣΑΩΕ` (the Q key types a
/// semicolon) asks where to save a drawing that has no file, as LAYER and QSAVE do.
#[test]
fn greek_layout_names_open_the_dialogs_and_pickers() {
    let (mut app, picks) = app();
    app.cmdline("ΛΑΥΕΡ");
    assert_eq!(app.ui.dialog.as_deref(), Some("layers"));
    app.ui.dialog = None;
    app.cmdline("λάυερ");
    assert_eq!(app.ui.dialog.as_deref(), Some("layers"), "lower case and an accent");
    app.ui.dialog = None;
    assert_eq!(picks.get(), 0);
    app.cmdline(";ΣΑΩΕ");
    assert_eq!(picks.get(), 1, "the Save picker opens");
}

#[test]
fn typed_json_form_runs_the_command() {
    let (mut app, _) = app();
    app.cmdline("LAYER");
    assert_eq!(app.ui.dialog.as_deref(), Some("layers"));
    app.ui.dialog = None;
    let n = app.session.log.len();
    app.cmdline("layer {}");
    assert!(app.ui.dialog.is_none());
    assert!(app.session.log[n..].iter().any(|l| l.contains("\"layers\"")), "the layer list is echoed");
    app.cmdline(r#"dsettings {"gridmajor": 7}"#);
    assert!(app.ui.dialog.is_none());
    assert_eq!(app.session.settings.gridmajor, 7);
}

/// PLOT and PRINT from the menu or typed open the Plot dialog; the JSON form plots without it.
#[test]
fn print_opens_the_plot_dialog_but_json_plot_never_does() {
    let (mut app, picks) = app();
    menus::activate(&mut app, "plot");
    assert_eq!(app.ui.dialog.as_deref(), Some("plot"));
    app.ui.dialog = None;
    app.cmdline("PRINT");
    assert_eq!(app.ui.dialog.as_deref(), Some("plot"), "the typed alias opens it too");
    app.ui.dialog = None;
    // Without an I/O hook the plot itself fails here; what matters is that no dialog or picker opens.
    let _ = app.run("plot", json!({ "layout": "Model", "plotArea": "extents" }));
    app.cmdline(r#"plot {"layout": "Model"}"#);
    assert!(app.ui.dialog.is_none());
    assert_eq!(picks.get(), 0);
}

/// Cancel in the Plot dialog leaves the drawing as it was and asks for no file.
#[test]
fn canceling_plot_dialog_preserves_drawing_and_does_not_open_picker() {
    let (mut app, picks) = app();
    menus::activate(&mut app, "plot");
    let drawing = app.session.doc().unwrap().clone();
    let mut harness =
        Harness::builder().with_context_setup(cadcraft_ui_egui::framework::install_headless).with_size(vec2(1280.0, 800.0)).build_ui_state(
            |ui, app: &mut CadApp| {
                app.logic(&ui.ctx().clone());
                app.ui(ui);
            },
            app,
        );
    harness.run_steps(4);
    assert_eq!(harness.state().ui.dialog.as_deref(), Some("plot"));
    assert_eq!(harness.state().session.doc().unwrap(), &drawing);

    harness.get_by_label("Cancel").click_button(PointerButton::Primary);
    harness.run_steps(3);
    assert!(harness.state().ui.dialog.is_none());
    assert_eq!(harness.state().session.doc().unwrap(), &drawing);
    assert_eq!(picks.get(), 0);
}

#[test]
fn escape_closes_wblock_and_rename_with_untouched_field_focused() {
    use egui::accesskit::Role;
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;

    // Write Block: create a block so "Block name" is enabled; Escape closes the open dropdown first,
    // then closes the dialog while an untouched field has focus.
    let mut app = CadApp::new(Session::default(), Services::default());
    app.ui.start_tab = false;
    app.ui.in_window_menu = false;
    let l = app.run("line", json!({ "points": [[0, 0], [5, 0]] })).unwrap()["handles"][0].clone();
    app.run("block", json!({ "name": "B1", "base": [0, 0], "handles": [l], "keep": "delete" })).unwrap();
    app.ui.dialog = Some("wblock".into());
    let mut h =
        Harness::builder().with_context_setup(cadcraft_ui_egui::framework::install_headless).with_size(egui::vec2(1200.0, 900.0)).build_ui_state(
            |ui, app: &mut CadApp| {
                app.logic(&ui.ctx().clone());
                app.ui(ui);
            },
            app,
        );
    h.run_steps(5);
    h.get_by_role_and_label(Role::RadioButton, "Block").click();
    h.run_steps(3);
    h.get_by_role_and_label(Role::ComboBox, "Block name").click();
    h.run_steps(3);
    assert!(h.query_by_role_and_label(Role::ListBoxOption, "B1").is_some(), "Block name dropdown opened");
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert_eq!(h.state().ui.dialog.as_deref(), Some("wblock"), "Escape closes the open dropdown before the dialog");
    h.get_by_role_and_label(Role::TextInput, "File name and path").focus();
    h.run_steps(2);
    assert!(h.get_by_role_and_label(Role::TextInput, "File name and path").is_focused());
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert!(h.state().ui.dialog.is_none(), "Escape closes Write Block while a field has focus");

    // Rename: focus the untouched New name field, then Escape closes it.
    let mut app = CadApp::new(Session::default(), Services::default());
    app.ui.start_tab = false;
    app.ui.in_window_menu = false;
    app.run("layer.new", json!({ "name": "Walls" })).unwrap();
    menus::activate(&mut app, "rename");
    let mut h =
        Harness::builder().with_context_setup(cadcraft_ui_egui::framework::install_headless).with_size(egui::vec2(1200.0, 900.0)).build_ui_state(
            |ui, app: &mut CadApp| {
                app.logic(&ui.ctx().clone());
                app.ui(ui);
            },
            app,
        );
    h.run_steps(5);
    h.get(egui_kittest::kittest::by().role(Role::TextInput).label_contains("New name")).focus();
    h.run_steps(2);
    assert!(h.get(egui_kittest::kittest::by().role(Role::TextInput).label_contains("New name")).is_focused());
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert!(h.state().ui.dialog.is_none(), "Escape closes Rename while a field has focus");
}
