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
        "shortcuts": {
            "circle": " shift + command + F12 ", "line": "Ctrl+Shift+F12", "move": "Cmd+Shift+Alt+F12",
            "plot": "Cmd+Ctrl+Shift+F12", "arc": "bad key"
        }
    });
    let before = app.session.log.len();
    app.load_prefs(&prefs.to_string());
    app.load_prefs(&prefs.to_string());

    let notices = &app.session.log[before..];
    let mac = cfg!(target_os = "macos");
    let chord = if mac || cfg!(target_arch = "wasm32") { "Cmd+Shift+F12" } else { "Ctrl+Shift+F12" };
    assert_eq!(notices.len(), if mac { 2 } else { 1 }, "{notices:?}");
    assert!(notices.iter().any(|message| message.contains(chord) && message.contains("Restore Interface") && message.contains("CIRCLE")));
    assert_eq!(notices.iter().any(|message| message.contains("Cmd+Ctrl+Shift+F12") && message.contains("PLOT")), mac);
    assert!(!notices.iter().any(|message| message.contains("LINE")));
    assert!(!app.ui.shortcuts.contains_key("circle"));
    assert!(!app.ui.shortcuts.contains_key("plot"));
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
    let docking = cadcraft_ui_egui::docking::Workspace::new(craft::behavior::dock::Layout::new(None, Vec::new()));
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

#[test]
fn duplicate_restore_bindings_do_not_flood_history_even_after_a_retry() {
    let mut shortcuts = serde_json::Map::new();
    shortcuts.insert("arc".into(), json!("Cmd+Shift+F12"));
    shortcuts.extend((0..5_001).map(|i| (format!("c:{i}"), json!("Cmd+Shift+F12"))));
    shortcuts.insert("move".into(), json!("Cmd+Shift+Alt+F12"));
    let patch = json!({"shortcuts": shortcuts});
    let prefs = patch.to_string();
    let ctx = egui::Context::default();
    cadcraft_ui_egui::framework::install_headless(&ctx);
    let apply = |app: &mut CadApp, from_prefs| {
        if from_prefs {
            app.load_prefs(&prefs);
        } else {
            let v = call(app, &ctx, "ui.set", patch.clone());
            assert_eq!(v["ok"], true, "{v}");
        }
    };
    for from_prefs in [true, false] {
        let mut app = CadApp::new(Session::empty(), Services::default());
        app.session.echo("Existing history");
        let before = app.session.log.len();
        apply(&mut app, from_prefs);
        assert_eq!(app.session.log.len(), before + 1, "one notice for the whole chord");
        assert_eq!(app.session.log[before - 1], "Existing history");
        let notice = app.session.log[before].clone();
        assert!(notice.contains("Restore Interface") && notice.contains("ARC"), "{notice}");
        assert_eq!(app.ui.shortcuts.len(), 1);
        assert_eq!(app.ui.shortcuts.get("move").map(String::as_str), Some("Cmd+Shift+Alt+F12"));

        for _ in 0..5_000 {
            app.session.echo("Later history");
        }
        assert!(!app.session.log.contains(&notice), "the notice has aged out");
        let before = app.session.log.len();
        apply(&mut app, !from_prefs);
        assert_eq!(app.session.log.len(), before, "a retry remains quiet");

        let v = call(&mut app, &ctx, "ui.set", json!({"shortcuts": {"circle": "Cmd+Shift+F12"}}));
        assert_eq!(v["ok"], true, "{v}");
        assert_eq!(app.session.log.len(), before + 1);
        assert!(app.session.log[before].contains("CIRCLE"), "a changed binding is still reported");
    }
}
