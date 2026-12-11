//! While Tools ▸ Shortcuts records a key, the key belongs to the recorder only: Esc, Enter,
//! Backspace, a letter or Shift+Space never reach the command line, the running command, selection
//! cycling or MTEXT's editor, which all read keys earlier in the frame than the dialog.

use cadcraft_engine::{Input, Session};
use cadcraft_geom::Vec2;
use cadcraft_ui_egui::{CadApp, Services};
use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, PointerButton, Pos2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;

/// A harness on `app`, whose Circle command is given the shortcut Alt+F9 (its button's text).
fn harness(mut app: CadApp) -> Harness<'static, CadApp> {
    app.run("ui.shortcuts", json!({"set": {"circle": "Alt+F9"}})).unwrap();
    // Steps of a 60 Hz frame, so two clicks in a row make a double click.
    let mut h = Harness::builder()
        .with_context_setup(cadcraft_ui_egui::framework::install_headless)
        .with_size(egui::vec2(1400.0, 900.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(
            |ui, app: &mut CadApp| {
                app.logic(&ui.ctx().clone());
                app.ui(ui);
            },
            app,
        );
    h.run_steps(3);
    h
}

fn running(app: &CadApp) -> Option<String> {
    app.session.running.as_ref().map(|c| c.id.clone())
}

fn recording(h: &Harness<'_, CadApp>) -> bool {
    cadcraft_ui_egui::keys::recording(&h.ctx)
}

/// Open Tools ▸ Shortcuts, filter it to Circle with its own Filter field and click Circle's
/// shortcut button, which starts recording.
fn record_circle(h: &mut Harness<'static, CadApp>) {
    h.state_mut().ui.dialog = Some("shortcuts".into());
    h.run_steps(2);
    h.get_by_role_and_label(Role::TextInput, "Filter").click();
    h.run_steps(1);
    h.event(Event::Text("circle".into()));
    h.run_steps(2);
    h.get_by_label("Alt+F9").click();
    h.run_steps(2);
    assert!(recording(h), "the click starts recording");
}

/// What a key ends: the recording, and Circle keeps Alt+F9 (none of the keys tried here may be a
/// shortcut).
fn assert_recorder_took_it(h: &Harness<'_, CadApp>, what: &str) {
    assert!(!recording(h), "{what} ends the recording");
    assert_eq!(h.state().ui.shortcuts.get("circle").map(String::as_str), Some("Alt+F9"), "{what} is not a shortcut");
}

/// LINE runs with "12" typed at its prompt, and the dialog records a new key for Circle.
fn recording_during_line() -> Harness<'static, CadApp> {
    let mut app = CadApp::new(Session::new(), Services::default());
    app.start("line");
    let mut h = harness(app);
    h.event(Event::Text("12".into()));
    h.run_steps(2);
    assert_eq!(running(h.state()).as_deref(), Some("line"));
    assert_eq!(h.state().cmd.buffer, "12");
    record_circle(&mut h);
    assert_eq!(h.state().cmd.buffer, "12", "typing into the Filter field left the command line alone");
    h
}

/// Press `key` (and type `text`, as a letter key does) while recording: the recorder takes it, and
/// LINE, its prompt's typed "12" and the command log are as they were. kittest gives each event a
/// frame of its own, so the text comes a frame after the press that ended the recording.
fn key_while_recording_reaches_only_the_recorder(key: Key, text: Option<&str>) {
    let mut h = recording_during_line();
    let log = h.state().session.log.clone();
    h.event(Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE });
    if let Some(t) = text {
        h.event(Event::Text(t.into()));
    }
    h.event(Event::Key { key, physical_key: None, pressed: false, repeat: false, modifiers: Modifiers::NONE });
    h.run_steps(3);
    assert_recorder_took_it(&h, &format!("{key:?}"));
    assert_eq!(running(h.state()).as_deref(), Some("line"), "{key:?}: LINE keeps running: {:?}", h.state().session.log);
    assert_eq!(h.state().cmd.buffer, "12", "{key:?}: the command line's text is untouched");
    assert_eq!(h.state().session.log, log, "{key:?}: nothing reached the command");
    // Once the key is up, typing reaches the command line again.
    h.event(Event::Text("3".into()));
    h.run_steps(2);
    assert_eq!(h.state().cmd.buffer, "123", "{key:?}: typing after the recording reaches the command line");
}

