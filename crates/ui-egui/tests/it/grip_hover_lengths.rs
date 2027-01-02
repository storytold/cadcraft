//! Resting the cursor on a grip shows the lengths a stretch of it would change, read only.

use cadcraft_engine::Session;
use cadcraft_engine::doc::EntityKind;
use cadcraft_engine::geom::Vec2;
use cadcraft_ui_egui::{CadApp, Services};
use egui::{Event, Pos2, Rect, vec2};
use egui_kittest::Harness;
use serde_json::{Value, json};

/// The app with the objects `draw` makes, all selected.
fn harness(draw: &[(&str, Value)]) -> Harness<'static, CadApp> {
    let mut session = Session::empty();
    session.open_drawing(cadcraft_engine::doc::Drawing::new_imperial(), "Grip lengths", None);
    session.execute("view.set", &json!({"center":[50,50],"height":100})).unwrap();
    for (command, params) in draw {
        session.execute(command, params).unwrap();
    }
    let all = session.doc().unwrap().model.handles();
    session.set_selection(all);
    let mut app = CadApp::new(session, Services::default());
    app.canvas.zoom_pending = false;
    let mut h = Harness::builder()
        .with_context_setup(cadcraft_ui_egui::framework::install_headless)
        .with_size(vec2(1600.0, 1000.0))
        .with_step_dt(0.05)
        .build_ui_state(
            |ui, app: &mut CadApp| {
                app.logic(ui.ctx());
                app.ui(ui);
            },
            app,
        );
    h.run_steps(5);
    h
}

/// An open polyline with segments of different lengths meeting at (50, 50).
fn open_polyline() -> Harness<'static, CadApp> {
    harness(&[("pline", json!({ "vertices": [[20, 50], [50, 50], [50, 10]] }))])
}

fn screen(h: &Harness<'_, CadApp>, x: f64, y: f64) -> Pos2 {
    h.state().canvas.xf.unwrap().to_screen(Vec2::new(x, y))
}

/// Keep the pointer on the drawing point for `secs` (frames of 0.05 s).
fn rest(h: &mut Harness<'_, CadApp>, x: f64, y: f64, secs: f32) {
    let at = screen(h, x, y);
    h.event(Event::PointerMoved(at));
    h.run_steps((secs / 0.05).round() as usize);
}

fn shown(h: &Harness<'_, CadApp>) -> Vec<String> {
    let mut values: Vec<String> = h.state().canvas.grip_hover_lengths().iter().map(|(v, _)| v.clone()).collect();
    values.sort();
    values
}

/// `lengths` as the drawing writes them.
fn written(h: &Harness<'_, CadApp>, lengths: &[f64]) -> Vec<String> {
    let d = h.state().session.doc().unwrap();
    let (lu, lp) = (d.header.i64("LUNITS", 2), d.header.i64("LUPREC", 4));
    let mut out: Vec<String> = lengths.iter().map(|v| cadcraft_engine::units::format_distance(*v, lu, lp)).collect();
    out.sort();
    out
}

#[test]
fn a_polyline_vertex_shows_both_neighbours_after_a_rest() {
    let mut h = open_polyline();
    rest(&mut h, 50.0, 50.0, 0.25);
    assert!(shown(&h).is_empty(), "passing over a grip shows nothing");
    rest(&mut h, 50.0, 50.0, 1.0);
    assert_eq!(shown(&h), written(&h, &[30.0, 40.0]));
    assert!(h.state().canvas.hover_details().is_none(), "the lengths take the place of the details card");
    rest(&mut h, 80.0, 80.0, 0.2);
    assert!(shown(&h).is_empty(), "gone once the cursor leaves");
}

#[test]
fn a_closed_polylines_first_vertex_measures_the_closing_segment() {
    let mut h = harness(&[("pline", json!({ "vertices": [[20, 20], [50, 20], [20, 60]], "closed": true }))]);
    rest(&mut h, 20.0, 20.0, 1.0);
    assert_eq!(shown(&h), written(&h, &[30.0, 40.0]));
}

#[test]
fn an_arc_segment_has_no_length_to_show() {
    let mut h = harness(&[("pline", json!({ "vertices": [[20, 50], { "p": [50, 50], "bulge": 1.0 }, [50, 20]] }))]);
    rest(&mut h, 50.0, 50.0, 1.0);
    assert_eq!(shown(&h), written(&h, &[30.0]), "only the straight neighbour");
    rest(&mut h, 50.0, 20.0, 1.0);
    assert!(shown(&h).is_empty(), "the end of the arc segment");
}

#[test]
fn a_line_end_shows_its_length_and_the_middle_grip_nothing() {
    let mut h = harness(&[("line", json!({ "points": [[20, 50], [70, 50]] }))]);
    rest(&mut h, 70.0, 50.0, 1.0);
    assert_eq!(shown(&h), written(&h, &[50.0]), "one value: nothing has changed yet");
    rest(&mut h, 45.0, 50.0, 1.0);
    assert!(shown(&h).is_empty());
}

