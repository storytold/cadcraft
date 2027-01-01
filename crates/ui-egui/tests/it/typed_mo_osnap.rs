//! MO typed at the command line shows Properties, and typed OSNAP (OS, DDOSNAP) opens Drafting
//! Settings at Object Snap. F3, the status bar, calls with parameters, scripts and LISP still
//! toggle object snap.

use cadcraft_engine::Session;
use cadcraft_engine::doc::{Drawing, EntityKind, Space};
use cadcraft_engine::snap::mode;
use cadcraft_ui_egui::control::{ControlRequest, Outcome, handle};
use cadcraft_ui_egui::{CadApp, Services, cmdline};
use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

const OPENED: Option<&str> = Some("dsettings:osnap");

fn app() -> CadApp {
    let mut session = Session::empty();
    session.open_drawing(Drawing::new_metric(), "Typed names", None);
    CadApp::new(session, Services::default())
}

/// Type `text` and press Enter.
fn typed(app: &mut CadApp, text: &str) {
    app.cmd.buffer = text.to_string();
    cmdline::submit(app);
}

fn control(app: &mut CadApp, method: &str, params: serde_json::Value) {
    let (req, _reply) = ControlRequest::new(method, params);
    match handle(app, &egui::Context::default(), &req) {
        Outcome::Done(v) => assert_eq!(v["ok"], true, "{method}: {v}"),
        Outcome::Screenshot { .. } => panic!("{method} asked for a screenshot"),
    }
}

fn snap_on(app: &CadApp) -> bool {
    app.session.settings.osmode & mode::OFF == 0
}

fn running(app: &CadApp) -> Option<&str> {
    app.session.running.as_ref().map(|r| r.id.as_str())
}

fn lines(app: &CadApp) -> usize {
    let st = app.session.state().unwrap();
    st.doc.space(&Space::Model).unwrap().iter().filter(|e| matches!(e.kind, EntityKind::Line(_))).count()
}

#[test]
fn mo_shows_the_properties_palette() {
    for name in ["mo", "MO"] {
        let mut app = app();
        app.ui.show_palettes = false;
        typed(&mut app, name);
        assert_eq!(running(&app), None, "{name}");
        assert!(app.ui.show_palettes, "{name}");
    }
}

#[test]
fn typed_osnap_opens_drafting_settings_and_leaves_object_snap_alone() {
    for name in ["osnap", "OSNAP", "os", "ddosnap", "'osnap", "_.OSNAP", "osnap "] {
        let mut app = app();
        typed(&mut app, name);
        assert_eq!((app.ui.dialog.as_deref(), snap_on(&app)), (OPENED, true), "{name}");
        assert_eq!(running(&app), None, "{name}");
    }
}

/// The dash form is the engine's, as before: no window, and object snap switches.
#[test]
fn typed_dash_osnap_switches_object_snap_and_opens_no_window() {
    for name in ["-osnap", "-OSNAP", "-os", "-ddosnap", "_-osnap"] {
        let mut app = app();
        typed(&mut app, name);
        assert_eq!((app.ui.dialog.as_deref(), snap_on(&app)), (None, false), "{name}");
    }
    let mut app = app();
    for line in ["line", "0,0"] {
        typed(&mut app, line);
    }
    typed(&mut app, "'-os");
    assert_eq!((app.ui.dialog.as_deref(), snap_on(&app)), (None, false));
    assert_eq!(running(&app), Some("line"));
}

/// OSNAP then DSETTINGS before a frame runs: the plain window takes no scroll or announcement.
#[test]
fn plain_dsettings_queued_after_osnap_keeps_no_pending_scroll() {
    let mut h = harness(420.0);
    typed(h.state_mut(), "osnap");
    typed(h.state_mut(), "dsettings");
    h.run_steps(30);
    assert_eq!(h.state().ui.dialog.as_deref(), Some("dsettings"));
    assert!(h.query_by_label("Showing Object Snap settings").is_none());
    assert!(osnap_checkbox_top(&h) > 420.0, "the plain window stays at its top");
}