#[test]
fn esc_while_recording_a_shortcut_keeps_the_running_command() {
    key_while_recording_reaches_only_the_recorder(Key::Escape, None);
}

#[test]
fn enter_while_recording_a_shortcut_reaches_only_the_recorder() {
    key_while_recording_reaches_only_the_recorder(Key::Enter, None);
}

#[test]
fn backspace_while_recording_a_shortcut_reaches_only_the_recorder() {
    key_while_recording_reaches_only_the_recorder(Key::Backspace, None);
}

#[test]
fn a_letter_while_recording_a_shortcut_reaches_only_the_recorder() {
    key_while_recording_reaches_only_the_recorder(Key::A, Some("a"));
}

/// Once the recording has ended, the next Esc cancels LINE as usual.
#[test]
fn esc_after_recording_cancels_the_command() {
    let mut h = recording_during_line();
    h.key_press(Key::Escape);
    h.run_steps(3);
    assert!(!recording(&h));
    assert_eq!(running(h.state()).as_deref(), Some("line"));
    h.key_press(Key::Escape);
    h.run_steps(3);
    assert_eq!(running(h.state()), None);
}

/// Two lines overlapping from x = 0 to 10 (SELECTIONCYCLING 2), zoomed to fit, with the dialog
/// recording a new key for Circle and the pointer over the overlap, away from the dialog.
fn recording_over_overlapping_lines() -> (Harness<'static, CadApp>, Pos2) {
    let mut session = Session::new();
    session.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).unwrap();
    session.execute("line", &json!({ "points": [[0, 0], [20, 0]] })).unwrap();
    session.execute("setvar", &json!({ "name": "SELECTIONCYCLING", "value": 2 })).unwrap();
    session.set_selection(Vec::new());
    let mut app = CadApp::new(session, Services::default());
    app.canvas.zoom_pending = true;
    let mut h = harness(app);
    record_circle(&mut h);
    let at = h.state().canvas.xf.unwrap().to_screen(Vec2::new(8.0, 0.0));
    h.event(Event::PointerMoved(at));
    h.run_steps(2);
    (h, at)
}

