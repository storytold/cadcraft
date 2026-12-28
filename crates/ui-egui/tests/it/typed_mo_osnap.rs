//! MO typed at the command line shows Properties, and typed OSNAP (OS, DDOSNAP) opens Drafting
//! Settings at Object Snap. F3, the status bar, calls with parameters, scripts and LISP still
//! toggle object snap.

use cadcraft_engine::Session;
use cadcraft_engine::doc::{Drawing, EntityKind, Space};
use cadcraft_engine::snap::mode;
use cadcraft_ui_egui::control::{ControlRequest, Outcome, handle};
use cadcraft_ui_egui::{CadApp, Services, cmdline, menus};
use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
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
}

/// LAYWALK ends when another window takes the place of its own, but not for `'OSNAP`: the walk
/// waits, and its window comes back however the settings are closed.
#[test]
fn the_settings_opened_during_laywalk_leave_the_walk_running() {
    let mut h = harness(800.0);
    h.state_mut().cmdline("laywalk");
    h.run_steps(3);
    assert_eq!(h.state().ui.dialog.as_deref(), Some("laywalk"));
    for how in ["x", "Esc", "Close"] {
        typed(h.state_mut(), "'osnap");
        h.run_steps(3);
        assert_eq!((h.state().ui.dialog.as_deref(), running(h.state())), (OPENED, Some("laywalk")), "{how}: open");
        match how {
            "x" => h.get_by_label("Close window").click(),
            "Esc" => h.key_press(egui::Key::Escape),
            _ => {
                let ctx = h.ctx.clone();
                menus::activate_native(h.state_mut(), &ctx, "close");
            }
        }
        h.run_steps(4);
        assert_eq!((h.state().ui.dialog.as_deref(), running(h.state())), (Some("laywalk"), Some("laywalk")), "{how}: closed");
    }
    // With its own window back, Esc ends the walk as before.
    h.key_press(egui::Key::Escape);
    h.run_steps(4);
    assert_eq!((h.state().ui.dialog.as_deref(), running(h.state())), (None, None));
}

/// Enter ends the walk while the settings are still up: Esc then cancels the next command.
#[test]
fn a_walk_ended_under_the_settings_leaves_esc_to_the_next_command() {
    let mut h = harness(800.0);
    h.state_mut().cmdline("laywalk");
    h.run_steps(3);
    typed(h.state_mut(), "'osnap");
    h.run_steps(3);
    typed(h.state_mut(), "");
    h.run_steps(3);
    assert_eq!((h.state().ui.dialog.as_deref(), running(h.state())), (OPENED, None));
    typed(h.state_mut(), "line");
    typed(h.state_mut(), "0,0");
    h.key_press(egui::Key::Escape);
    h.run_steps(4);
    assert_eq!(running(h.state()), None);
}

/// The same when another drawing is opened while the settings are up: that ends the walk.
#[test]
fn another_drawing_under_the_settings_leaves_esc_to_its_commands() {
    let mut h = harness(800.0);
    h.state_mut().cmdline("laywalk");
    h.run_steps(3);
    typed(h.state_mut(), "'osnap");
    h.run_steps(3);
    h.state_mut().session.open_drawing(Drawing::new_metric(), "Other", None);
    h.run_steps(3);
    assert_eq!((h.state().ui.dialog.as_deref(), running(h.state())), (OPENED, None));
    typed(h.state_mut(), "line");
    typed(h.state_mut(), "0,0");
    h.key_press(egui::Key::Escape);
    h.run_steps(4);
    assert_eq!(running(h.state()), None);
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
