//! Dragging an existing selection uses MOVE, with a preview and a single undo step.
use cadcraft_engine::{Session, doc::EntityKind, geom::Vec2};
use cadcraft_ui_egui::{CadApp, Services};
use egui::{Event, Key, Modifiers, PointerButton, Pos2, vec2};
use egui_kittest::Harness;
use serde_json::json;

fn harness() -> Harness<'static, CadApp> {
    let mut app = CadApp::new(Session::default(), Services::default());
    app.run("line", json!({"points":[[0,0],[100,0]]})).unwrap();
    app.run("view.set", json!({"center":[50,20],"height":180})).unwrap();
    // Main's clickable UCS icon at (0, 0) otherwise covers the endpoint grip tested below.
    app.run("ucsicon", json!({"origin":false})).unwrap();
    app.session.settings.osmode = 0;
    app.session.settings.snapmode = false;
    app.session.settings.orthomode = false;
    app.canvas.zoom_pending = false;
    // Main's UI now runs inside the shared framework, just like the current integration harnesses.
    let builder = Harness::builder().with_context_setup(cadcraft_ui_egui::framework::install_headless).with_size(vec2(1280.0, 800.0));
    let builder = if std::env::var_os("CADCRAFT_DRAG_SHOTS").is_some() { builder.wgpu() } else { builder };
    let mut h = builder.build_ui_state(
        |ui, app: &mut CadApp| {
            app.logic(ui.ctx());
            app.ui(ui);
        },
        app,
    );
    h.run_steps(5);
    let handles = h.state().session.doc().unwrap().model.iter().map(|e| e.handle).collect();
    h.state_mut().session.set_selection(handles);
    h.run_steps(2);
    h
}

fn at(h: &Harness<'_, CadApp>, x: f64, y: f64) -> Pos2 {
    h.state().canvas.xf.unwrap().to_screen(Vec2::new(x, y))
}

