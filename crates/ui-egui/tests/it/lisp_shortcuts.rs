//! Keyboard shortcuts for commands the drawing's LISP defines (#5131): they run the routine with the
//! selection kept, stay with the preferences when no drawing defines the command, and never run a
//! built-in command of the same name instead.

use cadcraft_engine::Session;
use cadcraft_engine::doc::EntityKind;
use cadcraft_engine::lisp::value::Value;
use cadcraft_ui_egui::menus::Entry;
use cadcraft_ui_egui::{CadApp, Services, context_menu};
use egui::accesskit::Role;
use egui::{Event, Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;

fn new_app() -> CadApp {
    CadApp::new(Session::new(), Services::default())
}

fn harness(app: CadApp) -> Harness<'static, CadApp> {
    let mut h =
        Harness::builder().with_context_setup(cadcraft_ui_egui::framework::install_headless).with_size(egui::vec2(1400.0, 900.0)).build_ui_state(
            |ui, app: &mut CadApp| {
                app.logic(&ui.ctx().clone());
                app.ui(ui);
            },
            app,
        );
    h.run_steps(3);
    h
}

fn press(h: &mut Harness<'static, CadApp>, key: Key) {
    for pressed in [true, false] {
        h.event(Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE });
        h.run_steps(2);
    }
}

fn define(app: &mut CadApp, src: &str) {
    app.session.cmdline(src).unwrap();
}

fn circles(app: &CadApp) -> usize {
    app.session.doc().unwrap().model.iter().filter(|e| matches!(e.kind, EntityKind::Circle(_))).count()
}

fn running(app: &CadApp) -> Option<&str> {
    app.session.running.as_ref().map(|c| c.id.as_str())
}

#[test]
fn a_key_taken_from_cadcraft_runs_the_routine_on_the_selection() {
    let mut app = new_app();
    app.run("line", json!({"points": [[0, 0], [10, 0]]})).unwrap();
    app.run("selectall", json!({})).unwrap();
    define(&mut app, "(defun c:grab () (setq n (sslength (ssget \"_I\"))) (princ))");
    let v = app.run("ui.shortcuts", json!({"set": {"C:GRAB": "F1"}})).unwrap();
    assert_eq!(v["replaced"], json!(["ui.dialog.commands"]), "the caller is told F1 had a command");
    let mut h = harness(app);
    press(&mut h, Key::F1);
    let app = h.state();
    assert!(matches!(app.session.lisp_var("n"), Value::Int(1)), "the routine sees the selected line: {:?}", app.session.log);
    assert_eq!(app.ui.dialog, None, "F1 no longer opens the command list");
}

#[test]
fn the_routine_runs_even_when_a_built_in_command_has_its_name() {
    let mut app = new_app();
    define(&mut app, "(defun c:line () (command \"_.CIRCLE\" '(0 0) 5) (princ))");
    app.run("ui.shortcuts", json!({"set": {"c:line": "F4"}})).unwrap();
    let mut h = harness(app);
    // A command that waits is cancelled, as any other command's shortcut does.
    h.state_mut().start("pline");
    press(&mut h, Key::F4);
    assert_eq!((circles(h.state()), running(h.state())), (1, None));
    // Enter repeats the routine, not LINE.
    press(&mut h, Key::Enter);
    assert_eq!((circles(h.state()), running(h.state())), (2, None));
    // So does the shortcut menu's Repeat.
    let repeat = context_menu::entries(h.state()).into_iter().flatten().find_map(|e| match e {
        Entry::Item { label, id, .. } if label == "Repeat LINE" => Some(id),
        _ => None,
    });
    context_menu::choose(h.state_mut(), &repeat.expect("a Repeat row"));
    assert_eq!((circles(h.state()), running(h.state())), (3, None));
    // LINE itself is still LINE, and then the one Enter repeats, also with the routine gone.
    let app = h.state_mut();
    app.start("line");
    app.session.cancel();
    define(app, "(setq c:line nil)");
    press(&mut h, Key::Enter);
    assert_eq!((circles(h.state()), running(h.state())), (3, Some("line")));
}