/// A click in the drawing while recording can open selection cycling's list. The Esc that ends
/// the recording leaves the list open; the next Esc closes it.
#[test]
fn esc_while_recording_leaves_the_selection_cycling_list_open() {
    let (mut h, at) = recording_over_overlapping_lines();
    h.event(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.event(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(2);
    assert!(recording(&h), "a click in the drawing doesn't end the recording");
    assert!(!h.state().canvas.cycle_rows().is_empty(), "the click lists the overlapping lines");
    h.key_press(Key::Escape);
    h.run_steps(3);
    assert_recorder_took_it(&h, "Esc");
    assert!(!h.state().canvas.cycle_rows().is_empty(), "and leaves the list open");
    h.key_press(Key::Escape);
    h.run_steps(3);
    assert!(h.state().canvas.cycle_rows().is_empty(), "the next Esc closes it");
}

/// Shift+Space over overlapping objects while recording reaches the recorder (which refuses it)
/// instead of stepping the highlight to the line underneath.
#[test]
fn shift_space_while_recording_reaches_only_the_recorder() {
    let (mut h, _) = recording_over_overlapping_lines();
    let top = h.state().canvas.hover;
    assert!(top.is_some(), "the pointer is over the lines");
    h.key_press_modifiers(Modifiers::SHIFT, Key::Space);
    h.run_steps(3);
    assert_recorder_took_it(&h, "Shift+Space");
    assert_eq!(h.state().canvas.hover, top, "the highlight stays on the line on top");
}

/// MTEXT's editor open on an existing MTEXT (double-clicked, TEXTEDIT) while recording: neither
/// Esc nor Ctrl+Enter, the editor's cancel and finish keys, reach it.
#[test]
fn esc_and_ctrl_enter_while_recording_leave_the_mtext_editor_open() {
    for (modifiers, key) in [(Modifiers::NONE, Key::Escape), (Modifiers::COMMAND, Key::Enter)] {
        let mut app = CadApp::new(Session::new(), Services::default());
        app.run("mtext", json!({ "at": [0, 5], "text": "hello", "height": 1 })).unwrap();
        let mut h = harness(app);
        h.state_mut().session.execute("view.set", &json!({ "center": [2, 4], "height": 20 })).unwrap();
        h.state_mut().canvas.zoom_pending = false;
        h.run_steps(3);
        let pos = h.state().canvas.xf.unwrap().to_screen(Vec2::new(0.5, 4.5));
        h.event(Event::PointerMoved(pos));
        h.run_steps(2);
        for _ in 0..2 {
            for pressed in [true, false] {
                h.event(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
                h.run_steps(1);
            }
        }
        h.run_steps(3);
        assert!(h.state().session.editing_mtext().is_some(), "the double click opens the editor");
        record_circle(&mut h);
        h.key_press_modifiers(modifiers, key);
        h.run_steps(3);
        assert_recorder_took_it(&h, &format!("{key:?}"));
        assert_eq!(running(h.state()).as_deref(), Some("textedit"), "{key:?}: the editor's command keeps running");
        assert_eq!(h.state().session.editing_mtext().map(|t| t.contents).as_deref(), Some("hello"), "{key:?}: the editor stays open");
    }
}

/// INSERT's attribute dialog (ATTDIA 1) up while recording: the recorder's Esc doesn't cancel it.
#[test]
fn esc_while_recording_leaves_the_attribute_dialog_open() {
    let mut app = CadApp::new(Session::new(), Services::default());
    app.run("setvar", json!({ "name": "ATTDIA", "value": 1 })).unwrap();
    let a = app.run("attdef", json!({ "tag": "A", "prompt": "Room", "default": "101", "at": [0, 2] })).unwrap();
    app.run("block", json!({ "name": "T", "base": [0, 0], "handles": [a["handle"]], "keep": "delete" })).unwrap();
    app.start("insert");
    app.cmdline("T");
    for i in [Input::Point(Vec2::new(50.0, 0.0)), Input::Enter, Input::Enter, Input::Enter] {
        app.session.input(i).unwrap();
    }
    let mut h = harness(app);
    assert!(h.state().session.attribute_entry().is_some(), "INSERT asks for its attribute in the dialog");
    record_circle(&mut h);
    h.key_press(Key::Escape);
    h.run_steps(3);
    assert_recorder_took_it(&h, "Esc");
    assert_eq!(running(h.state()).as_deref(), Some("insert"), "INSERT keeps running");
    assert!(h.state().session.attribute_entry().is_some(), "and its dialog stays");
}

/// A TEXT double-clicked while recording opens the in-place editor; the recorder's Esc leaves it
/// open.
#[test]
fn esc_while_recording_leaves_the_in_place_text_editor_open() {
    let mut app = CadApp::new(Session::new(), Services::default());
    app.run("text", json!({ "at": [0, 0], "text": "HELLO", "height": 2.5 })).unwrap();
    app.session.execute("view.set", &json!({ "center": [10, 0], "height": 40 })).unwrap();
    app.canvas.zoom_pending = false;
    let mut h = harness(app);
    record_circle(&mut h);
    // Far enough from the click on the dialog not to count as its second or third.
    h.run_steps(40);
    let pos = h.state().canvas.xf.unwrap().to_screen(Vec2::new(4.0, 1.2));
    h.event(Event::PointerMoved(pos));
    h.run_steps(2);
    for _ in 0..2 {
        for pressed in [true, false] {
            h.event(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
            h.run_steps(1);
        }
    }
    h.run_steps(3);
    assert!(recording(&h), "the double click doesn't end the recording");
    assert!(h.state().session.text_editor().is_some(), "the double click opens the in-place editor");
    h.key_press(Key::Escape);
    h.run_steps(3);
    assert_recorder_took_it(&h, "Esc");
    assert!(h.state().session.text_editor().is_some(), "the editor stays open");
}
