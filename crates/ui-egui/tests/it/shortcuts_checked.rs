//! `ui.set` and saved preferences check shortcuts and report bindings removed for Restore Interface.
//! A malformed shortcut preference leaves the shortcuts as they are.

use cadcraft_engine::Session;
use cadcraft_ui_egui::control::{ControlRequest, Outcome, handle};
use cadcraft_ui_egui::{CadApp, Services};
use serde_json::{Value, json};

fn call(app: &mut CadApp, ctx: &egui::Context, method: &str, params: Value) -> Value {
    let (req, _reply) = ControlRequest::new(method, params);
    match handle(app, ctx, &req) {
        Outcome::Done(v) => v,
        _ => panic!("unexpected screenshot"),
    }
}

#[test]
fn ui_set_keeps_only_shortcuts_the_preferences_would() {
    let mut app = CadApp::new(Session::new(), Services::default());
    let ctx = egui::Context::default();
    cadcraft_ui_egui::framework::install_headless(&ctx);
    let v = call(
        &mut app,
        &ctx,
        "ui.set",
        json!({"shortcuts": {"line": "Ctrl+Shift+L", "circle": "not a key", "nosuchcommand": "Ctrl+Shift+K", "move": "Ctrl+Shift+L"}}),
    );
    assert_eq!(v["ok"], true, "{v}");
    let ids: Vec<&String> = app.ui.shortcuts.keys().collect();
    assert_eq!(ids, vec!["line"], "a bad key, an unknown command and a key taken twice are dropped: {:?}", app.ui.shortcuts);
}

#[test]
fn a_malformed_preference_keeps_the_shortcuts() {
    let mut app = CadApp::new(Session::new(), Services::default());
    app.load_prefs(r#"{"shortcuts": {"line": "Ctrl+Shift+L"}}"#);
    assert_eq!(app.ui.shortcuts.len(), 1);
    app.load_prefs(r#"{"shortcuts": "Ctrl+Shift+L"}"#);
    assert_eq!(app.ui.shortcuts.get("line").map(String::as_str), Some("Ctrl+Shift+L"), "not cleared");
}

#[test]
fn a_saved_restore_binding_is_reported_once_and_stays_removed() {
    let mut app = CadApp::new(Session::empty(), Services::default());
    let prefs = json!({
        "interfaceLanguage": "en",
        "shortcuts": {"circle": " shift + command + F12 ", "line": "Ctrl+Shift+F12", "move": "Cmd+Shift+Alt+F12", "arc": "bad key"}
    });
    let before = app.session.log.len();
    app.load_prefs(&prefs.to_string());
    app.load_prefs(&prefs.to_string());

    let notices = &app.session.log[before..];
    let mac = cfg!(target_os = "macos");
    let chord = if mac || cfg!(target_arch = "wasm32") { "Cmd+Shift+F12" } else { "Ctrl+Shift+F12" };
    assert_eq!(notices.len(), if mac { 1 } else { 2 }, "{notices:?}");
    assert!(notices.iter().any(|message| message.contains(chord) && message.contains("Restore Interface") && message.contains("CIRCLE")));
    assert_eq!(notices.iter().any(|message| message.contains("LINE")), !mac);
    assert!(!app.ui.shortcuts.contains_key("circle"));
    assert_eq!(app.ui.shortcuts.contains_key("line"), mac);
    assert_eq!(app.ui.shortcuts.get("move").map(String::as_str), Some("Cmd+Shift+Alt+F12"));
    assert!(!app.ui.shortcuts.contains_key("arc"));

    let mut restarted = CadApp::new(Session::empty(), Services::default());
    let before = restarted.session.log.len();
    restarted.load_prefs(&app.prefs_json());
    assert_eq!(restarted.ui.shortcuts, app.ui.shortcuts);
    assert_eq!(restarted.session.log.len(), before);
}

#[test]
fn ui_set_reports_a_discarded_restore_binding_after_validation() {
    let mut app = CadApp::new(Session::new(), Services::default());
    let ctx = egui::Context::default();
    cadcraft_ui_egui::framework::install_headless(&ctx);
    let before = app.session.log.len();
    let docking = cadcraft_ui_egui::docking::Workspace::new(craft_behavior::dock::Layout::new(None, Vec::new()));
    let v = call(&mut app, &ctx, "ui.set", json!({"shortcuts": {"circle": "Cmd+Shift+F12"}, "docking": docking}));
    assert_eq!(v["ok"], false, "{v}");
    assert!(v["error"].as_str().is_some_and(|error| error.contains("document view")), "{v}");
    assert_eq!(app.session.log.len(), before);

    let patch = json!({"shortcuts": {"circle": "Cmd+Shift+F12"}});
    for _ in 0..2 {
        let v = call(&mut app, &ctx, "ui.set", patch.clone());
        assert_eq!(v["ok"], true, "{v}");
    }
    let notices = &app.session.log[before..];
    assert_eq!(notices.len(), 1, "{notices:?}");
    assert!(notices[0].contains("CIRCLE"));
    assert!(app.ui.shortcuts.is_empty());
}
