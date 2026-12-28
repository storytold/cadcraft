//! Named views (#463): VIEW / -VIEW Save, Window, Restore, Delete, ? and the layer snapshot
//! setting; Zoom Realtime and Dynamic; realtime PAN and -PAN; ZOOMFACTOR. (The DXF round trip of views is tested in
//! `cadcraft-io`'s `view_tables_roundtrip`.)

use cadcraft_engine::doc::Space;
use cadcraft_engine::geom::Vec2;
use cadcraft_engine::{Session, View};
use serde_json::json;

fn session() -> Session {
    let mut s = Session::new();
    s.viewport_px = (1200.0, 800.0);
    s.execute("line", &json!({ "points": [[0, 0], [100, 50]] })).unwrap();
    s
}

/// Type each line at the command line.
fn typed(s: &mut Session, lines: &[&str]) {
    for l in lines {
        s.cmdline(l).unwrap();
    }
}

fn view(s: &Session) -> View {
    s.state().unwrap().view()
}

fn set_view(s: &mut Session, cx: f64, cy: f64, h: f64) {
    s.execute("view.set", &json!({ "center": [cx, cy], "height": h })).unwrap();
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9 * (1.0 + a.abs().max(b.abs()))
}

#[test]
fn typed_save_restore_list_delete() {
    let mut s = session();
    set_view(&mut s, 10.0, 20.0, 30.0);
    typed(&mut s, &["-view", "s", "Front"]);
    assert!(s.running.is_none(), "{}", s.prompt_text());
    let v = s.doc().unwrap().views.first().cloned().unwrap();
    assert_eq!((v.name.as_str(), v.center, v.height, v.layout.as_deref()), ("Front", Vec2::new(10.0, 20.0), 30.0, None));
    assert!(close(v.width, 45.0), "width {}", v.width);
    assert!(v.layer_state.is_some(), "a layer snapshot by default");
    // Saving is an undo step; a view change is not.
    set_view(&mut s, 0.0, 0.0, 500.0);
    typed(&mut s, &["view", "r", "front"]);
    assert_eq!(view(&s), View { center: Vec2::new(10.0, 20.0), height: 30.0, twist: 0.0 });
    // Zoom Previous goes back to the view before the restore.
    s.execute("zoom.previous", &json!({})).unwrap();
    assert_eq!(view(&s).height, 500.0);
    typed(&mut s, &["-view", "?", ""]);
    assert!(s.log.iter().any(|l| l.contains("Front") && l.contains("Model")), "{:?}", s.log);
    typed(&mut s, &["-view", "d", "fr*"]);
    assert!(s.doc().unwrap().views.is_empty());
    assert!(s.doc().unwrap().layer_states.is_empty(), "the snapshot goes with the view");
    s.undo().unwrap();
    assert_eq!(s.doc().unwrap().views.len(), 1);
}

#[test]
fn window_option_and_json_forms() {
    let mut s = session();
    typed(&mut s, &["-view", "w", "Plan", "0,0", "40,10"]);
    let v = s.doc().unwrap().views.first().cloned().unwrap();
    assert_eq!((v.center, v.height, v.width), (Vec2::new(20.0, 5.0), 10.0, 40.0));
    // Restoring fits the whole window: the width decides here (40 / 1.5 > 10).
    s.execute("view", &json!({ "option": "restore", "name": "PLAN" })).unwrap();
    let r = view(&s);
    assert_eq!(r.center, Vec2::new(20.0, 5.0));
    assert!(close(r.height, 40.0 / 1.5), "{}", r.height);
    // JSON save replaces a view of the same name; list reports it.
    s.execute("view", &json!({ "option": "save", "name": "plan", "layerSnapshot": false })).unwrap();
    let list = s.execute("view", &json!({ "option": "list" })).unwrap();
    let rows = list["views"].as_array().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!((rows[0]["name"].as_str(), rows[0]["layerSnapshot"].as_bool()), (Some("plan"), Some(false)));
    // Bad names and missing views are errors, not panics.
    for bad in [json!({ "option": "save", "name": "a*b" }), json!({ "option": "save" }), json!({ "option": "restore", "name": "nope" })] {
        assert!(s.execute("view", &bad).is_err(), "{bad}");
    }
    assert!(s.execute("view", &json!({ "option": "window", "name": "Flat", "p1": [0, 0], "p2": [10, 0] })).is_err());
    assert!(s.execute("view", &json!({ "option": "orthographic" })).is_err());
}