/// Its stretch dimension is the plan length, so the card's true length stays instead.
#[test]
fn a_line_with_ends_at_different_heights_keeps_the_details_card() {
    let mut h = harness(&[]);
    let session = &mut h.state_mut().session;
    let line = cadcraft_engine::doc::Line { a: Vec2::new(20.0, 50.0).to3(0.0), b: Vec2::new(70.0, 50.0).to3(10.0) };
    let added = session.add_entity(EntityKind::Line(line)).unwrap();
    session.set_selection(vec![added]);
    h.run_steps(5);
    rest(&mut h, 70.0, 50.0, 1.0);
    assert!(shown(&h).is_empty());
    assert!(h.state().canvas.hover_details().is_some());
}

/// By the top left corner no place is clear for the box, so nothing replaces the card.
#[test]
fn a_grip_with_no_clear_place_keeps_the_details_card() {
    let mut h = harness(&[]);
    let xf = h.state().canvas.xf.unwrap();
    let a = xf.to_world(xf.rect.min + vec2(10.0, 5.0));
    let b = xf.to_world(xf.rect.min + vec2(10.0, 25.0));
    let session = &mut h.state_mut().session;
    session.execute("line", &json!({ "points": [[a.x, a.y], [b.x, b.y]] })).unwrap();
    let all = session.doc().unwrap().model.handles();
    session.set_selection(all);
    h.run_steps(5);
    // Past the card's own delay, short of it added to the lengths' wait.
    rest(&mut h, a.x, a.y, 0.7);
    assert!(h.state().canvas.hover_details().is_some(), "the card does not wait for lengths that cannot show");
    rest(&mut h, a.x, a.y, 2.0);
    assert!(shown(&h).is_empty());
    assert!(h.state().canvas.hover_details().is_some());
}

#[test]
fn a_circles_quadrant_shows_the_radius_and_its_centre_nothing() {
    let mut h = harness(&[("circle", json!({ "center": [50, 50], "radius": 20 }))]);
    rest(&mut h, 70.0, 50.0, 1.0);
    assert_eq!(shown(&h), written(&h, &[20.0]));
    rest(&mut h, 50.0, 50.0, 1.0);
    assert!(shown(&h).is_empty());
}

#[test]
fn several_selected_objects_show_only_the_hovered_ones_length() {
    let mut h = harness(&[("line", json!({ "points": [[20, 50], [70, 50]] })), ("line", json!({ "points": [[20, 20], [30, 20]] }))]);
    rest(&mut h, 30.0, 20.0, 1.0);
    assert_eq!(shown(&h), written(&h, &[10.0]));
}

#[test]
fn a_turned_ucs_shows_the_same_lengths() {
    let mut h = harness(&[("pline", json!({ "vertices": [[20, 50], [50, 50], [50, 10]] })), ("ucs", json!({ "option": "z", "angle": 30 }))]);
    rest(&mut h, 50.0, 50.0, 1.0);
    assert_eq!(shown(&h), written(&h, &[30.0, 40.0]));
}

#[test]
fn nothing_shows_with_dynamic_input_off_or_while_a_command_runs() {
    let mut h = open_polyline();
    h.state_mut().session.settings.dynmode = false;
    rest(&mut h, 50.0, 50.0, 1.0);
    assert!(shown(&h).is_empty(), "DYNMODE off");
    h.state_mut().session.settings.dynmode = true;
    rest(&mut h, 80.0, 80.0, 0.2);
    h.state_mut().session.cmdline("move").unwrap();
    rest(&mut h, 50.0, 50.0, 1.0);
    assert!(h.state().session.running.is_some());
    assert!(shown(&h).is_empty(), "a command is running");
}

#[test]
fn dyndivis_chooses_as_during_a_stretch() {
    let mut h = open_polyline();
    h.state_mut().session.settings.dyndivis = 0;
    rest(&mut h, 50.0, 50.0, 1.0);
    assert_eq!(shown(&h), written(&h, &[30.0]), "the first neighbour, as a stretch starts with");
}