#[test]
fn typed_osnap_during_a_command_keeps_it_waiting_with_its_points() {
    for name in ["'osnap", "'OS", "'ddosnap", "'_osnap"] {
        let mut app = app();
        for line in ["line", "0,0", "5,0"] {
            typed(&mut app, line);
        }
        typed(&mut app, name);
        assert_eq!((app.ui.dialog.as_deref(), snap_on(&app)), (OPENED, true), "{name}");
        assert_eq!(running(&app), Some("line"), "{name}");
        typed(&mut app, "5,5");
        typed(&mut app, "");
        assert_eq!((running(&app), lines(&app)), (None, 2), "{name}");
    }
}

#[test]
fn typed_osnap_keeps_the_objects_a_command_has_selected() {
    let mut app = app();
    for line in ["line 0,0 5,0", "", "move", "all", "", "0,0"] {
        app.cmdline(line);
    }
    typed(&mut app, "'osnap");
    assert_eq!(app.ui.dialog.as_deref(), OPENED);
    assert_eq!(running(&app), Some("move"));
    typed(&mut app, "0,7");
    assert_eq!(running(&app), None);
    let st = app.session.state().unwrap();
    let moved = st.doc.space(&Space::Model).unwrap().iter().any(|e| matches!(&e.kind, EntityKind::Line(l) if (l.a.y - 7.0).abs() < 1e-9));
    assert!(moved, "the line selected before 'OSNAP was moved");
}