#[test]
fn a_window_saved_in_a_twisted_view_restores_whole() {
    let mut s = session();
    s.execute("view.set", &json!({ "center": [0, 0], "height": 10, "twist": 45 })).unwrap();
    s.execute("view", &json!({ "option": "window", "name": "Turned", "p1": [0, 0], "p2": [10, 10] })).unwrap();
    let v = s.doc().unwrap().views.first().cloned().unwrap();
    // A 10 x 10 world square seen at 45° is 10√2 across on screen.
    assert!(close(v.width, 200f64.sqrt()) && close(v.height, 200f64.sqrt()), "{} x {}", v.width, v.height);
    // Corners near the number limit overflow when turned: an error, and the saved view stays.
    let huge = json!({ "option": "window", "name": "Turned", "p1": [1.4e308, 1.4e308], "p2": [1.5e308, 1.5e308] });
    assert!(s.execute("view", &huge).is_err());
    assert!(close(s.doc().unwrap().views.first().unwrap().width, 200f64.sqrt()));
}

#[test]
fn layer_snapshot_restores_layers_and_the_setting_turns_it_off() {
    let mut s = session();
    s.doc_mut().unwrap().layers.push(cadcraft_engine::doc::Layer { name: "Walls".into(), ..Default::default() });
    let walls_on = |s: &Session| s.doc().unwrap().layer("Walls").map(|l| l.on);
    typed(&mut s, &["-view", "s", "All"]);
    s.doc_mut().unwrap().layer_mut("Walls").unwrap().on = false;
    typed(&mut s, &["-view", "r", "All"]);
    assert_eq!(walls_on(&s), Some(true));
    // sEttings > Layer snapshot > No: views are saved without one.
    typed(&mut s, &["-view", "e", "l", "n"]);
    assert!(!s.settings.view_layer_snapshot);
    typed(&mut s, &["-view", "s", "Bare"]);
    let bare = s.doc().unwrap().views.iter().find(|v| v.name == "Bare").cloned().unwrap();
    assert_eq!(bare.layer_state, None);
}

#[test]
fn paper_space_view_switches_to_its_layout() {
    let mut s = session();
    let layout = s.doc().unwrap().layouts.first().map(|l| l.name.clone()).unwrap();
    s.execute("layout.set", &json!({ "name": layout })).unwrap();
    set_view(&mut s, 5.0, 4.0, 6.0);
    s.execute("view", &json!({ "option": "save", "name": "Sheet" })).unwrap();
    assert_eq!(s.doc().unwrap().views.first().and_then(|v| v.layout.clone()), Some(layout.clone()));
    s.execute("layout.set", &json!({ "name": "Model" })).unwrap();
    s.execute("view", &json!({ "option": "restore", "name": "Sheet" })).unwrap();
    assert_eq!(s.layout_space(), Space::Paper(layout));
    assert_eq!(view(&s), View { center: Vec2::new(5.0, 4.0), height: 6.0, twist: 0.0 });
}

#[test]
fn zoom_realtime_drags_and_enter_ends() {
    let mut s = session();
    set_view(&mut s, 0.0, 0.0, 100.0);
    s.state_mut().unwrap().view_history.clear();
    // Enter at ZOOM's first prompt starts Realtime.
    typed(&mut s, &["zoom", ""]);
    assert!(s.realtime_zoom_active(), "{}", s.prompt_text());
    // Up half the height (400 of 800 px): 2x in; then down a quarter: back by √2.
    s.realtime_zoom(-400.0).unwrap();
    assert!(close(view(&s).height, 50.0), "{}", view(&s).height);
    s.realtime_zoom(200.0).unwrap();
    assert!(close(view(&s).height, 50.0 * 2f64.sqrt()), "{}", view(&s).height);
    s.realtime_zoom(f64::NAN).unwrap();
    typed(&mut s, &[""]);
    assert!(s.running.is_none() && !s.realtime_zoom_active());
    // Outside Realtime a drag does nothing; Zoom Previous returns to the view before the drags.
    s.realtime_zoom(-400.0).unwrap();
    assert!(close(view(&s).height, 50.0 * 2f64.sqrt()));
    s.execute("zoom.previous", &json!({})).unwrap();
    assert_eq!(view(&s).height, 100.0);
    // The JSON form zooms by a factor about the centre.
    s.execute("zoom.realtime", &json!({ "factor": 4 })).unwrap();
    assert_eq!(view(&s), View { center: Vec2::ZERO, height: 25.0, twist: 0.0 });
}