#[test]
fn a_cancelled_routine_that_switches_drawings_stops_the_key() {
    let mut app = new_app();
    app.session.execute("new", &json!({})).unwrap();
    let other = app.session.active;
    define(&mut app, "(defun c:dot () (command \"_.CIRCLE\" '(0 0) 5) (princ))");
    app.session.execute("document.next", &json!({})).unwrap();
    assert_ne!(app.session.active, other);
    define(&mut app, "(defun c:dot () (command \"_.CIRCLE\" '(0 0) 5) (princ))");
    define(&mut app, "(defun *error* (m) (command \"_.DOCUMENT.NEXT\"))");
    define(&mut app, "(defun c:ask () (getpoint \"Where: \") (princ))");
    app.run("ui.shortcuts", json!({"set": {"c:ask": "F4", "c:dot": "F6"}})).unwrap();
    let mut h = harness(app);
    press(&mut h, Key::F4);
    assert!(h.state().session.lisp_running());
    h.state_mut().cmd.buffer = "10,2".into();
    press(&mut h, Key::F6);
    assert_eq!(h.state().cmd.buffer, "10,2", "no command started, so what was typed stays");
    assert_eq!(h.state().session.active, other, "the handler switched drawings");
    assert_eq!(circles(h.state()), 0, "the other drawing's routine does not run");
}

#[test]
fn a_shortcut_waits_for_a_drawing_that_defines_its_command() {
    let mut saved = new_app();
    saved.run("ui.shortcuts", json!({"set": {"c:line": "F4"}})).unwrap();
    // The preferences load before any LISP does.
    let mut app = new_app();
    app.load_prefs(&saved.prefs_json());
    let mut h = harness(app);
    h.state_mut().start("pline");
    h.state_mut().cmd.buffer = "10,2".into();
    press(&mut h, Key::F4);
    assert_eq!(h.state().cmd.buffer, "10,2", "what was typed stays");
    assert_eq!(running(h.state()), Some("pline"), "neither LINE nor a cancel");
    assert!(h.state().session.log.iter().any(|l| l.contains("LINE is not defined in this drawing")), "{:?}", h.state().session.log);
    h.state_mut().cmd.buffer.clear();
    h.state_mut().session.cancel();
    define(h.state_mut(), "(defun c:line () (command \"_.CIRCLE\" '(0 0) 5) (princ))");
    press(&mut h, Key::F4);
    assert_eq!(circles(h.state()), 1);
}

#[test]
fn a_key_starts_a_routine_over_one_that_waits() {
    let mut app = new_app();
    define(&mut app, "(defun c:ask () (getpoint \"Where: \") (princ))");
    define(&mut app, "(defun c:dot () (command \"_.CIRCLE\" '(0 0) 5) (princ))");
    app.run("ui.shortcuts", json!({"set": {"c:ask": "F4", "c:dot": "F6"}})).unwrap();
    let mut h = harness(app);
    press(&mut h, Key::F4);
    assert!(h.state().session.lisp_running(), "the routine waits for its point");
    press(&mut h, Key::F6);
    assert_eq!((circles(h.state()), h.state().session.lisp_running()), (1, false));
}

#[test]
fn the_dialog_records_a_key_for_a_lisp_command() {
    let mut app = new_app();
    define(&mut app, "(defun c:grab () (princ))");
    app.run("ui.shortcuts", json!({"set": {"c:grab": "Alt+F9"}})).unwrap();
    app.ui.dialog = Some("shortcuts".into());
    let mut h = harness(app);
    h.get_by_role_and_label(Role::TextInput, "Filter").click();
    h.run_steps(1);
    h.event(Event::Text("grab".into()));
    h.run_steps(2);
    assert!(h.query_by_label("GRAB").is_some() && h.query_by_label("LISP command").is_some());
    h.get_by_label("Alt+F9").click();
    h.run_steps(2);
    press(&mut h, Key::F4);
    assert_eq!(h.state().ui.shortcuts.get("c:grab").map(String::as_str), Some("F4"));
    // Cleared, it leaves nothing behind: there is no built-in shortcut to switch off.
    h.get_by_role_and_label(Role::Button, "Clear").click();
    h.run_steps(2);
    assert!(h.state().ui.shortcuts.is_empty(), "{:?}", h.state().ui.shortcuts);
}