#[test]
fn calls_scripts_and_lisp_still_switch_object_snap() {
    let mut app = app();
    app.run("osnap", json!({})).unwrap();
    assert!(!snap_on(&app), "control call without parameters");
    app.run("osnap", json!({ "on": true })).unwrap();
    assert!(snap_on(&app));
    app.cmdline(r#"osnap {"on": false}"#);
    assert!(!snap_on(&app), "typed with parameters");
    app.cmdline(r#"(command "_.OSNAP")"#);
    assert!(snap_on(&app), "LISP");
    app.session.script("OSNAP\n").unwrap();
    assert!(!snap_on(&app), "script");
    assert_eq!(app.ui.dialog, None);
}

#[test]
fn a_lisp_command_of_the_same_name_beats_the_alias() {
    let mut app = app();
    app.session.cmdline("(defun c:os () (princ))").unwrap();
    typed(&mut app, "os");
    assert_eq!((app.ui.dialog.as_deref(), snap_on(&app)), (None, true));
}

/// The control channel types a `cmdline.input` line like a user; `engine.execute` is a call.
#[test]
fn over_the_control_channel_only_a_typed_line_opens_the_window() {
    let mut app = app();
    control(&mut app, "engine.execute", json!({ "command": "osnap" }));
    assert_eq!((app.ui.dialog.as_deref(), snap_on(&app)), (None, false));
    control(&mut app, "cmdline.input", json!({ "text": "osnap" }));
    assert_eq!((app.ui.dialog.as_deref(), snap_on(&app)), (OPENED, false));
}

#[test]
fn closing_the_settings_opened_over_the_array_window_brings_it_back() {
    let mut h = harness(800.0);
    for line in ["line 0,0 5,0", "", "arrayrect", "all", ""] {
        h.state_mut().cmdline(line);
    }
    h.run_steps(3);
    assert_eq!(h.state().ui.dialog.as_deref(), Some("array"));
    typed(h.state_mut(), "'osnap");
    h.run_steps(3);
    assert_eq!(h.state().ui.dialog.as_deref(), OPENED);
    h.get_by_label("Close window").click();
    h.run_steps(3);
    assert_eq!(h.state().ui.dialog.as_deref(), Some("array"));
    assert_eq!(running(h.state()), Some("arrayrect"));
    // Esc is the command line's here: it ends the array and leaves the settings open.
    typed(h.state_mut(), "'osnap");
    h.run_steps(3);
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert_eq!((h.state().ui.dialog.as_deref(), running(h.state())), (OPENED, None));
}

/// An Array window that was closed before OSNAP stays closed when the settings close.
#[test]
fn closing_the_settings_does_not_reopen_an_array_window_closed_earlier() {
    let mut h = harness(800.0);
    for line in ["line 0,0 5,0", "", "arrayrect", "all", ""] {
        h.state_mut().cmdline(line);
    }
    h.run_steps(3);
    assert_eq!(h.state().ui.dialog.as_deref(), Some("array"));
    h.state_mut().run("ui.dialog.close", json!({})).unwrap();
    h.run_steps(3);
    assert_eq!(h.state().ui.dialog, None);
    typed(h.state_mut(), "'osnap");
    h.run_steps(3);
    assert_eq!(h.state().ui.dialog.as_deref(), OPENED);
    h.get_by_label("Close window").click();
    h.run_steps(3);
    assert_eq!(h.state().ui.dialog, None);
    assert_eq!(running(h.state()), Some("arrayrect"));
}

/// LAYWALK ends when another window takes the place of its own, so during a walk OSNAP stays on
/// the command line: it switches object snap and the walk goes on.
#[test]
fn osnap_during_laywalk_leaves_the_walk_and_its_window() {
    let mut h = harness(800.0);
    h.state_mut().cmdline("laywalk");
    h.run_steps(3);
    typed(h.state_mut(), "'osnap");
    h.run_steps(3);
    let app = h.state();
    assert_eq!((app.ui.dialog.as_deref(), running(app), snap_on(app)), (Some("laywalk"), Some("laywalk"), false));
}

/// Picking OSNAP from the AutoComplete list is typing it.
#[test]
fn osnap_picked_from_autocomplete_opens_the_settings() {
    for by_click in [false, true] {
        let mut h = harness(800.0);
        h.event(egui::Event::Text("os".into()));
        h.run_steps(3);
        if by_click {
            h.get_by_label_contains("OSNAP").click();
        } else {
            // Shift+arrows move through the list and select its row.
            h.key_press_modifiers(egui::Modifiers::SHIFT, egui::Key::ArrowDown);
            h.run_steps(3);
            h.key_press_modifiers(egui::Modifiers::SHIFT, egui::Key::ArrowUp);
            h.run_steps(3);
            h.key_press(egui::Key::Enter);
        }
        h.run_steps(4);
        assert_eq!((h.state().ui.dialog.as_deref(), snap_on(h.state())), (OPENED, true), "click: {by_click}");
        if !by_click {
            // Enter took the row's command, not the two letters typed.
            assert_eq!(h.state().cmd.history.last().map(|l| l.to_ascii_lowercase()).as_deref(), Some("osnap"));
        }
    }
}

/// The whole window, `height` points high.
fn harness(height: f32) -> Harness<'static, CadApp> {
    let mut h = Harness::builder().with_context_setup(cadcraft_ui_egui::framework::install_headless).with_size(vec2(1600.0, height)).build_ui_state(
        |ui, app: &mut CadApp| {
            app.logic(ui.ctx());
            app.ui(ui);
        },
        app(),
    );
    h.run_steps(3);
    h
}

#[test]
fn f3_and_the_status_bar_button_still_toggle() {
    let mut h = harness(800.0);
    h.key_press(egui::Key::F3);
    h.run_steps(3);
    assert_eq!((snap_on(h.state()), h.state().ui.dialog.as_deref()), (false, None), "F3");
    h.get_by_role_and_label(Role::Button, "Object Snap (F3)").click();
    h.run_steps(3);
    assert_eq!((snap_on(h.state()), h.state().ui.dialog.as_deref()), (true, None), "status bar");
}

/// The top of the Object Snap checkbox in the open Drafting Settings window.
fn osnap_checkbox_top(h: &Harness<'_, CadApp>) -> f32 {
    h.get_by_label("Object Snap On (F3)").rect().top()
}

/// The Edit Text field that holds `text`.
fn text_field<'a>(h: &'a Harness<'_, CadApp>, text: &'a str) -> egui_kittest::Node<'a> {
    h.get_all_by_value(text).find(|n| n.accesskit_node().role() == Role::TextInput).expect("the Edit Text field")
}