/// GROUPDISPLAYMODE 1 shows one grip for a whole group, so its members' grips are not there to
/// rest on, and do not hide the grip of another object at the same point.
#[test]
fn a_boxed_groups_hidden_grips_show_no_lengths() {
    let mut h = harness(&[("line", json!({ "points": [[20, 50], [50, 50]] })), ("line", json!({ "points": [[50, 50], [50, 10]] }))]);
    let session = &mut h.state_mut().session;
    session.settings.groupdisplaymode = 1;
    let first = session.doc().unwrap().model.handles()[0];
    session.execute("group", &json!({ "name": "G", "handles": [first.hex()] })).unwrap();
    let all = session.doc().unwrap().model.handles();
    session.set_selection(all);
    h.run_steps(5);
    rest(&mut h, 20.0, 50.0, 1.0);
    assert!(shown(&h).is_empty(), "no grip is shown there");
    assert!(h.state().canvas.hover_details().is_some());
    rest(&mut h, 50.0, 50.0, 1.0);
    assert_eq!(shown(&h), written(&h, &[40.0]), "the ungrouped line's grip");
}

/// With the endpoints a few points apart, the hidden grip of the grouped line must not win for
/// a click either: the click and the resting cursor find the same, visible grip.
#[test]
fn a_click_and_a_rest_find_the_same_grip_beside_a_hidden_one() {
    let mut h = harness(&[("line", json!({ "points": [[20, 50], [50, 50]] })), ("line", json!({ "points": [[50.4, 50], [50.4, 10]] }))]);
    let session = &mut h.state_mut().session;
    session.settings.groupdisplaymode = 1;
    let handles = session.doc().unwrap().model.handles();
    let (grouped, ungrouped) = (handles[0], handles[1]);
    session.execute("group", &json!({ "name": "G", "handles": [grouped.hex()] })).unwrap();
    // The grouped line first in the selection, as the hidden grip would win the hit test.
    session.set_selection(vec![grouped, ungrouped]);
    h.run_steps(5);
    let at = screen(&h, 50.4, 50.0);
    h.event(Event::PointerMoved(at));
    h.run_steps(25);
    assert_eq!(shown(&h), written(&h, &[40.0]), "the ungrouped line's grip is previewed");
    h.event(Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE });
    h.event(Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE });
    h.run_steps(3);
    assert_eq!(h.state().canvas.hot_grips.first().map(|g| g.0), Some(ungrouped), "the click takes the same grip");
}

/// The group grip drawn at the centre of a boxed group of concentric circles is also both
/// circles' centre grip: a click there still starts a stretch that moves both together.
#[test]
fn a_click_on_a_boxed_groups_centre_moves_its_members_together() {
    let mut h = harness(&[("circle", json!({ "center": [50, 50], "radius": 10 })), ("circle", json!({ "center": [50, 50], "radius": 20 }))]);
    let session = &mut h.state_mut().session;
    session.settings.groupdisplaymode = 1;
    session.settings.pickstyle = 1;
    let handles = session.doc().unwrap().model.handles();
    session.execute("group", &json!({ "name": "G", "handles": handles.iter().map(|h| h.hex()).collect::<Vec<_>>() })).unwrap();
    session.set_selection(handles.clone());
    h.run_steps(5);
    let click = |h: &mut Harness<'_, CadApp>, x: f64, y: f64| {
        let at = screen(h, x, y);
        h.event(Event::PointerMoved(at));
        for pressed in [true, false] {
            h.event(Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE });
        }
        h.run_steps(3);
    };
    click(&mut h, 50.0, 50.0);
    assert!(h.state().session.running.as_ref().is_some_and(|r| r.id == "grip"), "the click starts a grip edit");
    click(&mut h, 80.0, 70.0);
    let session = &h.state().session;
    let doc = session.doc().unwrap();
    for handle in handles {
        let Some(EntityKind::Circle(c)) = doc.entity(handle).map(|e| &e.kind) else { panic!("a circle") };
        assert!((c.center.x - 80.0).abs() < 0.5 && (c.center.y - 70.0).abs() < 0.5, "both circles moved together, at {:?}", c.center);
    }
}

#[test]
fn hovering_changes_nothing() {
    let mut h = open_polyline();
    let before = (h.state().session.doc().unwrap().model.handles(), h.state().session.state().unwrap().revision, h.state().session.prompt_text());
    let selection = h.state().session.selection();
    rest(&mut h, 50.0, 50.0, 1.0);
    let after = (h.state().session.doc().unwrap().model.handles(), h.state().session.state().unwrap().revision, h.state().session.prompt_text());
    assert_eq!(before, after);
    assert_eq!(selection, h.state().session.selection());
    assert!(h.state().session.running.is_none());
}

#[test]
fn a_line_running_far_out_of_view_keeps_its_length_on_screen() {
    let mut h = harness(&[("line", json!({ "points": [[-1000, 50], [50, 50]] }))]);
    rest(&mut h, 50.0, 50.0, 1.0);
    let view = h.state().canvas.xf.unwrap().rect;
    let shown = h.state().canvas.grip_hover_lengths();
    assert_eq!(shown.len(), 1);
    assert!(view.contains_rect(shown[0].1), "{:?} is outside {view:?}", shown[0].1);
}

