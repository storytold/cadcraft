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
    assert_eq!(shown(&h).len(), 1);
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
