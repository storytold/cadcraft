use cadcraft_engine::Session;
use cadcraft_ui_egui::{CadApp, Services};
use egui_kittest::{Harness, kittest::Queryable};
use serde_json::json;

fn app() -> CadApp {
    CadApp::new(Session::new(), Services::default())
}

fn configure(app: &mut CadApp) {
    app.run("ui.commandbuttons", json!({"buttons": [{"label": "Mark point", "command": "MARKPOINT"}]})).unwrap();
}

#[test]
fn a_saved_button_waits_for_its_routine_then_starts_interactive_input() {
    let mut before = app();
    configure(&mut before);
    let mut restored = app();
    restored.load_prefs(&before.prefs_json());
    assert!(restored.run("ui.commandbuttons.invoke", json!({"index": 0})).is_err(), "loading preferences must not invent or run a command");
    restored.open_bytes("mark.lsp", b"(defun c:MARKPOINT () (setq picked (getpoint \"Pick: \")))");
    restored.run("ui.commandbuttons.invoke", json!({"index": 0})).unwrap();
    assert!(restored.session.lisp_running(), "the routine is waiting for its point, not run as a blocking JSON call");
    restored.session.cmdline("12,34").unwrap();
    assert!(!restored.session.lisp_running());
    let p = restored.session.lisp_var("picked").as_point().unwrap();
    assert_eq!((p[0], p[1]), (12.0, 34.0));
}

#[test]
fn a_routine_failure_is_reported_to_the_control_caller() {
    let mut app = app();
    configure(&mut app);
    app.open_bytes("mark.lsp", b"(defun c:MARKPOINT () (missing-function))");
    assert!(app.run("ui.commandbuttons.invoke", json!({"index": 0})).is_err(), "a loaded command that fails must not report success");
}

#[test]
fn invalid_configuration_is_atomic_and_does_not_inject_script_text() {
    let mut app = app();
    configure(&mut app);
    let before = app.prefs_json();
    for bad in ["line\nquit", "(setvar \"ORTHOMODE\" 1)", "line 0,0 1,1", "line;quit"] {
        assert!(app.run("ui.commandbuttons", json!({"buttons": [{"label":"Valid", "command":"line"}, {"label":"Invalid", "command":bad}]})).is_err());
        assert_eq!(app.prefs_json(), before);
    }
    app.load_prefs(r#"{"commandButtons": "not a button list"}"#);
    assert_eq!(app.prefs_json(), before);
    assert!(app.run("ui.commandbuttons.invoke", json!({"index": u64::MAX})).is_err());
    let too_many = vec![json!({"label":"Command", "command":"line"}); 65];
    assert!(app.run("ui.commandbuttons", json!({"buttons":too_many})).is_err());
}

#[test]
fn resetting_panels_does_not_remove_user_buttons() {
    let mut app = app();
    configure(&mut app);
    let before = app.run("ui.commandbuttons", json!({})).unwrap();
    app.run("ui.resetpalettes", json!({})).unwrap();
    assert_eq!(app.run("ui.commandbuttons", json!({})).unwrap(), before);
}

#[test]
fn the_editor_applies_changes_only_on_ok_and_discards_cancelled_input() {
    let mut app = app();
    configure(&mut app);
    let saved = app.prefs_json();
    app.run("ui.commandbuttons", serde_json::Value::Null).unwrap();
    let mut h = Harness::builder()
        .with_size(egui::vec2(900.0, 700.0))
        .build_ui_state(|ui, app: &mut CadApp| cadcraft_ui_egui::dialogs::show(app, ui.ctx()), app);
    h.run_steps(3);
    h.get_by_role_and_label(egui::accesskit::Role::TextInput, "Label").type_text("Line");
    h.run_steps(2);
    h.get_by_role_and_label(egui::accesskit::Role::TextInput, "Command").type_text("line");
    h.run_steps(2);
    h.get_by_role_and_label(egui::accesskit::Role::Button, "Add").click();
    h.run_steps(2);
    assert_eq!(h.state().prefs_json(), saved, "editing is a draft until OK");
    h.get_by_role_and_label(egui::accesskit::Role::Button, "Cancel").click();
    h.run_steps(2);
    h.state_mut().run("ui.commandbuttons", serde_json::Value::Null).unwrap();
    h.run_steps(3);
    h.get_by_role_and_label(egui::accesskit::Role::Button, "Remove").click();
    h.run_steps(2);
    h.get_by_role_and_label(egui::accesskit::Role::Button, "OK").click();
    h.run_steps(2);
    assert!(h.state().command_buttons.is_empty(), "the cancelled addition must not return when the editor reopens");
}

#[test]
fn a_command_button_is_keyboard_accessible_and_runs_its_routine() {
    let mut app = app();
    configure(&mut app);
    app.open_bytes("mark.lsp", b"(defun c:MARKPOINT () (setvar \"ORTHOMODE\" 1))");
    let mut h =
        Harness::builder().with_context_setup(cadcraft_ui_egui::framework::install_headless).with_size(egui::vec2(1000.0, 700.0)).build_ui_state(
            |ui, app: &mut CadApp| {
                app.logic(ui.ctx());
                app.ui(ui);
            },
            app,
        );
    h.run_steps(3);
    let button = h.get_by_role_and_label(egui::accesskit::Role::Button, "Mark point");
    button.focus();
    h.run_steps(2);
    if let Ok(directory) = std::env::var("CRAFT_UI_VISUAL_DIR") {
        std::fs::create_dir_all(&directory).unwrap();
        h.render().unwrap().save(std::path::Path::new(&directory).join("command-buttons.png")).unwrap();
    }
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
    assert!(h.state().session.settings.orthomode, "Enter on the focused button must run the same routine as a pointer click");
}