#[test]
fn pan_realtime_drags_and_enter_ends() {
    for start in ["pan", "p"] {
        let mut s = session();
        set_view(&mut s, 0.0, 0.0, 100.0);
        s.state_mut().unwrap().view_history.clear();
        typed(&mut s, &[start]);
        assert!(s.realtime_pan_active(), "{}", s.prompt_text());
        // 800 px show 100 units: right 80 px and up 40 px move the drawing with the cursor.
        s.realtime_pan(80.0, -40.0).unwrap();
        assert!(close(view(&s).center.x, -10.0) && close(view(&s).center.y, -5.0), "{:?}", view(&s));
        s.realtime_pan(f64::NAN, 3.0).unwrap();
        assert!(close(view(&s).center.x, -10.0) && close(view(&s).center.y, -5.0), "{:?}", view(&s));
        typed(&mut s, &[""]);
        assert!(s.running.is_none() && !s.realtime_pan_active());
        // Outside realtime PAN a drag does nothing; Zoom Previous returns to the view before it.
        s.realtime_pan(80.0, -40.0).unwrap();
        assert!(close(view(&s).center.x, -10.0) && close(view(&s).center.y, -5.0));
        s.execute("zoom.previous", &json!({})).unwrap();
        assert_eq!(view(&s), View { center: Vec2::ZERO, height: 100.0, twist: 0.0 });
    }
}

#[test]
fn pan_realtime_moves_only_the_view() {
    // A drag frame is not a change of the drawing: the revision stays, so the canvas does not
    // rebuild the drawing's geometry on every frame (as with a middle-button drag).
    let mut s = session();
    set_view(&mut s, 0.0, 0.0, 100.0);
    typed(&mut s, &["pan"]);
    let revision = s.state().unwrap().revision;
    s.realtime_pan(80.0, -40.0).unwrap();
    assert!(close(view(&s).center.x, -10.0), "{:?}", view(&s));
    assert_eq!(s.state().unwrap().revision, revision);
}

#[test]
fn pan_realtime_in_a_twisted_view_moves_the_drawing_with_the_cursor() {
    // A view twisted a quarter turn (DVIEW TWist) shows the drawing's -Y to the right: a drag
    // 80 px right moves the drawing with it, so the centre moves 10 units up the drawing's Y.
    let mut s = session();
    set_view(&mut s, 0.0, 0.0, 100.0);
    s.state_mut().unwrap().set_view_quiet(View { center: Vec2::ZERO, height: 100.0, twist: std::f64::consts::FRAC_PI_2 });
    typed(&mut s, &["pan"]);
    assert!(s.realtime_pan_active(), "{}", s.prompt_text());
    s.realtime_pan(80.0, 0.0).unwrap();
    let v = view(&s);
    assert!(close(v.center.x, 0.0) && close(v.center.y, 10.0), "{v:?}");
    assert!(close(v.twist, std::f64::consts::FRAC_PI_2), "the pan kept the twist: {v:?}");
}

#[test]
fn dash_pan_takes_two_points_or_a_displacement() {
    let mut s = session();
    set_view(&mut s, 0.0, 0.0, 100.0);
    typed(&mut s, &["-pan", "0,0", "10,5"]);
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert_eq!(view(&s).center, Vec2::new(-10.0, -5.0));
    typed(&mut s, &["-pan", "3,4", ""]);
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert_eq!(view(&s).center, Vec2::new(-13.0, -9.0));
}

#[test]
fn dash_pan_displacement_is_measured_in_the_ucs() {
    // A UCS moved to 100,50: the displacement 0,0 does not pan, and 3,4 pans by 3,4.
    let mut s = session();
    set_view(&mut s, 0.0, 0.0, 100.0);
    s.execute("ucs", &json!({ "origin": [100.0, 50.0] })).unwrap();
    typed(&mut s, &["-pan", "0,0", ""]);
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert_eq!(view(&s).center, Vec2::ZERO);
    typed(&mut s, &["-pan", "3,4", ""]);
    assert_eq!(view(&s).center, Vec2::new(-3.0, -4.0));
    // Two points: the difference, which the UCS origin does not change.
    typed(&mut s, &["-pan", "0,0", "10,5"]);
    assert_eq!(view(&s).center, Vec2::new(-13.0, -9.0));
}