/// The Edit Text window drops its draft when another window takes its place, so typed OSNAP waits
/// until the edit is finished: the window and what was typed in it stay.
#[test]
fn typed_osnap_keeps_an_unfinished_text_edit() {
    let mut h = harness(800.0);
    h.state_mut().run("text", json!({ "at": [0, 0], "text": "hi" })).unwrap();
    let hex = h.state().session.doc().unwrap().model.handles()[0].hex();
    let window = format!("textedit:{hex}");
    h.state_mut().ui.dialog = Some(window.clone());
    h.run_steps(3);
    text_field(&h, "hi").click();
    h.run_steps(2);
    text_field(&h, "hi").type_text(" more");
    h.run_steps(3);
    text_field(&h, "hi more");
    for line in ["osnap", "'osnap"] {
        typed(h.state_mut(), line);
        // Several passes: a window that missed one would reload the drawing's text.
        h.run_steps(5);
        assert_eq!(h.state().ui.dialog.as_deref(), Some(window.as_str()), "{line}");
        text_field(&h, "hi more");
        assert!(snap_on(h.state()), "{line}");
    }
    // Once the edit is done the window opens.
    h.get_by_label("Cancel").click();
    h.run_steps(3);
    typed(h.state_mut(), "osnap");
    assert_eq!(h.state().ui.dialog.as_deref(), OPENED);
}

/// A window the title bar collapsed shows no body, so the request expands it, then scrolls it, and
/// says where it went without taking the keyboard from the drawing.
#[test]
fn typed_osnap_expands_a_collapsed_window_and_announces_the_section() {
    let height = 420.0;
    let mut h = harness(height);
    typed(h.state_mut(), "dsettings");
    h.run_steps(10);
    let id = egui::Id::unique("Drafting Settings").with("collapsing");
    let mut state = egui::collapsing_header::CollapsingState::load_with_default_open(&h.ctx, id, true);
    state.set_open(false);
    state.store(&h.ctx);
    h.run_steps(10);
    assert!(h.query_by_label("Object Snap On (F3)").is_none(), "the body is hidden while collapsed");
    let focus = h.ctx.memory(|m| m.focused());
    typed(h.state_mut(), "osnap");
    h.run_steps(30);
    assert!((0.0..height).contains(&osnap_checkbox_top(&h)), "{}", osnap_checkbox_top(&h));
    let said = h.get_by_label("Showing Object Snap settings");
    assert_eq!(said.accesskit_node().live(), egui::accesskit::Live::Polite);
    assert_eq!(h.ctx.memory(|m| m.focused()), focus, "the keyboard stays where it was");
    // DSETTINGS as before: no announcement.
    typed(h.state_mut(), "dsettings");
    h.run_steps(5);
    assert!(h.query_by_label("Showing Object Snap settings").is_none());
}

#[test]
fn typed_osnap_scrolls_a_short_window_to_object_snap() {
    let height = 420.0;
    let mut plain = harness(height);
    typed(plain.state_mut(), "dsettings");
    plain.run_steps(30);
    assert!(osnap_checkbox_top(&plain) > height, "Object Snap starts below the window: the test needs a shorter one");
    // With the window already open and at its top, typing OSNAP scrolls it.
    typed(plain.state_mut(), "osnap");
    plain.run_steps(30);
    assert!((0.0..height).contains(&osnap_checkbox_top(&plain)), "{}", osnap_checkbox_top(&plain));

    let mut fresh = harness(height);
    typed(fresh.state_mut(), "os");
    fresh.run_steps(30);
    assert!((0.0..height).contains(&osnap_checkbox_top(&fresh)), "{}", osnap_checkbox_top(&fresh));
}