#[test]
fn nothing_shows_in_layout_mode() {
    let mut h = open_polyline();
    h.state_mut().run("ui.toggle.layoutmode", json!({ "on": true })).unwrap();
    h.run_steps(3);
    rest(&mut h, 50.0, 50.0, 1.0);
    assert!(shown(&h).is_empty(), "the mode leaves the drawing's grips alone");
}

#[test]
fn nothing_shows_while_the_shortcut_menu_is_open() {
    let mut h = open_polyline();
    let empty = screen(&h, 90.0, 90.0);
    h.event(Event::PointerMoved(empty));
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos: empty, button: egui::PointerButton::Secondary, pressed, modifiers: Default::default() });
    }
    h.run_steps(3);
    rest(&mut h, 50.0, 50.0, 1.0);
    assert!(shown(&h).is_empty());
}

/// Down from a grip is where its menu opens, and the segment here runs that way.
#[test]
fn the_lengths_keep_off_the_grip_and_the_room_below_it() {
    let mut h = open_polyline();
    rest(&mut h, 50.0, 50.0, 1.0);
    let grip = screen(&h, 50.0, 50.0);
    let boxes: Vec<Rect> = h.state().canvas.grip_hover_lengths().iter().map(|(_, r)| *r).collect();
    assert_eq!(boxes.len(), 2);
    let below = Rect::from_min_size(grip + vec2(-8.0, 8.0), vec2(120.0, 80.0));
    for r in &boxes {
        assert!(!r.contains(grip) && !r.intersects(below), "{r:?} covers the grip or its menu");
    }
    assert!(!boxes[0].intersects(boxes[1]), "{boxes:?}");
}

fn shift_click(h: &mut Harness<'_, CadApp>, x: f64, y: f64) {
    let at = screen(h, x, y);
    h.event(Event::PointerMoved(at));
    h.event(Event::ModifiersChanged(egui::Modifiers::SHIFT));
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::SHIFT });
    }
    h.run_steps(2);
    h.event(Event::ModifiersChanged(egui::Modifiers::NONE));
}

/// A stretch prunes the hot grip of an object that left the selection, so the preview does too.
#[test]
fn a_hot_grip_of_a_deselected_object_does_not_count() {
    let mut h = harness(&[("line", json!({ "points": [[20, 50], [70, 50]] })), ("line", json!({ "points": [[20, 20], [30, 20]] }))]);
    shift_click(&mut h, 70.0, 50.0);
    shift_click(&mut h, 30.0, 20.0);
    assert_eq!(h.state().canvas.hot_grips.len(), 2);
    rest(&mut h, 80.0, 80.0, 0.2);
    let first = h.state().session.doc().unwrap().model.handles()[0];
    h.state_mut().session.set_selection(vec![first]);
    rest(&mut h, 70.0, 50.0, 1.0);
    assert_eq!(shown(&h), written(&h, &[50.0]));
}

#[test]
fn moving_on_the_grip_starts_the_wait_again() {
    let mut h = open_polyline();
    let grip = screen(&h, 50.0, 50.0);
    h.event(Event::PointerMoved(grip - vec2(3.0, 0.0)));
    h.run_steps(6);
    h.event(Event::PointerMoved(grip + vec2(3.0, 0.0)));
    h.run_steps(6);
    assert!(shown(&h).is_empty(), "0.6 s on the grip, but not at rest for half a second");
    h.run_steps(8);
    assert_eq!(shown(&h).len(), 2);
    h.event(Event::PointerMoved(grip - vec2(3.0, 0.0)));
    h.run_steps(2);
    assert_eq!(shown(&h).len(), 2, "once shown, they stay while on the grip");
}

#[test]
fn another_drawing_waits_afresh() {
    let mut h = open_polyline();
    let app = h.state_mut();
    app.session.open_drawing(cadcraft_engine::doc::Drawing::new_imperial(), "Second", None);
    app.session.execute("view.set", &json!({"center":[50,50],"height":100})).unwrap();
    app.session.execute("pline", &json!({ "vertices": [[20, 50], [50, 50], [50, 10]] })).unwrap();
    let all = app.session.doc().unwrap().model.handles();
    app.session.set_selection(all);
    app.canvas.zoom_pending = false;
    h.run_steps(5);
    rest(&mut h, 50.0, 50.0, 1.0);
    assert_eq!(shown(&h).len(), 2);
    let before = h.state().session.active;
    let ctrl = if cfg!(target_os = "macos") { egui::Modifiers::CTRL } else { egui::Modifiers::COMMAND };
    h.key_press_modifiers(ctrl, egui::Key::Tab);
    h.run_steps(3);
    assert_ne!(h.state().session.active, before);
    assert!(shown(&h).is_empty(), "the other drawing's grip has not been rested on yet");
    h.run_steps(14);
    assert_eq!(shown(&h).len(), 2);
}