#[test]
fn zoom_dynamic_places_and_sizes_the_view_box() {
    let mut s = session();
    set_view(&mut s, 10.0, 10.0, 20.0);
    typed(&mut s, &["zoom", "d"]);
    // The overview shows the extents (0,0 to 100,50) and the old view.
    let over = view(&s);
    assert!(over.height > 50.0, "{over:?}");
    assert!(!s.preview(Vec2::new(50.0, 25.0)).is_empty());
    // Place the box at 60,30, size it to 60 wide (left edge 60 - 15 = 45 → 105), accept.
    typed(&mut s, &["60,30", "105,0", ""]);
    assert!(s.running.is_none(), "{}", s.prompt_text());
    let v = view(&s);
    assert!(close(v.center.x, 75.0) && close(v.center.y, 30.0), "{v:?}");
    assert!(close(v.height, 40.0), "{v:?}");
    // Zoom Previous skips the overview.
    s.execute("zoom.previous", &json!({})).unwrap();
    assert_eq!(view(&s), View { center: Vec2::new(10.0, 10.0), height: 20.0, twist: 0.0 });
    // JSON: like Center.
    s.execute("zoom.dynamic", &json!({ "center": [1, 2], "height": 3 })).unwrap();
    assert_eq!(view(&s), View { center: Vec2::new(1.0, 2.0), height: 3.0, twist: 0.0 });
}

#[test]
fn zoomfactor_scales_the_wheel() {
    let mut s = session();
    assert_eq!(s.execute("getvar", &json!({ "name": "ZOOMFACTOR" })).unwrap()["value"], json!(60));
    // One notch, 40 points on the desktop, magnifies by ZOOMFACTOR percent.
    assert!(close(s.wheel_zoom_factor(40.0), 1.6));
    for bad in [json!(2), json!(101), json!("x")] {
        assert!(s.execute("setvar", &json!({ "name": "ZOOMFACTOR", "value": bad })).is_err());
    }
    s.execute("setvar", &json!({ "name": "ZOOMFACTOR", "value": 100 })).unwrap();
    assert!(close(s.wheel_zoom_factor(40.0), 2.0));
    // Notches multiply, a part of one zooms by its part, and as many back undo them.
    assert!(close(s.wheel_zoom_factor(120.0), 8.0) && close(s.wheel_zoom_factor(20.0), 2f64.sqrt()));
    assert!(close(s.wheel_zoom_factor(120.0) * s.wheel_zoom_factor(-120.0), 1.0));
    s.execute("setvar", &json!({ "name": "ZOOMFACTOR", "value": 3 })).unwrap();
    assert!(close(s.wheel_zoom_factor(40.0), 1.03) && close(s.wheel_zoom_factor(-40.0), 1.0 / 1.03));
    assert_eq!(s.wheel_zoom_factor(f64::INFINITY), 1.0);
}

#[test]
fn zoomwheel_reverses_the_wheel_direction_only() {
    let mut s = session();
    assert_eq!(s.execute("getvar", &json!({ "name": "ZOOMWHEEL" })).unwrap()["value"], json!(0));
    let (fwd, back) = (s.wheel_zoom_factor(50.0), s.wheel_zoom_factor(-50.0));
    assert!(fwd > 1.0 && back < 1.0);
    for bad in [json!(2), json!(-1), json!("x")] {
        assert!(s.execute("setvar", &json!({ "name": "ZOOMWHEEL", "value": bad })).is_err());
    }
    s.execute("setvar", &json!({ "name": "ZOOMWHEEL", "value": 1 })).unwrap();
    assert_eq!(s.execute("getvar", &json!({ "name": "ZOOMWHEEL" })).unwrap()["value"], json!(1));
    // Reversed: the same step in the other direction, and the size of a step is unchanged.
    assert!(close(s.wheel_zoom_factor(50.0), back) && close(s.wheel_zoom_factor(-50.0), fwd));
    // It is a profile setting: a saved profile brings it back in the next session, and a reset of
    // the options puts the wheel back the usual way round.
    let saved = cadcraft_engine::cmd::options::profile(&s);
    let mut next = session();
    cadcraft_engine::cmd::options::restore(&mut next, &saved);
    assert!(close(next.wheel_zoom_factor(50.0), back), "a restored profile keeps the reversed wheel");
    next.execute("options", &json!({ "reset": true })).unwrap();
    assert!(close(next.wheel_zoom_factor(50.0), fwd), "a reset puts it back");
}

#[test]
fn zoom_settings_typed_as_variables_survive_a_restart() {
    let mut s = session();
    s.execute("setvar", &json!({ "name": "ZOOMWHEEL", "value": 1 })).unwrap();
    s.execute("setvar", &json!({ "name": "ZOOMFACTOR", "value": 25 })).unwrap();
    let saved = cadcraft_engine::cmd::options::profile(&s);
    let mut next = session();
    cadcraft_engine::cmd::options::restore(&mut next, &saved);
    let value = |s: &mut Session, name: &str| s.execute("getvar", &json!({ "name": name })).unwrap()["value"].clone();
    assert_eq!(value(&mut next, "ZOOMWHEEL"), json!(1), "the direction comes back");
    assert_eq!(value(&mut next, "ZOOMFACTOR"), json!(25), "the speed comes back");
}