fn button(h: &mut Harness<'_, CadApp>, pos: Pos2, pressed: bool) {
    h.event(Event::PointerMoved(pos));
    h.run_steps(2);
    h.event(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
    h.run_steps(2);
}

fn move_to(h: &mut Harness<'_, CadApp>, pos: Pos2) {
    h.event(Event::PointerMoved(pos));
    h.run_steps(2);
}

fn line_start(h: &Harness<'_, CadApp>) -> Vec2 {
    match &h.state().session.doc().unwrap().model.iter().next().unwrap().kind {
        EntityKind::Line(l) => l.a.xy(),
        _ => panic!("expected line"),
    }
}

#[test]
fn drag_previews_then_moves_and_undo_redo_are_single_steps() {
    let mut h = harness();
    let before = h.state().session.doc().unwrap().clone();
    let selection = h.state().session.selection();
    let from = at(&h, 25.0, 0.0);
    let to = at(&h, 45.0, 10.0);
    button(&mut h, from, true);
    move_to(&mut h, to);
    assert_eq!(h.state().session.running.as_ref().unwrap().id, "move");
    assert_eq!(h.state().session.doc().unwrap(), &before, "preview does not edit geometry");
    assert!(h.state().session.pending_window.is_none());
    if let Some(path) = std::env::var_os("CADCRAFT_DRAG_SHOTS") {
        h.render().unwrap().save(std::path::PathBuf::from(path).join("drag-preview.png")).unwrap();
    }
    button(&mut h, to, false);
    assert!(h.state().session.running.is_none());
    assert!((line_start(&h) - Vec2::new(20.0, 10.0)).len() < 1e-4);
    assert_eq!(h.state().session.selection(), selection);
    if let Some(path) = std::env::var_os("CADCRAFT_DRAG_SHOTS") {
        h.render().unwrap().save(std::path::PathBuf::from(path).join("drag-result.png")).unwrap();
    }
    h.state_mut().session.undo().unwrap();
    assert_eq!(h.state().session.doc().unwrap(), &before);
    h.state_mut().session.redo().unwrap();
    assert!((line_start(&h) - Vec2::new(20.0, 10.0)).len() < 1e-4);
}

#[test]
fn click_without_drag_does_not_move_or_start_command() {
    let mut h = harness();
    let before = h.state().session.doc().unwrap().clone();
    let from = at(&h, 25.0, 0.0);
    button(&mut h, from, true);
    button(&mut h, from, false);
    assert!(h.state().session.running.is_none());
    assert_eq!(h.state().session.doc().unwrap(), &before);
}

#[test]
fn escape_cancels_and_release_does_not_commit_or_open_window() {
    let mut h = harness();
    let selection = h.state().session.selection();
    let before = h.state().session.doc().unwrap().clone();
    let from = at(&h, 25.0, 0.0);
    let to = at(&h, 45.0, 10.0);
    button(&mut h, from, true);
    move_to(&mut h, to);
    h.event(Event::Key { key: Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE });
    h.run_steps(2);
    assert_eq!(h.state().session.selection(), selection, "one Escape cancels MOVE, not the selection");
    move_to(&mut h, to + vec2(30.0, 30.0));
    button(&mut h, to, false);
    assert!(h.state().session.running.is_none());
    assert!(h.state().session.pending_window.is_none());
    assert_eq!(h.state().session.doc().unwrap(), &before);
    assert_eq!(h.state().session.selection(), selection, "the cancelled release must not deselect");
}

#[test]
fn clicking_with_pickadd_off_replaces_selection_without_moving() {
    let mut h = harness();
    let line = h.state().session.selection();
    h.state_mut().run("circle", json!({"center":[60,40],"radius":10})).unwrap();
    let handles = h.state().session.doc().unwrap().model.iter().map(|e| e.handle).collect();
    h.state_mut().session.set_selection(handles);
    h.state_mut().session.settings.pickadd = false;
    h.run_steps(2);
    assert_eq!(h.state().session.selection().len(), 2);
    let before = h.state().session.doc().unwrap().clone();
    let from = at(&h, 25.0, 0.0);
    button(&mut h, from, true);
    button(&mut h, from, false);
    assert_eq!(h.state().session.selection(), line, "a plain click replaces the selection, unlike a drag");
    assert!(h.state().session.running.is_none());
    assert!(h.state().session.pending_window.is_none());
    assert_eq!(h.state().session.doc().unwrap(), &before);
}

#[test]
fn empty_space_drag_keeps_window_selection() {
    let mut h = harness();
    h.state_mut().session.set_selection(Vec::new());
    let before = h.state().session.doc().unwrap().clone();
    let from = at(&h, -10.0, 20.0);
    let to = at(&h, 110.0, -20.0);
    button(&mut h, from, true);
    move_to(&mut h, to);
    button(&mut h, to, false);
    assert_eq!(h.state().session.selection().len(), 1);
    assert!(h.state().session.running.is_none());
    assert_eq!(h.state().session.doc().unwrap(), &before);
}

#[test]
fn dragging_with_pickadd_off_preserves_and_moves_whole_selection() {
    let mut h = harness();
    h.state_mut().run("circle", json!({"center":[60,40],"radius":10})).unwrap();
    let handles = h.state().session.doc().unwrap().model.iter().map(|e| e.handle).collect();
    h.state_mut().session.set_selection(handles);
    h.state_mut().session.settings.pickadd = false;
    h.run_steps(2);
    let from = at(&h, 25.0, 0.0);
    let to = at(&h, 45.0, 10.0);
    button(&mut h, from, true);
    move_to(&mut h, to);
    button(&mut h, to, false);
    assert_eq!(h.state().session.selection().len(), 2);
    for e in h.state().session.doc().unwrap().model.iter() {
        if let EntityKind::Circle(c) = &e.kind {
            assert!((c.center.xy() - Vec2::new(80.0, 50.0)).len() < 1e-4);
        }
    }
}

#[test]
fn grips_keep_their_editing_command() {
    let mut h = harness();
    let from = at(&h, 0.0, 0.0);
    let to = at(&h, 20.0, 10.0);
    button(&mut h, from, true);
    h.event(Event::PointerButton { pos: from, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(1);
    assert!(h.state().session.running.is_some(), "grip click: {:?}", h.state().session.log);
    move_to(&mut h, to);
    assert_eq!(h.state().session.running.as_ref().unwrap().id, "grip");
    assert_eq!(line_start(&h), Vec2::ZERO);
}

#[test]
fn locked_layer_geometry_does_not_move() {
    let mut h = harness();
    h.state_mut().run("layer.set", json!({"name":"0","locked":true})).unwrap();
    let before = h.state().session.doc().unwrap().clone();
    let from = at(&h, 25.0, 0.0);
    let to = at(&h, 45.0, 10.0);
    button(&mut h, from, true);
    move_to(&mut h, to);
    button(&mut h, to, false);
    assert!(h.state().session.running.is_none());
    assert_eq!(h.state().session.doc().unwrap(), &before);
}

#[test]
fn drag_uses_ortho_relative_to_press_origin() {
    let mut h = harness();
    h.state_mut().session.settings.orthomode = true;
    let from = at(&h, 25.0, 0.0);
    let to = at(&h, 45.0, 10.0);
    button(&mut h, from, true);
    move_to(&mut h, to);
    button(&mut h, to, false);
    assert!((line_start(&h) - Vec2::new(20.0, 0.0)).len() < 1e-4);
}

#[test]
fn selection_drag_also_works_with_pickfirst_off() {
    let mut h = harness();
    h.state_mut().session.settings.pickfirst = false;
    let from = at(&h, 25.0, 0.0);
    let to = at(&h, 45.0, 10.0);
    button(&mut h, from, true);
    move_to(&mut h, to);
    button(&mut h, to, false);
    assert!(h.state().session.running.is_none());
    assert!((line_start(&h) - Vec2::new(20.0, 10.0)).len() < 1e-4);
}

#[test]
fn losing_window_focus_cancels_drag() {
    let mut h = harness();
    let before = h.state().session.doc().unwrap().clone();
    let from = at(&h, 25.0, 0.0);
    let to = at(&h, 45.0, 10.0);
    button(&mut h, from, true);
    move_to(&mut h, to);
    h.event(Event::WindowFocused(false));
    h.input_mut().focused = false;
    h.run_steps(2);
    h.event(Event::WindowFocused(true));
    h.input_mut().focused = true;
    h.run_steps(2);
    button(&mut h, to, false);
    assert!(h.state().session.running.is_none());
    assert_eq!(h.state().session.doc().unwrap(), &before);
}

#[test]
fn release_outside_canvas_finishes_captured_drag() {
    let mut h = harness();
    let xf = h.state().canvas.xf.unwrap();
    let from = at(&h, 25.0, 0.0);
    let to = Pos2::new(xf.rect.right() + 40.0, from.y - 30.0);
    let delta = xf.to_world(to) - xf.to_world(from);
    button(&mut h, from, true);
    move_to(&mut h, to);
    button(&mut h, to, false);
    assert!(h.state().session.running.is_none());
    assert!((line_start(&h) - delta).len() < 1e-4);
}

#[test]
fn drag_destination_uses_endpoint_snap() {
    let mut h = harness();
    let selection = h.state().session.selection();
    h.state_mut().run("line", json!({"points":[[80,30],[100,30]]})).unwrap();
    h.state_mut().session.set_selection(selection);
    h.state_mut().session.settings.osmode = cadcraft_engine::snap::mode::END;
    h.run_steps(2);
    let from = at(&h, 25.0, 0.0);
    let to = at(&h, 80.0, 30.0) + vec2(2.0, 2.0);
    button(&mut h, from, true);
    move_to(&mut h, to);
    button(&mut h, to, false);
    assert!((line_start(&h) - Vec2::new(55.0, 30.0)).len() < 1e-4);
}

#[test]
fn switching_drawings_before_threshold_cancels_the_capture_even_when_switching_back() {
    for switch_back in [false, true] {
        let mut h = harness();
        let selection = h.state().session.selection();
        let drawing = h.state().session.doc().unwrap().clone();
        // Opening the same geometry gives the other drawing colliding local handles.
        h.state_mut().session.open_drawing(drawing, "Other drawing", None);
        h.state_mut().run("document.switch", json!({"index":0})).unwrap();
        h.state_mut().session.set_selection(selection.clone());
        h.run_steps(2);
        let before: Vec<_> = h.state().session.docs.iter().map(|st| st.doc.clone()).collect();
        let from = at(&h, 25.0, 0.0);
        let to = at(&h, 45.0, 10.0);
        button(&mut h, from, true);
        h.state_mut().run("document.switch", json!({"index":1})).unwrap();
        if switch_back {
            // No frame in the other drawing: its identity alone cannot detect this switch.
            h.state_mut().run("document.switch", json!({"index":0})).unwrap();
        }
        h.state_mut().session.set_selection(selection);
        h.run_steps(2);
        move_to(&mut h, to);
        assert!(h.state().session.running.is_none(), "a capture cannot start MOVE after a drawing switch");
        button(&mut h, to, false);
        assert!(h.state().session.pending_window.is_none());
        for (st, doc) in h.state().session.docs.iter().zip(&before) {
            assert_eq!(&st.doc, doc, "neither drawing may be edited by the stale gesture");
        }
    }
}

#[test]
fn transparent_pan_preserves_the_drag_until_move_resumes_and_releases() {
    let mut h = harness();
    let before = h.state().session.doc().unwrap().clone();
    let from = at(&h, 25.0, 0.0);
    let to = at(&h, 45.0, 10.0);
    button(&mut h, from, true);
    move_to(&mut h, to);
    let command = h.state().session.commands_started;
    h.state_mut().session.start("'pan").unwrap();
    assert_eq!(h.state().session.commands_started, command);
    assert_eq!(h.state().session.suspended.as_ref().unwrap().id, "move");
    h.run_steps(2);
    assert_eq!(h.state().session.doc().unwrap(), &before, "a suspended MOVE remains a preview");
    h.state_mut().session.input(cadcraft_engine::Input::Enter).unwrap();
    h.run_steps(2);
    assert_eq!(h.state().session.running.as_ref().unwrap().id, "move");
    button(&mut h, to, false);
    assert!(h.state().session.running.is_none(), "release must finish the resumed MOVE");
    assert!(h.state().session.suspended.is_none());
    assert!((line_start(&h) - Vec2::new(20.0, 10.0)).len() < 1e-4);
    h.state_mut().session.undo().unwrap();
    assert_eq!(h.state().session.doc().unwrap(), &before);
}

#[test]
fn release_during_transparent_pan_resumes_move_until_a_click_places_it() {
    let mut h = harness();
    let before = h.state().session.doc().unwrap().clone();
    let selection = h.state().session.selection();
    let from = at(&h, 25.0, 0.0);
    let to = at(&h, 45.0, 10.0);
    button(&mut h, from, true);
    move_to(&mut h, to);
    let command = h.state().session.commands_started;
    let view_before_pan = h.state().session.state().unwrap().view();
    h.state_mut().session.start("'pan").unwrap();
    assert_eq!(h.state().session.suspended.as_ref().unwrap().id, "move");
    let pan_to = to + vec2(60.0, -35.0);
    move_to(&mut h, pan_to);
    let panned_view = h.state().session.state().unwrap().view();
    assert_ne!(panned_view.center, view_before_pan.center, "the held pointer really pans the view");
    button(&mut h, pan_to, false);
    assert!(h.state().session.running.as_ref().is_some_and(|r| r.id == "move"), "release ends PAN, not the pending MOVE");
    assert!(h.state().session.suspended.is_none());
    assert_eq!(h.state().session.commands_started, command);
    assert_eq!(h.state().session.state().unwrap().view(), panned_view, "ending PAN retains its view");
    assert_eq!(h.state().session.doc().unwrap(), &before, "release does not commit MOVE");
    assert_eq!(h.state().session.selection(), selection);
    let first = at(&h, 75.0, 35.0);
    move_to(&mut h, first);
    let first_cursor = h.state().session.cursor;
    let first_preview = h.state().session.preview(first_cursor);
    let destination = at(&h, 85.0, 45.0);
    move_to(&mut h, destination);
    let cursor = h.state().session.cursor;
    let preview = h.state().session.preview(cursor);
    assert_ne!(cursor, first_cursor, "MOVE follows the cursor after release");
    assert_ne!(preview, first_preview, "its preview follows too");
    let delta = cursor - Vec2::new(25.0, 0.0);
    assert!(preview.iter().any(|e| matches!(&e.kind, EntityKind::Line(l) if (l.a.xy() - delta).len() < 1e-4)));
    assert_eq!(h.state().session.doc().unwrap(), &before, "cursor motion is still only a preview");
    button(&mut h, destination, true);
    button(&mut h, destination, false);
    assert!(h.state().session.running.is_none(), "the next click places MOVE's destination");
    assert!((line_start(&h) - delta).len() < 1e-4);
    assert_eq!(h.state().session.state().unwrap().view(), panned_view);

    // Releasing another transparent command must not answer its prompt as if it were PAN.
    let mut h = harness();
    let before = h.state().session.doc().unwrap().clone();
    let selection = h.state().session.selection();
    let from = at(&h, 25.0, 0.0);
    let to = at(&h, 45.0, 10.0);
    button(&mut h, from, true);
    move_to(&mut h, to);
    h.state_mut().session.start("'zoom").unwrap();
    let prompt = h.state().session.current_prompt().unwrap().message.clone();
    h.run_steps(2);
    button(&mut h, to, false);
    assert_eq!(h.state().session.running.as_ref().unwrap().id, "zoom");
    assert_eq!(h.state().session.suspended.as_ref().unwrap().id, "move");
    assert_eq!(h.state().session.current_prompt().unwrap().message, prompt, "release must not choose ZOOM's default");
    assert!(!h.state().session.realtime_zoom_active());
    h.key_press(Key::Escape);
    h.run_steps(2);
    assert!(h.state().session.running.is_none());
    assert!(h.state().session.suspended.is_none());
    assert_eq!(h.state().session.doc().unwrap(), &before);
    assert_eq!(h.state().session.selection(), selection);
}

#[test]
fn escape_after_transparent_pan_cancels_move_without_clearing_selection() {
    for release_pan in [true, false] {
        let mut h = harness();
        let before = h.state().session.doc().unwrap().clone();
        let selection = h.state().session.selection();
        let from = at(&h, 25.0, 0.0);
        let to = at(&h, 45.0, 10.0);
        button(&mut h, from, true);
        move_to(&mut h, to);
        h.state_mut().session.start("'pan").unwrap();
        let pan_to = to + vec2(60.0, -35.0);
        move_to(&mut h, pan_to);
        let panned_view = h.state().session.state().unwrap().view();
        if release_pan {
            button(&mut h, pan_to, false);
        }
        // Escape after PAN's release cancels the resumed MOVE. While still held, it cancels both.
        h.key_press(Key::Escape);
        h.run_steps(2);
        if !release_pan {
            button(&mut h, pan_to, false);
        }
        assert!(h.state().session.running.is_none());
        assert!(h.state().session.suspended.is_none());
        assert!(h.state().session.pending_window.is_none());
        assert_eq!(h.state().session.doc().unwrap(), &before);
        assert_eq!(h.state().session.selection(), selection, "Escape cancels MOVE, not its selection");
        assert_eq!(h.state().session.state().unwrap().view(), panned_view);
    }
}

#[test]
fn drag_release_consumes_the_dynamic_input_entry_and_its_locks() {
    let mut h = harness();
    h.state_mut().session.settings.dynmode = true;
    h.state_mut().session.settings.dynpi_cartesian = true;
    let from = at(&h, 25.0, 0.0);
    let to = at(&h, 45.0, 10.0);
    button(&mut h, from, true);
    move_to(&mut h, to);
    h.event(Event::Text("30,15".into()));
    h.run_steps(2);
    h.key_press(Key::Tab);
    h.run_steps(2);
    assert!(h.state().cmd.second_locked(), "Tab locks the typed second coordinate");
    button(&mut h, to, false);
    assert!(h.state().session.running.is_none());
    assert!((line_start(&h) - Vec2::new(30.0, 15.0)).len() < 1e-4, "release places the typed point");
    assert!(h.state().cmd.buffer.is_empty(), "the placed point must not remain as the next command's text");
    assert!(!h.state().cmd.second_locked());
    h.key_press(Key::Enter);
    h.run_steps(2);
    assert_eq!(h.state().session.running.as_ref().unwrap().id, "move", "Enter repeats MOVE, not the consumed text");
    h.state_mut().session.cancel();
    h.run_steps(2);
    let from = at(&h, 55.0, 15.0);
    let to = at(&h, 65.0, 20.0);
    button(&mut h, from, true);
    move_to(&mut h, to);
    button(&mut h, to, false);
    assert!(h.state().session.running.is_none());
    assert!((line_start(&h) - Vec2::new(40.0, 20.0)).len() < 1e-4, "the next drag reads the pointer, not the old entry");
}

/// A press we never saw released must not leave its drag alive: without the cancel, the next press
/// (while egui still thinks the button is down) places the running MOVE at the new point.
#[test]
fn a_press_after_a_lost_release_cancels_the_drag_instead_of_moving_to_it() {
    let mut h = harness();
    let start = line_start(&h);
    let base = h.state().session.doc().unwrap().clone();
    let (from, to) = (at(&h, 25.0, 0.0), at(&h, 45.0, 10.0));
    button(&mut h, from, true);
    move_to(&mut h, to);
    assert!(h.state().session.running.as_ref().is_some_and(|r| r.id == "move"), "the drag started MOVE");

    // The release never arrives; the hand presses again somewhere else in the same gesture.
    let other = at(&h, 70.0, 60.0);
    h.event(Event::PointerMoved(other));
    h.run_steps(2);
    h.event(Event::PointerButton { pos: other, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(2);
    h.event(Event::PointerButton { pos: other, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(2);

    assert!(h.state().session.running.is_none(), "the stale drag was cancelled, not left running: no command should remain");
    assert_eq!(line_start(&h), start, "the geometry did not move to the new press: {start:?} -> {:?}", line_start(&h));
    assert_eq!(h.state().session.doc().unwrap(), &base, "nothing was written to the drawing");
}
