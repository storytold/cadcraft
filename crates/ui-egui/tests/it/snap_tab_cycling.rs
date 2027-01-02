//! Tab at a point prompt steps through every object snap under the aperture (each endpoint of
//! each object nearby), not just the closest snap of each running mode, and comes back round.

use cadcraft_engine::Session;
use cadcraft_engine::doc::{Common, Drawing, EntityKind, Line, Space};
use cadcraft_engine::snap::mode;
use cadcraft_geom::Vec2;
use cadcraft_ui_egui::{CadApp, Services};
use egui::{Event, Modifiers, PointerButton, Pos2, vec2};
use egui_kittest::Harness;
use serde_json::json;

#[test]
fn tab_cycles_through_every_endpoint_under_the_aperture() {
    let mut s = Session::new();
    // Three line ends close together (within the aperture of the cursor between them).
    for (a, b) in [([0.0, 0.0], [10.0, 0.0]), ([0.06, 0.05], [0.06, 10.0]), ([0.03, -0.06], [-10.0, -10.0])] {
        s.execute("line", &json!({ "points": [a, b] })).unwrap();
    }
    s.execute("setvar", &json!({ "name": "OSMODE", "value": 1 })).unwrap();
    s.execute("view.set", &json!({ "center": [0, 0], "height": 20 })).unwrap();
    let mut app = CadApp::new(s, Services::default());
    app.canvas.zoom_pending = false;
    let mut h = Harness::builder().with_context_setup(cadcraft_ui_egui::framework::install_headless).with_size(vec2(1600.0, 1000.0)).build_ui_state(
        |ui, app: &mut CadApp| {
            app.logic(ui.ctx());
            app.ui(ui);
        },
        app,
    );
    h.run_steps(3);
    h.state_mut().session.start("line").unwrap();
    h.run_steps(2);
    let xf = h.state().canvas.xf.unwrap();
    let at = xf.to_screen(Vec2::new(0.03, 0.0));
    h.event(Event::PointerMoved(at));
    h.run_steps(2);
    let mut seen: Vec<Vec2> = Vec::new();
    for i in 0..4 {
        let p = h.state().canvas.snap.map(|s| s.point).unwrap();
        if i < 3 {
            assert!(!seen.iter().any(|q| q.near(p, 1e-9)), "Tab {i} repeats {p:?} ({seen:?})");
        } else {
            assert!(seen.first().is_some_and(|q| q.near(p, 1e-9)), "the fourth Tab comes back round");
        }
        seen.push(p);
        h.key_press(egui::Key::Tab);
        h.run_steps(2);
    }
    for want in [Vec2::new(0.0, 0.0), Vec2::new(0.06, 0.05), Vec2::new(0.03, -0.06)] {
        assert!(seen.iter().any(|q| q.near(want, 1e-9)), "{want:?} in {seen:?}");
    }
}

/// LINE from 0,0 with a TK run at 10,0, over a drawing with the line `a` to `b`, and `typed` after it.
fn at_tk(a: [f64; 2], b: [f64; 2], osmode: u32, typed: &str) -> Harness<'static, CadApp> {
    let mut s = Session::new();
    s.execute("line", &json!({ "points": [a, b] })).unwrap();
    s.execute("setvar", &json!({ "name": "OSMODE", "value": osmode })).unwrap();
    s.execute("view.set", &json!({ "center": [15, 2], "height": 20 })).unwrap();
    let mut app = CadApp::new(s, Services::default());
    app.canvas.zoom_pending = false;
    let mut h = Harness::builder().with_context_setup(cadcraft_ui_egui::framework::install_headless).with_size(vec2(1600.0, 1000.0)).build_ui_state(
        |ui, app: &mut CadApp| {
            app.logic(ui.ctx());
            app.ui(ui);
        },
        app,
    );
    h.run_steps(3);
    h.state_mut().session.cmdline(format!("line *0,0 tk *10,0 {typed}").trim_end()).unwrap();
    h.run_steps(2);
    h
}

fn click(h: &mut Harness<'_, CadApp>, pos: Pos2) {
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(2);
    }
}

/// `END` typed at TK's "Next point": the marker is on the endpoint, and the cursor where the click
/// carries the run, on the axis through its last point.
#[test]
fn a_typed_snap_at_tk_keeps_the_cursor_on_the_run() {
    let mut h = at_tk([20.0, 5.0], [30.0, 9.0], 0, "end");
    hover(&mut h, Vec2::new(20.02, 5.02));
    let canvas = &h.state().canvas;
    assert!(canvas.snap.is_some_and(|s| s.point.near(Vec2::new(20.0, 5.0), 1e-9)), "{:?}", canvas.snap);
    assert!(canvas.cursor.is_some_and(|c| c.near(Vec2::new(20.0, 0.0), 1e-9)), "{:?}", canvas.cursor);
}