#[test]
fn zoom_settings_are_saved_restored_reset_and_range_checked() {
    let mut s = session();
    let usual = s.wheel_zoom_factor(40.0);
    s.execute("options", &json!({ "ZOOMFACTOR": 25, "ZOOMWHEEL": 1 })).unwrap();
    let chosen = s.wheel_zoom_factor(40.0);
    assert!(chosen < 1.0 && close(chosen, 1.0 / 1.25), "a smaller step, the other way round");
    // Out of range is refused, and nothing changes.
    for bad in [json!(2), json!(101), json!("x")] {
        assert!(s.execute("options", &json!({ "ZOOMFACTOR": bad })).is_err(), "{bad}");
        assert!(close(s.wheel_zoom_factor(40.0), chosen), "{bad}");
    }
    // The next session gets the saved step back; a bad saved value is skipped and the rest applies.
    let saved = cadcraft_engine::cmd::options::profile(&s);
    let mut next = session();
    cadcraft_engine::cmd::options::restore(&mut next, &saved);
    assert!(close(next.wheel_zoom_factor(40.0), chosen), "restored");
    let mut hostile = session();
    cadcraft_engine::cmd::options::restore(&mut hostile, &json!({ "ZOOMFACTOR": 1000, "ZOOMWHEEL": 1 }));
    assert!(close(hostile.wheel_zoom_factor(40.0), 1.0 / usual), "the bad step is skipped");
    next.execute("options", &json!({ "reset": true })).unwrap();
    assert!(close(next.wheel_zoom_factor(40.0), usual), "a reset puts both back");
}

/// The current layer is never frozen, whatever the view's layer snapshot says: what is drawn next
/// would not show.
#[test]
fn restoring_a_views_layer_snapshot_keeps_the_current_layer_thawed() {
    let mut s = session();
    for name in ["GUIDE", "OTHER"] {
        s.execute("layer.new", &json!({ "name": name })).unwrap();
        s.execute("layer.set", &json!({ "name": name, "frozen": true })).unwrap();
    }
    s.execute("view", &json!({ "option": "save", "name": "V" })).unwrap();
    s.execute("layer.current", &json!({ "name": "GUIDE" })).unwrap();
    s.execute("layer.set", &json!({ "name": "OTHER", "frozen": false })).unwrap();
    s.execute("view", &json!({ "option": "restore", "name": "V" })).unwrap();
    let frozen = |name: &str| s.doc().unwrap().layer(name).unwrap().frozen;
    assert!(!frozen("GUIDE"), "the current layer");
    assert!(frozen("OTHER"), "the snapshot is restored on the other layers");
}

/// A 3D view from a file keeps its direction through a rename, but a view saved again in CADCraft
/// is the plan view on screen; undo brings the 3D one back.
#[test]
fn a_3d_view_saved_again_becomes_a_plan_view() {
    let mut s = session();
    let view3d = cadcraft_doc::View3d {
        direction: cadcraft_doc::geom::Vec3::new(1.0, 1.0, 1.0),
        target: cadcraft_doc::geom::Vec3::ZERO,
        center: Vec2::new(5.0, 5.0),
        lens_length: 50.0,
        front_clip: 0.0,
        back_clip: 0.0,
        mode: 0,
    };
    let iso = cadcraft_doc::NamedView { name: "ISO".into(), height: 60.0, width: 90.0, view3d: Some(view3d), ..Default::default() };
    s.doc_mut().unwrap().views.push(iso);
    s.execute("rename", &json!({ "table": "view", "from": "ISO", "to": "Corner" })).unwrap();
    let kept = |s: &Session| s.doc().unwrap().views.iter().find(|v| v.name.eq_ignore_ascii_case("corner")).unwrap().view3d;
    assert_eq!(kept(&s), Some(view3d));
    for again in [json!({ "option": "save", "name": "corner" }), json!({ "option": "window", "name": "corner", "p1": [0, 0], "p2": [40, 10] })] {
        s.execute("view", &again).unwrap();
        assert_eq!(kept(&s), None, "{again}");
        s.undo().unwrap();
        assert_eq!(kept(&s), Some(view3d), "undo of {again}");
    }
}