/// A click with nothing to snap to asks again, though the run passes an endpoint beside it; so it
/// does where a running snap (Nearest) finds something else there.
#[test]
fn a_typed_snap_that_misses_at_tk_takes_no_other_point() {
    for (top, osmode) in [(0.0, 0), (0.0, mode::NEA), (9.0, mode::NEA)] {
        // The second line runs through the click, so Nearest finds it and Endpoint doesn't.
        let mut h = at_tk([17.0, 0.0], [17.0, -5.0], osmode, "");
        if top > 0.0 {
            h.state_mut().session.cancel();
            h.state_mut().session.execute("line", &json!({ "points": [[14, 5], [20, 5]] })).unwrap();
            h.state_mut().session.cmdline("line *0,0 tk *10,0").unwrap();
        }
        h.state_mut().session.cmdline("end").unwrap();
        let pos = hover(&mut h, Vec2::new(17.0, 5.0));
        assert!(h.state().canvas.snap.is_none());
        click(&mut h, pos);
        let s = &h.state().session;
        assert!(s.last_point.near(Vec2::new(10.0, 0.0), 1e-9), "took {:?} (top {top}, OSMODE {osmode})", s.last_point);
        assert!(s.current_prompt().is_some_and(|p| p.message.starts_with("Next point")), "TK asks again: {:?}", s.current_prompt());
    }
}

/// A distance and an angle locked in Dynamic Input point off the run; the cursor shows where the
/// click carries it.
#[test]
fn a_locked_value_at_tk_shows_the_cursor_where_the_click_goes() {
    let mut h = at_tk([-20.0, -20.0], [-30.0, -20.0], 0, "");
    h.state_mut().session.settings.dynmode = true;
    let pos = hover(&mut h, Vec2::new(15.0, 3.0));
    h.event(Event::Text("9<30".into()));
    h.run_steps(2);
    tab(&mut h);
    assert!(h.state().cmd.second_locked());
    let shown = h.state().canvas.cursor.unwrap();
    click(&mut h, pos);
    let got = h.state().session.last_point;
    assert!(!got.near(Vec2::new(10.0, 0.0), 1e-3), "the click went in");
    assert!(shown.near(got, 1e-9), "shown {shown:?}, clicked {got:?}");
}

/// With one value locked in Dynamic Input (a distance, an angle, an X), the other follows the
/// pointer, and Enter ends where the cursor shows.
#[test]
fn enter_at_tk_with_one_value_locked_ends_where_the_cursor_shows() {
    // `9<30`, Tab and the 9 erased leaves the angle locked alone.
    for (typed, erase_distance) in [("9<", false), ("9<30", true), ("0,", false)] {
        let mut h = at_tk([-20.0, -20.0], [-30.0, -20.0], 0, "");
        h.state_mut().session.settings.dynmode = true;
        hover(&mut h, Vec2::new(15.0, 3.0));
        h.event(Event::Text(typed.into()));
        h.run_steps(2);
        if erase_distance {
            tab(&mut h);
            h.key_press(egui::Key::Backspace);
            h.run_steps(3);
            assert_eq!(h.state().cmd.buffer, "<30");
        }
        let shown = h.state().canvas.cursor.unwrap();
        h.key_press(egui::Key::Enter);
        h.run_steps(3);
        let got = h.state().session.last_point;
        assert!(!got.near(Vec2::new(10.0, 0.0), 1e-3), "{typed}: the point went in");
        assert!(shown.near(got, 1e-9), "{typed}: shown {shown:?}, entered {got:?}");
    }
}

/// A negative locked distance (`-9<`) previews the point behind the base, away from the pointer,
/// and Enter enters that point, as it does for `9<`: at a plain "Next point" and at TK's.
#[test]
fn enter_with_a_negative_locked_distance_ends_where_the_cursor_shows() {
    let pointer = Vec2::new(15.0, 3.0);
    for tk in [false, true] {
        for typed in ["9<", "-9<"] {
            let mut h = at_tk([-20.0, -20.0], [-30.0, -20.0], 0, "");
            if !tk {
                h.state_mut().session.cancel();
                h.state_mut().session.cmdline("line *0,0").unwrap();
            }
            h.state_mut().session.settings.dynmode = true;
            hover(&mut h, pointer);
            h.event(Event::Text(typed.into()));
            h.run_steps(2);
            let shown = h.state().canvas.cursor.unwrap();
            if !tk {
                let ahead = shown.dot(pointer) > 0.0;
                assert_eq!(ahead, !typed.starts_with('-'), "{typed}: shown {shown:?} for the pointer at {pointer:?}");
            }
            h.key_press(egui::Key::Enter);
            h.run_steps(3);
            let got = h.state().session.last_point;
            assert!(!got.near(Vec2::new(if tk { 10.0 } else { 0.0 }, 0.0), 1e-3), "{typed} (TK {tk}): the point went in");
            assert!(shown.near(got, 1e-9), "{typed} (TK {tk}): shown {shown:?}, entered {got:?}");
        }
    }
}

/// The point the pointer was at before TK held it on its run is for that run only: once Enter has
/// ended TK, the pointer outside the drawing leaves the next entry completed from the cursor that
/// stayed, on the run's axis.
#[test]
fn a_point_saved_at_tk_is_not_used_after_the_run_ends() {
    let mut h = at_tk([-20.0, -20.0], [-30.0, -20.0], 0, "");
    h.state_mut().session.settings.dynmode = true;
    hover(&mut h, Vec2::new(15.0, 3.0));
    h.event(Event::PointerGone);
    h.run_steps(3);
    assert!(h.state().canvas.cursor.is_none());
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
    assert!(h.state().session.tracking_run(Vec2::new(15.0, 3.0)).is_none(), "TK has ended");
    assert!(h.state().session.last_point.near(Vec2::new(10.0, 0.0), 1e-9), "{:?}", h.state().session.last_point);
    h.event(Event::Text("0,".into()));
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
    let got = h.state().session.last_point;
    assert!(got.near(Vec2::new(10.0, 0.0), 1e-9), "entered {got:?}, not on the axis of the run");
}

/// Three endpoints near 10,0: 10,0 (the nearest to the cursor), 10.03,0 and 9.95,0. Endpoint is
/// the only running snap, so every candidate is an endpoint.
fn three_ends() -> Harness<'static, CadApp> {
    let mut d = Drawing::new_imperial();
    for (a, b) in [((0.0, 0.0), (10.0, 0.0)), ((10.03, 0.0), (20.0, 0.0)), ((9.95, 0.0), (9.95, -5.0))] {
        let line = Line { a: Vec2::new(a.0, a.1).to3(0.0), b: Vec2::new(b.0, b.1).to3(0.0) };
        d.add(&Space::Model, Common::default(), EntityKind::Line(line)).unwrap();
    }
    let mut session = Session::empty();
    session.open_drawing(d, "Tab snap cycling", None);
    session.execute("view.set", &json!({"center":[10,0],"height":8})).unwrap();
    session.settings.osmode = mode::END;
    session.settings.snapmode = false;
    session.settings.orthomode = false;
    let mut app = CadApp::new(session, Services::default());
    app.canvas.zoom_pending = false;
    let mut h = Harness::builder().with_context_setup(cadcraft_ui_egui::framework::install_headless).with_size(vec2(1600.0, 1000.0)).build_ui_state(
        |ui, app: &mut CadApp| {
            app.logic(ui.ctx());
            app.ui(ui);
        },
        app,
    );
    h.run_steps(5);
    h.state_mut().start("line");
    h.run_steps(2);
    assert_eq!(h.state().session.running.as_ref().unwrap().id, "line");
    let ap = h.state().session.settings.aperture / h.state().canvas.xf.unwrap().scale;
    assert!(ap > 0.07, "all three endpoints lie in the aperture ({ap})");
    h
}

const CURSOR: Vec2 = Vec2::new(10.01, 0.0);

fn hover(h: &mut Harness<'_, CadApp>, p: Vec2) -> Pos2 {
    let pos = h.state().canvas.xf.unwrap().to_screen(p);
    h.event(Event::PointerMoved(pos));
    h.run_steps(3);
    pos
}

/// Tab, as the command line receives it (`cmdline::capture_tab`).
fn tab(h: &mut Harness<'_, CadApp>) {
    h.key_press(egui::Key::Tab);
    h.run_steps(3);
}

fn snapped(h: &Harness<'_, CadApp>) -> Vec2 {
    let hit = h.state().canvas.snap.expect("a snap marker");
    assert_eq!(hit.mode, mode::END);
    hit.point
}

fn assert_at(got: Vec2, x: f64) {
    assert!(got.near(Vec2::new(x, 0.0), 1e-9), "{got:?}, expected {x},0");
}

#[test]
fn moving_the_cursor_away_starts_the_cycle_over() {
    let mut h = three_ends();
    hover(&mut h, CURSOR);
    tab(&mut h);
    assert_at(snapped(&h), 10.03);
    hover(&mut h, Vec2::new(10.0, 2.0));
    assert!(h.state().canvas.snap.is_none());
    hover(&mut h, CURSOR);
    assert_at(snapped(&h), 10.0);
}

#[test]
fn a_click_places_the_candidate_tab_chose() {
    let mut h = three_ends();
    let pos = hover(&mut h, CURSOR);
    tab(&mut h);
    assert_at(snapped(&h), 10.03);
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(2);
    }
    let base = h.state().session.current_prompt().and_then(|p| p.base).expect("LINE asks for the next point");
    assert_at(base, 10.03);
}
