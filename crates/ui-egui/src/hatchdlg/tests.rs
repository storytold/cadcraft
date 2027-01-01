use cadcraft_color::Color;
use cadcraft_doc::Handle;
use cadcraft_engine::geom::Vec2;
use cadcraft_engine::{HatchPicks, PickMode, Session};
use serde_json::json;

use super::*;

fn session_with_rect() -> (Session, Handle) {
    let mut s = Session::new();
    let r = s.execute("rectang", &json!({ "p1": [0, 0], "p2": [10, 10] })).unwrap();
    (s, Handle::parse_hex(r["handle"].as_str().unwrap()).unwrap())
}

use crate::{CadApp, Services};

fn app_with_rect() -> (CadApp, Handle) {
    let (s, r) = session_with_rect();
    (CadApp::new(s, Services::default()), r)
}

#[test]
fn capture_errors_use_the_dialog_translation_keys() {
    let mut app = CadApp::new(Session::new(), Services::default());
    assert_eq!(capture_draft(&mut app, Vec2::ZERO, Vec2::ZERO).unwrap_err(), crate::tl!("Pick two opposite corners for the tile"));
    assert_eq!(capture_draft(&mut app, Vec2::ZERO, Vec2::new(10., 10.)).unwrap_err(), crate::tl!("No complete line segments in the selected tile."));
}

#[test]
fn pick_points_hides_the_dialog_and_brings_it_back_with_the_points() {
    let (mut app, _) = app_with_rect();
    open_create(&mut app, false);
    start_pick(&mut app, PickMode::Points);
    assert_eq!(app.ui.dialog, None, "hidden while picking");
    assert!(app.session.prompt_text().contains("Pick internal point"));
    resume(&mut app);
    assert_eq!(app.ui.dialog, None, "still picking");
    app.session.input(cadcraft_engine::Input::Point(Vec2::new(5.0, 5.0))).unwrap();
    app.session.input(cadcraft_engine::Input::Enter).unwrap();
    resume(&mut app);
    assert_eq!(app.ui.dialog.as_deref(), Some("hatch"));
    let st = app.hatch_dlg.clone().unwrap();
    assert_eq!((st.points, st.picking), (vec![[5.0, 5.0]], None));
}

#[test]
fn escape_brings_the_dialog_back_unchanged() {
    let (mut app, r) = app_with_rect();
    open_create(&mut app, false);
    if let Some(st) = app.hatch_dlg.as_mut() {
        st.handles.push(r);
    }
    let before = app.hatch_dlg.clone();
    start_pick(&mut app, PickMode::Points);
    app.session.input(cadcraft_engine::Input::Point(Vec2::new(5.0, 5.0))).unwrap();
    app.session.cancel();
    resume(&mut app);
    assert_eq!(app.ui.dialog.as_deref(), Some("hatch"));
    assert_eq!(app.hatch_dlg, before);
}

#[test]
fn switching_drawings_drops_the_dialog() {
    let (mut app, _) = app_with_rect();
    open_create(&mut app, false);
    start_pick(&mut app, PickMode::Points);
    app.session.input(cadcraft_engine::Input::Point(Vec2::new(5.0, 5.0))).unwrap();
    app.session.input(cadcraft_engine::Input::Enter).unwrap();
    app.session.new_drawing(false);
    resume(&mut app);
    assert_eq!(app.ui.dialog, None);
    assert_eq!(app.hatch_dlg, None);
}

#[test]
fn hatch_pick_opens_edit_mode_or_nothing() {
    let (mut app, _) = app_with_rect();
    let hx = app.session.execute("hatch", &json!({ "points": [[5, 5]] })).unwrap()["handle"].as_str().unwrap().to_string();
    open_create(&mut app, false);
    start_pick(&mut app, PickMode::Hatch);
    app.session.input(cadcraft_engine::Input::Pick(vec![Handle::parse_hex(&hx).unwrap()])).unwrap();
    resume(&mut app);
    assert_eq!(app.ui.dialog.as_deref(), Some("hatch"));
    assert_eq!(app.hatch_dlg.clone().unwrap().edit, vec![Handle::parse_hex(&hx).unwrap()]);
    // Nothing picked: no dialog.
    start_pick(&mut app, PickMode::Hatch);
    app.session.input(cadcraft_engine::Input::Enter).unwrap();
    resume(&mut app);
    assert_eq!((app.ui.dialog.clone(), app.hatch_dlg.clone()), (None, None));
}

/// An app with a hatch made by `cmd` in one rectangle, and a second rectangle to fill.
fn app_with_source(cmd: &str, mut params: serde_json::Value) -> (CadApp, Handle, Handle) {
    let (mut app, _) = app_with_rect();
    params["points"] = json!([[5, 5]]);
    let source = app.session.execute(cmd, &params).unwrap();
    let target = app.session.execute("rectang", &json!({ "p1": [20, 0], "p2": [30, 10] })).unwrap();
    let handle = |v: &serde_json::Value| Handle::parse_hex(v["handle"].as_str().unwrap()).unwrap();
    (app, handle(&source), handle(&target))
}

#[test]
fn inherit_properties_fills_like_the_picked_hatch() {
    let cases = [
        ("hatch", json!({ "pattern": "ANSI37", "scale": 2.5, "angle": 30, "style": "outer", "origin": [1, 2] })),
        ("hatch", json!({ "pattern": "SOLID" })),
        ("gradient", json!({ "name": "INVSPHERICAL", "color1": "Red", "color2": "Green", "angle": 45, "centered": false })),
    ];
    for (cmd, params) in cases {
        let (mut app, source, target) = app_with_source(cmd, params);
        // Opened on the other tab, with a custom pattern drafted and an origin of its own.
        open_create(&mut app, cmd == "hatch");
        let st = app.hatch_dlg.as_mut().unwrap();
        st.custom = Some(CustomPattern::default());
        st.handles.push(target);
        (st.fill.specified, st.fill.origin) = (true, Some([21.0, 3.0]));
        start_inherit(&mut app);
        assert_eq!(app.ui.dialog, None, "hidden while picking");
        app.session.input(cadcraft_engine::Input::Pick(vec![source])).unwrap();
        resume(&mut app);
        assert_eq!(app.ui.dialog.as_deref(), Some("hatch"));
        let st = app.hatch_dlg.as_ref().unwrap();
        assert!(st.edit.is_empty() && st.error.is_none(), "still a new hatch: {st:?}");
        assert_eq!(st.handles, vec![target], "the boundary stays");
        assert!(ok(&mut app));

        let d = app.session.doc().unwrap();
        let made = d.model.iter().find(|e| e.handle != source && matches!(e.kind, EntityKind::Hatch(_))).unwrap().handle;
        let (a, b) = (hatch_at(d, source).unwrap(), hatch_at(d, made).unwrap());
        assert_eq!((&a.pattern, a.solid, a.scale, a.style), (&b.pattern, b.solid, b.scale, b.style));
        assert!((a.angle - b.angle).abs() < 1e-9, "{} {}", a.angle, b.angle);
        assert_eq!(b.origin, Vec2::new(21.0, 3.0), "the dialog's own origin");
        let look = |h: &Hatch| h.gradient.as_ref().map(|g| (g.name.clone(), g.color1, g.color2, g.centered));
        assert_eq!(look(a), look(b));
        if let (Some(a), Some(b)) = (&a.gradient, &b.gradient) {
            assert!((a.angle - b.angle).abs() < 1e-9, "{} {}", a.angle, b.angle);
        }
    }
}

#[test]
fn inherit_properties_changes_an_edited_hatch() {
    let (mut app, source, target) = app_with_source("hatch", json!({ "pattern": "ANSI37", "scale": 2.5 }));
    let edited = app.session.execute("gradient", &json!({ "handles": [target.hex()] })).unwrap();
    let edited = Handle::parse_hex(edited["handle"].as_str().unwrap()).unwrap();
    app.session.set_selection(vec![edited]);
    open_edit(&mut app);
    start_inherit(&mut app);
    app.session.input(cadcraft_engine::Input::Pick(vec![source])).unwrap();
    resume(&mut app);
    assert_eq!(app.hatch_dlg.as_ref().unwrap().edit, vec![edited], "the picked hatch is not the one edited");
    assert!(ok(&mut app));
    let h = hatch_at(app.session.doc().unwrap(), edited).unwrap();
    assert_eq!((h.pattern.as_str(), h.scale, h.gradient.is_none()), ("ANSI37", 2.5, true));
}

/// Picks `source` for Inherit Properties in the dialog that is open, and presses OK.
fn inherit_and_ok(app: &mut CadApp, source: Handle) {
    start_inherit(app);
    app.session.input(cadcraft_engine::Input::Pick(vec![source])).unwrap();
    resume(app);
    assert!(ok(app), "{:?}", app.hatch_dlg.as_ref().and_then(|st| st.error.clone()));
}

/// A hatch of a new rectangle at `x`, made by HATCH with `params`.
fn hatch_in_rect(app: &mut CadApp, x: f64, mut params: serde_json::Value) -> Handle {
    let r = app.session.execute("rectang", &json!({ "p1": [x, 0], "p2": [x + 10.0, 10] })).unwrap();
    params["handles"] = json!([r["handle"]]);
    let h = app.session.execute("hatch", &params).unwrap();
    Handle::parse_hex(h["handle"].as_str().unwrap()).unwrap()
}

/// The dialog shows the first of several hatches. What is inherited goes to all of them, also
/// where it is what the first one had.
#[test]
fn inherit_properties_changes_every_edited_hatch() {
    let (mut app, _) = app_with_rect();
    let like_source = json!({ "pattern": "ANSI31", "scale": 1, "angle": 0, "style": "normal" });
    let first = hatch_in_rect(&mut app, 20.0, like_source.clone());
    let second = hatch_in_rect(&mut app, 40.0, json!({ "pattern": "ANSI37", "scale": 2, "angle": 30, "style": "outer" }));
    let source = hatch_in_rect(&mut app, 60.0, like_source);
    app.session.set_selection(vec![first, second]);
    open_edit(&mut app);
    inherit_and_ok(&mut app, source);
    let d = app.session.doc().unwrap();
    for h in [first, second] {
        let h = hatch_at(d, h).unwrap();
        assert_eq!((h.pattern.as_str(), h.scale, h.angle, h.style), ("ANSI31", 1.0, 0.0, 0));
    }
}

/// Hatches made before and after a pattern was defined again have different lines under one name:
/// the picked hatch's are the ones inherited.
#[test]
fn inherit_properties_takes_the_lines_of_the_picked_hatch() {
    // The picked hatch is the older one, then the newer one.
    for (source_gap, other_gap, source_first) in [(1.0, 3.0, true), (3.0, 1.0, false)] {
        let (mut app, _) = app_with_rect();
        let spaced = |d: f64| json!({ "pattern": "INHERITTWICE", "patternText": format!("*INHERITTWICE\n0,0,0,0,{d}\n") });
        let (source, other) = if source_first {
            let source = hatch_in_rect(&mut app, 20.0, spaced(source_gap));
            (source, hatch_in_rect(&mut app, 40.0, spaced(other_gap)))
        } else {
            let other = hatch_in_rect(&mut app, 20.0, spaced(other_gap));
            (hatch_in_rect(&mut app, 40.0, spaced(source_gap)), other)
        };
        let lines = |app: &CadApp, h: Handle| hatch_at(app.session.doc().unwrap(), h).unwrap().pattern_lines.clone();
        let wanted = lines(&app, source);
        assert_ne!(lines(&app, other), wanted);

        app.session.set_selection(Vec::new());
        open_create(&mut app, false);
        app.hatch_dlg.as_mut().unwrap().points.push([5.0, 5.0]);
        inherit_and_ok(&mut app, source);
        let made = app.session.doc().unwrap().model.iter().filter(|e| matches!(e.kind, EntityKind::Hatch(_))).map(|e| e.handle);
        let made = made.filter(|h| ![other, source].contains(h)).collect::<Vec<_>>();
        assert_eq!(made.len(), 1);
        assert_eq!(lines(&app, made[0]), wanted, "a new hatch, source first: {source_first}");

        app.session.set_selection(vec![other]);
        open_edit(&mut app);
        inherit_and_ok(&mut app, source);
        assert_eq!(lines(&app, other), wanted, "an edited hatch of the same pattern name");
    }
}

/// The dialog stays open while the drawing is edited: a pattern other than the one it shows is
/// not used, and picking the hatch again takes the new one.
#[test]
fn inherit_properties_refuses_a_source_changed_since_the_pick() {
    let (mut app, _) = app_with_rect();
    let target = hatch_in_rect(&mut app, 20.0, json!({ "pattern": "ANSI32" }));
    let source = hatch_in_rect(&mut app, 40.0, json!({ "pattern": "ANSI31" }));
    app.session.set_selection(vec![target]);
    open_edit(&mut app);
    start_inherit(&mut app);
    app.session.input(cadcraft_engine::Input::Pick(vec![source])).unwrap();
    resume(&mut app);
    app.session.execute("hatchedit", &json!({ "handles": [source.hex()], "pattern": "ANSI37" })).unwrap();
    assert!(!ok(&mut app));
    assert!(app.hatch_dlg.as_ref().unwrap().error.as_deref().unwrap().contains("has changed"));
    let pattern = |app: &CadApp| hatch_at(app.session.doc().unwrap(), target).unwrap().pattern.clone();
    assert_eq!(pattern(&app), "ANSI32");
    inherit_and_ok(&mut app, source);
    assert_eq!(pattern(&app), "ANSI37");
}

/// A pattern that came into the drawing while the dialog was open can be inherited too.
#[test]
fn inherit_properties_takes_a_pattern_added_since_the_dialog_opened() {
    let (mut app, _) = app_with_rect();
    let target = hatch_in_rect(&mut app, 20.0, json!({ "pattern": "ANSI32" }));
    app.session.set_selection(vec![target]);
    open_edit(&mut app);
    let source = hatch_in_rect(&mut app, 40.0, json!({ "pattern": "INHERITLATE", "patternText": "*INHERITLATE\n0,0,0,0,2\n" }));
    inherit_and_ok(&mut app, source);
    assert_eq!(hatch_at(app.session.doc().unwrap(), target).unwrap().pattern, "INHERITLATE");
}

#[test]
fn a_cancelled_inherit_pick_brings_the_dialog_back_unchanged() {
    use egui_kittest::{Harness, kittest::Queryable};
    let (mut app, _, target) = app_with_source("hatch", json!({ "pattern": "ANSI37", "scale": 2.5 }));
    open_create(&mut app, false);
    app.hatch_dlg.as_mut().unwrap().handles.push(target);
    let mut h = Harness::builder()
        .with_context_setup(crate::framework::install_headless)
        .with_size(egui::vec2(900., 700.))
        .with_accessibility_check(false)
        .build_ui_state(|ui, app: &mut CadApp| crate::dialogs::show(app, ui.ctx()), app);
    h.run_steps(3);
    let before = h.state().hatch_dlg.clone();
    // Escape, then Enter with nothing picked.
    for escape in [true, false] {
        h.get_by_label("Inherit Properties").click();
        h.run_steps(3);
        let app = h.state_mut();
        assert_eq!(app.ui.dialog, None, "hidden while picking");
        assert!(app.session.prompt_text().contains("Select hatch object"), "{}", app.session.prompt_text());
        if escape {
            app.session.cancel();
        } else {
            app.session.input(cadcraft_engine::Input::Enter).unwrap();
        }
        resume(app);
        assert_eq!(app.ui.dialog.as_deref(), Some("hatch"));
        assert_eq!(app.hatch_dlg, before);
        h.run_steps(3);
    }
}

/// HATCH can't make a user-defined pattern by name: the dialog says so at once, not at OK.
#[test]
fn a_user_defined_pattern_is_not_inherited() {
    let (mut app, _) = app_with_rect();
    app.session.cmdline("(command \"_.hatch\" \"_u\" 45 100 \"_y\" \"_l\" \"\")").unwrap();
    let source = app.session.doc().unwrap().model.iter().find(|e| matches!(e.kind, EntityKind::Hatch(_))).unwrap().handle;
    open_create(&mut app, false);
    let before = app.hatch_dlg.as_ref().unwrap().fill.clone();
    start_inherit(&mut app);
    app.session.input(cadcraft_engine::Input::Pick(vec![source])).unwrap();
    resume(&mut app);
    let st = app.hatch_dlg.as_ref().unwrap();
    assert_eq!(st.fill, before);
    assert!(st.error.as_deref().is_some_and(|e| e.contains("_USER")), "{:?}", st.error);
}

#[test]
fn create_state_reads_the_header_and_survives_bad_values() {
    let (mut s, _) = session_with_rect();
    for (k, v) in [("HPNAME", json!("BRICK")), ("HPSCALE", json!(2.5)), ("HPANG", json!(30)), ("HPSEPARATE", json!(1)), ("HPASSOC", json!(0))] {
        s.execute("setvar", &json!({ "name": k, "value": v })).unwrap();
    }
    let st = create_state(s.doc().unwrap(), 7, false);
    let f = &st.fill;
    assert_eq!((f.pattern.as_str(), f.scale, f.associative, st.separate, st.uid), ("BRICK", 2.5, false, true, 7));
    assert!((f.angle - 30.0).abs() < 1e-9);
    assert!(st.edit.is_empty() && st.points.is_empty() && st.handles.is_empty());
    assert_eq!(st.fill, st.opened);
    // Hostile header values from a file.
    let h = &mut s.doc_mut().unwrap().header;
    h.set_f64("HPSCALE", f64::NAN);
    h.set_f64("HPANG", f64::INFINITY);
    h.set_i64("HPORIGINMODE", i64::MIN);
    h.set_i64("HPISLANDDETECTION", -5);
    let st = create_state(s.doc().unwrap(), 7, true);
    // An HPORIGINMODE out of 0–5 is "use current", as HATCH reads it.
    assert_eq!((st.fill.scale, st.fill.angle, st.fill.style, st.fill.specified), (1.0, 0.0, 0, false));
    assert!(ORIGIN_MODES.contains(&st.fill.origin_mode.as_str()));
    assert!(st.fill.gradient);
    s.doc_mut().unwrap().header.set_f64("HPSCALE", 0.0);
    s.doc_mut().unwrap().header.set_i64("HPORIGINMODE", 99);
    let st = create_state(s.doc().unwrap(), 7, false);
    assert_eq!((st.fill.scale, st.fill.specified), (1.0, false));
    assert!(ORIGIN_MODES.contains(&st.fill.origin_mode.as_str()));
    s.doc_mut().unwrap().header.set_i64("HPORIGINMODE", 3);
    let st = create_state(s.doc().unwrap(), 7, false);
    assert_eq!((st.fill.specified, st.fill.origin_mode.as_str()), (true, "topRight"));
}

#[test]
fn create_ok_hatches_points_and_objects_in_one_call() {
    let (s, r) = session_with_rect();
    let mut st = create_state(s.doc().unwrap(), 1, false);
    assert_eq!(ok_call(&st), None, "no boundary yet");
    st.points.push([5.0, 5.0]);
    st.handles.push(r);
    st.fill.pattern = "ANSI37".into();
    st.fill.scale = 2.0;
    st.fill.angle = 15.0;
    st.fill.style = 1;
    let (cmd, p) = ok_call(&st).unwrap();
    assert_eq!(cmd, "hatch");
    assert_eq!(p["points"], json!([[5.0, 5.0]]));
    assert_eq!(p["handles"], json!([r.hex()]));
    assert_eq!((p["pattern"].as_str(), p["scale"].as_f64(), p["angle"].as_f64()), (Some("ANSI37"), Some(2.0), Some(15.0)));
    assert_eq!((p["style"].as_str(), p["originMode"].as_str()), (Some("outer"), Some("current")));
    // A clicked origin, then a corner of the extents.
    st.fill.specified = true;
    st.fill.origin = Some([1.0, 2.0]);
    assert_eq!(ok_call(&st).unwrap().1["origin"], json!([1.0, 2.0]));
    st.fill.origin = None;
    st.fill.origin_mode = "topRight".into();
    assert_eq!(ok_call(&st).unwrap().1["originMode"], json!("topRight"));
    // Gradient.
    st.fill.gradient = true;
    st.fill.shape = "SPHERICAL".into();
    st.fill.inverted = true;
    st.fill.color1 = Color::Index(1);
    st.fill.centered = false;
    let (cmd, p) = ok_call(&st).unwrap();
    assert_eq!(cmd, "gradient");
    assert_eq!((p["name"].as_str(), p["color1"].as_str(), p["centered"].as_bool()), (Some("INVSPHERICAL"), Some("Red"), Some(false)));
    assert!(p.get("pattern").is_none());
}

#[test]
fn create_ok_runs_and_makes_one_hatch() {
    let (mut s, _) = session_with_rect();
    s.execute("circle", &json!({ "center": [30, 5], "radius": 3 })).unwrap();
    let c = s.doc().unwrap().model.iter().last().unwrap().handle;
    let mut st = create_state(s.doc().unwrap(), 1, false);
    st.points.push([5.0, 5.0]);
    st.handles.push(c);
    let (cmd, p) = ok_call(&st).unwrap();
    s.execute(cmd, &p).unwrap();
    let n = s.doc().unwrap().model.iter().filter(|e| matches!(e.kind, cadcraft_doc::EntityKind::Hatch(_))).count();
    assert_eq!(n, 1);
}

#[test]
fn edit_ok_sends_only_what_changed() {
    let (mut s, _) = session_with_rect();
    let h = s.execute("hatch", &json!({ "points": [[5, 5]], "pattern": "ANSI31", "scale": 2 })).unwrap()["handle"].as_str().unwrap().to_string();
    let h = Handle::parse_hex(&h).unwrap();
    let mut st = edit_state(s.doc().unwrap(), 1, vec![h]).unwrap();
    assert_eq!((st.fill.pattern.as_str(), st.fill.scale, st.edit.clone()), ("ANSI31", 2.0, vec![h]));
    assert_eq!(ok_call(&st), None, "nothing changed: OK runs nothing");
    st.fill.scale = 3.0;
    let (cmd, p) = ok_call(&st).unwrap();
    assert_eq!(cmd, "hatchedit");
    assert_eq!(p, json!({ "handles": [h.hex()], "scale": 3.0 }));
    // To a gradient: the whole gradient, no pattern fields.
    st.fill.scale = 2.0;
    st.fill.gradient = true;
    let (_, p) = ok_call(&st).unwrap();
    assert_eq!(p["gradient"]["name"], json!("LINEAR"));
    assert!(p.get("pattern").is_none() && p.get("scale").is_none());
    s.execute("hatchedit", &p).unwrap();
    // Back from a gradient hatch: the pattern is sent even if its name didn't change.
    let mut st = edit_state(s.doc().unwrap(), 1, vec![h]).unwrap();
    assert!(st.fill.gradient);
    st.fill.gradient = false;
    st.fill.pattern = "ANSI31".into();
    assert_eq!(ok_call(&st).unwrap().1["pattern"], json!("ANSI31"));
    // Not a hatch: no edit state.
    let line = s.execute("line", &json!({ "points": [[20, 0], [30, 0]] })).unwrap()["handles"][0].as_str().unwrap().to_string();
    assert!(edit_state(s.doc().unwrap(), 1, vec![Handle::parse_hex(&line).unwrap()]).is_none());
}

#[test]
fn edit_dialog_sends_boundary_additions_and_removals() {
    let (mut s, outer) = session_with_rect();
    let island = s.execute("rectang", &json!({ "p1": [2, 2], "p2": [4, 4] })).unwrap()["handle"].as_str().unwrap().to_string();
    let h = s.execute("hatch", &json!({ "handles": [outer.hex()] })).unwrap()["handle"].as_str().unwrap().to_string();
    let h = Handle::parse_hex(&h).unwrap();
    let mut st = edit_state(s.doc().unwrap(), 1, vec![h]).unwrap();
    assert_eq!(st.loop_outer, vec![true]);
    merge_picks(&mut st, HatchPicks { mode: PickMode::Objects, handles: vec![Handle::parse_hex(&island).unwrap()], ..HatchPicks::default() });
    let (cmd, p) = ok_call(&st).unwrap();
    assert_eq!(cmd, "hatchedit");
    assert_eq!(p["addBoundary"], json!([island]));
    s.execute(cmd, &p).unwrap();
    assert_eq!(edit_state(s.doc().unwrap(), 1, vec![h]).unwrap().loop_outer, vec![true, false]);

    let mut st = edit_state(s.doc().unwrap(), 1, vec![h]).unwrap();
    st.remove_loops.push(1);
    let (_, p) = ok_call(&st).unwrap();
    assert_eq!(p["removeLoops"], json!([1]));
    s.execute("hatchedit", &p).unwrap();
    assert_eq!(edit_state(s.doc().unwrap(), 1, vec![h]).unwrap().loop_outer, vec![true]);
}

#[test]
fn picks_merge_into_the_state() {
    let (s, r) = session_with_rect();
    let mut st = create_state(s.doc().unwrap(), 1, false);
    st.error = Some("old".into());
    merge_picks(&mut st, HatchPicks { mode: PickMode::Points, points: vec![Vec2::new(5.0, 5.0)], ..HatchPicks::default() });
    merge_picks(&mut st, HatchPicks { mode: PickMode::Objects, handles: vec![r, r], ..HatchPicks::default() });
    merge_picks(&mut st, HatchPicks { mode: PickMode::Objects, handles: vec![r], ..HatchPicks::default() });
    assert_eq!((st.points.clone(), st.handles.clone(), st.error.clone()), (vec![[5.0, 5.0]], vec![r], None));
    merge_picks(&mut st, HatchPicks { mode: PickMode::Origin, origin: Some(Vec2::new(1.0, 2.0)), ..HatchPicks::default() });
    assert_eq!((st.fill.specified, st.fill.origin), (true, Some([1.0, 2.0])));
}

#[test]
fn object_picks_that_change_the_shown_outlines_are_refused_in_the_dialog() {
    use cadcraft_engine::Input;

    let (mut s, outer) = session_with_rect();
    s.doc_mut().unwrap().header.set_f64("HPGAPTOL", 1.0);
    let hatch = s.execute("hatch", &json!({"handles": [outer.hex()]})).unwrap();
    let uid = s.state().unwrap().uid;
    let created = |s: &mut cadcraft_engine::Session, cmd, params| {
        s.execute(cmd, &params).unwrap();
        *s.doc().unwrap().model.handles().last().unwrap()
    };
    let a = created(&mut s, "pline", json!({"vertices": [[0, 0], [10, 0], [10, -10], [0, -10], [0, 0], [-1, 0]]}));
    let b = created(&mut s, "pline", json!({"vertices": [[0, 0.5], [10, 0.5], [10, 10.5], [0, 10.5], [0, 0.5], [-1, 0.5]]}));
    let stray = created(&mut s, "line", json!({"points": [[-100, -100], [-1.1, 0]]}));
    let pick = |s: &mut cadcraft_engine::Session, handles| {
        s.start("hatchpick").unwrap();
        s.input(Input::Text("Objects".into())).unwrap();
        s.input(Input::Pick(handles)).unwrap();
        s.input(Input::Enter).unwrap();
        s.hatch_picks.take().unwrap()
    };

    for gradient in [false, true] {
        let mut create = create_state(s.doc().unwrap(), uid, gradient);
        let first = pick(&mut s, vec![a]);
        stage_picks(&mut create, &s, first);
        assert_eq!(create.handles, [a]);
        let shown = create.object_loops.len();
        let repeated = pick(&mut s, vec![a]);
        stage_picks(&mut create, &s, repeated);
        assert_eq!(create.object_loops.len(), shown);
        let next = pick(&mut s, vec![b]);
        stage_picks(&mut create, &s, next);
        assert_eq!(create.handles, [a]);
        assert!(create.error.as_deref().is_some_and(|e| e.contains("different outlines")), "{:?}", create.error);
    }

    let hatch = hatch["handle"].as_str().and_then(Handle::parse_hex).unwrap();
    let mut edit = edit_state(s.doc().unwrap(), uid, vec![hatch]).unwrap();
    let shown = pick(&mut s, vec![a, b, stray]);
    assert!(shown.handles.contains(&stray));
    stage_picks(&mut edit, &s, shown);
    assert!(edit.handles.is_empty());
    assert!(edit.error.as_deref().is_some_and(|e| e.contains("closes no boundary")), "{:?}", edit.error);
}

fn frames(app: &mut CadApp) -> egui::Context {
    let ctx = egui::Context::default();
    crate::framework::install_headless(&ctx);
    app.logic(&ctx);
    let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 1000.0))), ..Default::default() };
    // Enough frames for a window that grows each frame to show it.
    for _ in 0..30 {
        let mut output = ctx.run_ui(input.clone(), |ui| app.ui(ui));
        output.textures_delta.clear();
    }
    ctx
}

#[test]
fn the_dialog_fits_on_screen_with_its_buttons() {
    for gradient in [false, true] {
        let (mut app, _) = app_with_rect();
        open_create(&mut app, gradient);
        let ctx = frames(&mut app);
        let r = craft::ui::runtime::overlay::entry(&ctx, egui::Id::unique("hatch_dialog")).map(|entry| entry.rect).unwrap();
        // The screen is 1000 points high: the window keeps to its content.
        assert!(r.height() < 700.0, "gradient {gradient}: {r:?}");
    }
}

#[test]
fn the_dialog_draws_both_modes_and_tabs_and_stays_open() {
    let (mut app, _) = app_with_rect();
    // Opened by name with no state: create mode from the header.
    app.ui.dialog = Some("hatch".into());
    frames(&mut app);
    assert_eq!(app.ui.dialog.as_deref(), Some("hatch"));
    assert!(app.hatch_dlg.as_ref().is_some_and(|s| s.edit.is_empty()));
    if let Some(st) = app.hatch_dlg.as_mut() {
        st.fill.gradient = true;
    }
    frames(&mut app);
    assert_eq!(app.ui.dialog.as_deref(), Some("hatch"));
    let hx = app.session.execute("hatch", &json!({ "points": [[5, 5]] })).unwrap()["handle"].as_str().unwrap().to_string();
    let st = app.session.state().unwrap();
    app.hatch_dlg = edit_state(&st.doc, st.uid, vec![Handle::parse_hex(&hx).unwrap()]);
    frames(&mut app);
    assert_eq!(app.ui.dialog.as_deref(), Some("hatch"));
}

#[test]
fn ok_makes_the_hatch_and_closes() {
    let (mut app, _) = app_with_rect();
    open_create(&mut app, false);
    if let Some(st) = app.hatch_dlg.as_mut() {
        st.points.push([5.0, 5.0]);
    }
    assert!(ok(&mut app));
    assert_eq!(app.hatch_dlg, None);
    assert!(app.session.doc().unwrap().model.iter().any(|e| matches!(e.kind, cadcraft_doc::EntityKind::Hatch(_))));
}

#[test]
fn a_failed_ok_keeps_the_dialog_open_with_the_error() {
    let (mut app, r) = app_with_rect();
    open_create(&mut app, false);
    if let Some(st) = app.hatch_dlg.as_mut() {
        st.handles.push(r);
    }
    // The picked boundary is erased before OK.
    app.session.execute("erase", &json!({ "handles": [r.hex()] })).unwrap();
    let n = app.session.doc().unwrap().model.len();
    assert!(!ok(&mut app));
    let st = app.hatch_dlg.clone().unwrap();
    assert!(st.error.is_some_and(|e| !e.is_empty()));
    assert_eq!(app.session.doc().unwrap().model.len(), n, "drawing unchanged");
}

/// A user alias of HATCH typed alone opens the dialog as HATCH does, also with the Greek layout
/// active (ΚΡ is KR); with more on the line it goes to the engine with those inputs.
#[test]
fn a_lone_user_alias_of_hatch_opens_the_dialog() {
    let _aliases = crate::aliasdlg::lock_alias_store();
    let (mut app, _) = app_with_rect();
    app.session.execute("aliasedit", &json!({ "set": { "kr": "hatch", "gra": "gradient" } })).unwrap();
    for (typed, gradient) in [("kr", false), ("KR", false), ("ΚΡ", false), ("gra", true)] {
        app.ui.dialog = None;
        app.cmdline(typed);
        assert_eq!(app.ui.dialog.as_deref(), Some("hatch"), "{typed}");
        assert_eq!(app.hatch_dlg.clone().unwrap().fill.gradient, gradient, "{typed}");
        assert!(app.session.running.is_none(), "{typed}");
    }
    app.ui.dialog = None;
    app.cmdline("kr p ansi31");
    assert_eq!(app.ui.dialog, None, "the rest of the line goes to the engine");
    assert!(app.session.running.is_some());
    app.session.cancel();
    app.session.execute("aliasedit", &json!({ "remove": ["kr", "gra"] })).unwrap();
}

#[test]
fn typed_and_menu_hatch_open_the_dialog_but_dash_and_json_do_not() {
    let (mut app, _) = app_with_rect();
    app.cmdline("hatch");
    assert_eq!(app.ui.dialog.as_deref(), Some("hatch"));
    assert!(app.session.running.is_none());
    assert!(!app.hatch_dlg.clone().unwrap().fill.gradient);
    for (typed, gradient) in [("h", false), ("bh", false), ("gradient", true), ("gd", true)] {
        app.ui.dialog = None;
        app.cmdline(typed);
        assert_eq!(app.ui.dialog.as_deref(), Some("hatch"), "{typed}");
        assert_eq!(app.hatch_dlg.clone().unwrap().fill.gradient, gradient, "{typed}");
    }
    app.ui.dialog = None;
    app.start("hatch");
    assert_eq!(app.ui.dialog.as_deref(), Some("hatch"), "menu");
    // -HATCH: the command line.
    app.ui.dialog = None;
    app.cmdline("-hatch");
    assert_eq!(app.ui.dialog, None);
    assert!(app.session.prompt_text().contains("Pick internal point"), "{}", app.session.prompt_text());
    app.session.cancel();
    // JSON: runs, never opens.
    app.run("hatch", json!({ "points": [[5, 5]] })).unwrap();
    assert_eq!(app.ui.dialog, None);
    app.cmdline("hatch {\"points\": [[5, 5]]}");
    assert_eq!(app.ui.dialog, None);
    // HPDLGMODE 0: the command line.
    app.run("setvar", json!({ "name": "HPDLGMODE", "value": 0 })).unwrap();
    app.cmdline("hatch");
    assert_eq!(app.ui.dialog, None);
    assert!(app.session.running.is_some());
}

#[test]
fn hatchedit_opens_edit_mode_on_the_selection_or_asks_for_a_hatch() {
    let (mut app, _) = app_with_rect();
    let hx = app.session.execute("hatch", &json!({ "points": [[5, 5]] })).unwrap()["handle"].as_str().unwrap().to_string();
    let h = Handle::parse_hex(&hx).unwrap();
    // Nothing selected: pick one first.
    app.cmdline("hatchedit");
    assert_eq!(app.ui.dialog, None);
    assert!(app.session.prompt_text().contains("Select hatch object"), "{}", app.session.prompt_text());
    app.session.input(cadcraft_engine::Input::Pick(vec![h])).unwrap();
    resume(&mut app);
    assert_eq!(app.ui.dialog.as_deref(), Some("hatch"));
    assert_eq!(app.hatch_dlg.clone().unwrap().edit, vec![h]);
    // Selected (right-click Hatch Edit, typed HE), also with HPDLGMODE 0.
    app.ui.dialog = None;
    app.hatch_dlg = None;
    app.run("setvar", json!({ "name": "HPDLGMODE", "value": 0 })).unwrap();
    app.session.set_selection(vec![h]);
    app.start("he");
    assert_eq!(app.ui.dialog.as_deref(), Some("hatch"));
    // OK applies the change.
    if let Some(st) = app.hatch_dlg.as_mut() {
        st.fill.pattern = "BRICK".into();
    }
    assert!(ok(&mut app));
    let d = app.session.doc().unwrap();
    assert!(matches!(&d.entity(h).unwrap().kind, cadcraft_doc::EntityKind::Hatch(x) if x.pattern == "BRICK"));
    // -HATCHEDIT: the command line (the window, not `ok`, closes the dialog).
    app.ui.dialog = None;
    app.cmdline("-hatchedit");
    assert_eq!(app.ui.dialog, None);
    assert!(app.session.running.is_some());
}

#[test]
fn edit_mode_on_an_out_of_range_hatch_changes_nothing_by_itself() {
    let (mut app, _) = app_with_rect();
    let hx =
        app.session.execute("hatch", &json!({ "points": [[5, 5]], "scale": 5.0e6, "angle": 400 })).unwrap()["handle"].as_str().unwrap().to_string();
    app.session.set_selection(vec![Handle::parse_hex(&hx).unwrap()]);
    open_edit(&mut app);
    frames(&mut app);
    assert_eq!(app.ui.dialog.as_deref(), Some("hatch"));
    assert_eq!(app.hatch_dlg.as_ref().and_then(ok_call), None, "the widgets must not clamp the hatch's own values");
}

#[test]
fn switching_to_a_layout_drops_the_picks() {
    let (mut app, r) = app_with_rect();
    open_create(&mut app, false);
    start_pick(&mut app, PickMode::Objects);
    app.session.input(cadcraft_engine::Input::Pick(vec![r])).unwrap();
    app.session.input(cadcraft_engine::Input::Enter).unwrap();
    app.run("layout", json!({ "option": "set", "name": "Layout1" })).unwrap();
    resume(&mut app);
    assert_eq!((app.ui.dialog.clone(), app.hatch_dlg.clone()), (None, None), "model-space picks never hatch a layout");
    // An open dialog closes too.
    app.run("layout", json!({ "option": "set", "name": "Model" })).unwrap();
    open_create(&mut app, false);
    app.run("layout", json!({ "option": "set", "name": "Layout1" })).unwrap();
    frames(&mut app);
    assert_eq!(app.hatch_dlg, None);
}

#[test]
fn a_gradient_hatch_offers_the_current_pattern_on_the_pattern_tab() {
    let (mut s, _) = session_with_rect();
    let h = s.execute("gradient", &json!({ "points": [[5, 5]] })).unwrap()["handle"].as_str().unwrap().to_string();
    let h = Handle::parse_hex(&h).unwrap();
    let mut st = edit_state(s.doc().unwrap(), 1, vec![h]).unwrap();
    assert_eq!(st.fill.pattern, "ANSI31", "HPNAME, not the gradient's SOLID");
    st.fill.gradient = false;
    let (cmd, p) = ok_call(&st).unwrap();
    s.execute(cmd, &p).unwrap();
    match &s.doc().unwrap().entity(h).unwrap().kind {
        cadcraft_doc::EntityKind::Hatch(x) => assert!(x.gradient.is_none() && x.pattern == "ANSI31"),
        k => panic!("{k:?}"),
    }
}

/// Edit mode opens on the selected hatches. A selected hatch on a layer frozen in the active
/// viewport is not drawn there, so it is not one of them and the command asks for a hatch.
#[test]
fn edit_mode_leaves_out_a_selected_hatch_the_viewport_does_not_draw() {
    let (mut app, _) = app_with_rect();
    let hx = app.session.execute("hatch", &json!({ "points": [[5, 5]] })).unwrap()["handle"].as_str().unwrap().to_string();
    let hatch = Handle::parse_hex(&hx).unwrap();
    app.session.execute("layer.new", &json!({ "name": "Hidden" })).unwrap();
    app.session.execute("properties.set", &json!({ "handles": [hx], "layer": "Hidden" })).unwrap();
    app.session.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
    let made = app.session.execute("mview", &json!({ "count": 2, "p1": [20, 20], "p2": [220, 120] })).unwrap();
    let viewport = |i: usize| made["viewports"][i].as_str().unwrap().to_string();
    let (a, b) = (viewport(0), viewport(1));
    app.session.execute("vplayer", &json!({ "handles": [a], "freeze": ["Hidden"] })).unwrap();

    // Through the viewport that draws the hatch, edit mode opens on it.
    app.session.execute("mspace", &json!({ "handle": b })).unwrap();
    app.session.set_selection(vec![hatch]);
    open_edit(&mut app);
    assert_eq!(app.ui.dialog.as_deref(), Some("hatch"));
    assert_eq!(app.hatch_dlg.as_ref().map(|d| d.edit.clone()), Some(vec![hatch]));

    // Through the viewport that freezes its layer there is no hatch to edit yet.
    (app.ui.dialog, app.hatch_dlg) = (None, None);
    app.session.execute("mspace", &json!({ "handle": a })).unwrap();
    app.session.set_selection(vec![hatch]);
    open_edit(&mut app);
    assert_eq!(app.ui.dialog, None, "no dialog: the command asks for a hatch first");
    assert_eq!(app.hatch_dlg.as_ref().map(|d| d.edit.clone()), Some(Vec::new()), "a hatch the viewport does not draw must not be edited");
    assert!(app.session.running.is_some(), "HATCHPICK must be asking for a hatch");
}

#[test]
fn captured_tile_keeps_l_segments_and_excludes_outside_line() {
    use cadcraft_doc::{Common, Line};
    use cadcraft_engine::geom::Vec3;
    let mut app = CadApp::new(Session::new(), Services::default());
    for (a, b) in [([32., 42.], [32., 46.]), ([35., 42.], [32., 42.]), ([50., 60.], [57., 60.])] {
        app.session
            .doc_mut()
            .unwrap()
            .add(&Space::Model, Common::default(), EntityKind::Line(Line { a: Vec3::new(a[0], a[1], 0.), b: Vec3::new(b[0], b[1], 0.) }))
            .unwrap();
    }
    open_create(&mut app, false);
    app.hatch_dlg.as_mut().unwrap().capture_tile = true;
    start_pick(&mut app, PickMode::TileRect);
    for point in [Vec2::new(40., 50.), Vec2::new(30., 40.)] {
        app.session.input(cadcraft_engine::Input::Point(point)).unwrap();
    }
    resume(&mut app);
    let (_, text) = app.hatch_dlg.as_ref().unwrap().custom.as_ref().unwrap().encode().unwrap();
    assert!(text.contains(",3,-7"), "horizontal L segment must repeat every 10 units: {text}");
    assert!(text.contains(",4,-6"), "vertical L segment must repeat every 10 units: {text}");
    assert!(!text.contains(",7,-3"), "outside segment must be excluded");
    let rect = app.session.execute("rectang", &json!({"p1":[0,0],"p2":[30,20]})).unwrap();
    app.hatch_dlg.as_mut().unwrap().handles.push(Handle::parse_hex(rect["handle"].as_str().unwrap()).unwrap());
    assert!(ok(&mut app));
    let d = app.session.doc().unwrap();
    let reopened = cadcraft_io::read_dxf(cadcraft_io::write_dxf(d).as_bytes()).unwrap();
    for drawing in [d, &reopened] {
        let handle = drawing.model.iter().find(|e| matches!(e.kind, EntityKind::Hatch(_))).unwrap().handle;
        let list = cadcraft_render::build(drawing, &Space::Model, &Default::default());
        let segments: Vec<_> = list
            .prims
            .iter()
            .filter(|p| p.handle == handle && p.kind == cadcraft_render::Kind::Polyline)
            .map(|p| &list.verts[p.start as usize..(p.start + p.len) as usize])
            .collect();
        assert_eq!(segments.len(), 12, "two segments in each of six tiles: {segments:?}");
        for x in [2., 12., 22.] {
            for y in [2., 12.] {
                let corner = Vec2::new(x, y);
                for tip in [corner + Vec2::new(3., 0.), corner + Vec2::new(0., 4.)] {
                    assert!(
                        segments.iter().any(|s| s.len() == 2
                            && ((s[0].dist(corner) < 1e-7 && s[1].dist(tip) < 1e-7) || (s[1].dist(corner) < 1e-7 && s[0].dist(tip) < 1e-7))),
                        "missing {corner:?} to {tip:?}: {segments:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn tile_corners_do_not_require_closed_boundaries() {
    let mut app = CadApp::new(Session::new(), Services::default());
    open_create(&mut app, false);
    start_pick(&mut app, PickMode::TileRect);
    app.session.input(cadcraft_engine::Input::Enter).unwrap();
    assert!(app.session.prompt_text().contains("first corner"));
    app.session.input(cadcraft_engine::Input::Point(Vec2::new(20.0, 30.0))).unwrap();
    app.session.input(cadcraft_engine::Input::Enter).unwrap();
    assert!(app.session.prompt_text().contains("opposite corner"));
    app.session.cmdline("Undo").unwrap();
    assert!(app.session.prompt_text().contains("first corner"));
    app.session.input(cadcraft_engine::Input::Point(Vec2::new(20.0, 30.0))).unwrap();
    app.session.input(cadcraft_engine::Input::Point(Vec2::new(40.0, 50.0))).unwrap();
    assert!(app.session.running.is_none());
    assert_eq!(app.session.hatch_picks.as_ref().unwrap().points.len(), 2);
}

#[test]
fn a_custom_hatch_created_in_the_dialog_stores_its_line_families() {
    let (mut app, boundary) = app_with_rect();
    open_create(&mut app, false);
    let state = app.hatch_dlg.as_mut().unwrap();
    state.handles.push(boundary);
    state.custom = Some(CustomPattern {
        name: "DIEVART_TEST_HATCH".into(),
        families: vec![PatternFamily::default(), PatternFamily { angle: 90.0, spacing: 3.0, dashes: "2 -1".into(), ..Default::default() }],
    });
    assert!(ok(&mut app));
    let drawing = app.session.doc().unwrap();
    let hatch = drawing.model.iter().find_map(|e| if let EntityKind::Hatch(hatch) = &e.kind { Some(hatch) } else { None }).unwrap();
    assert_eq!(hatch.pattern, "DIEVART_TEST_HATCH");
    assert_eq!(hatch.pattern_lines.len(), 2);
    let expected = hatch.pattern_lines.clone();
    let prefs = app.prefs_json();
    let mut restarted = CadApp::new(Session::new(), Services::default());
    // Replace the in-memory definition so success requires reading the saved families.
    restarted.session.execute("hatch.patterns", &json!({"text":"*DIEVART_TEST_HATCH, temporary\n0,0,0,0,7\n"})).unwrap();
    restarted.load_prefs(&prefs);
    let restored = cadcraft_engine::pattern_choices().into_iter().find(|p| p.name == hatch.pattern).unwrap();
    assert_eq!(restored.lines, expected);
    assert_ne!(available_name(&hatch.pattern), hatch.pattern);
    assert_eq!(restarted.ui.hatch_patterns, app.ui.hatch_patterns);
    // An older DXF has an embedded definition, even on a machine without the author's preferences.
    let dxf = cadcraft_io::write_dxf(drawing).replace("DIEVART_TEST_HATCH", "OLDER_EMBEDDED_TEST");
    let reopened = cadcraft_io::read_dxf(dxf.as_bytes()).unwrap();
    create_state(&reopened, 99, false);
    let embedded = cadcraft_engine::pattern_choices().into_iter().find(|p| p.name == "OLDER_EMBEDDED_TEST").unwrap();
    assert_eq!(embedded.lines.len(), expected.len());
}

#[test]
fn escape_closes_the_dialog_as_cancel_does() {
    let (mut app, _) = app_with_rect();
    open_create(&mut app, false);
    let ctx = egui::Context::default();
    crate::framework::install_headless(&ctx);
    let mut open = true;
    let esc = egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
    let mut out = ctx.run_ui(egui::RawInput { events: vec![esc], ..Default::default() }, |ui| dialog(&mut app, ui.ctx(), &mut open));
    out.textures_delta.clear();
    assert!(!open && app.hatch_dlg.is_none());
}

#[test]
fn stone_tile_excludes_skewed_frame_and_repeats_open_and_closed_polylines() {
    use cadcraft_doc::{Common, LwPolyline};
    use cadcraft_geom::PolyVertex;
    let mut app = CadApp::new(Session::new(), Services::default());
    let u = Vec2::new(700., 0.35);
    let v = Vec2::new(0., 700.);
    let stone = [Vec2::new(111.23, 161.71), Vec2::new(132.01, 158.33), Vec2::new(120.57, 147.83)];
    let joint = [Vec2::new(0., 611.31), Vec2::new(21.49, 621.15), Vec2::new(66.21, 615.19)];
    for (points, closed) in [(&[Vec2::ZERO, u, u + v, v][..], true), (&stone[..], true), (&joint[..], false)] {
        let poly =
            LwPolyline { vertices: points.iter().copied().map(PolyVertex::new).collect(), closed, const_width: 0., elevation: 0., plinegen: false };
        app.session.doc_mut().unwrap().add(&Space::Model, Common::default(), EntityKind::LwPolyline(poly)).unwrap();
    }
    let custom = capture_draft(&mut app, u + v, Vec2::ZERO).unwrap();
    assert_eq!(custom.families.len(), 5);
    open_create(&mut app, false);
    let rect = app.session.execute("rectang", &json!({"p1":[0,0],"p2":[1400,700]})).unwrap();
    let state = app.hatch_dlg.as_mut().unwrap();
    state.custom = Some(custom);
    state.handles.push(Handle::parse_hex(rect["handle"].as_str().unwrap()).unwrap());
    assert!(ok(&mut app));
    let drawing = cadcraft_io::read_dxf(cadcraft_io::write_dxf(app.session.doc().unwrap()).as_bytes()).unwrap();
    let handle = drawing.model.iter().find(|e| matches!(e.kind, EntityKind::Hatch(_))).unwrap().handle;
    let list = cadcraft_render::build(&drawing, &Space::Model, &Default::default());
    let runs: Vec<_> = list
        .prims
        .iter()
        .filter(|p| p.handle == handle && p.kind == cadcraft_render::Kind::Polyline)
        .map(|p| &list.verts[p.start as usize..(p.start + p.len) as usize])
        .collect();
    for offset in [Vec2::ZERO, u] {
        for (a, b) in [(stone[0], stone[1]), (stone[1], stone[2]), (stone[2], stone[0]), (joint[0], joint[1]), (joint[1], joint[2])] {
            let (a, b) = (a + offset, b + offset);
            assert!(
                runs.iter().any(|s| s.len() == 2 && ((s[0].dist(a) < 0.25 && s[1].dist(b) < 0.25) || (s[1].dist(a) < 0.25 && s[0].dist(b) < 0.25))),
                "missing {a:?} to {b:?}"
            );
        }
    }
}

#[test]
fn crossed_four_corner_polyline_is_part_of_the_motif() {
    use cadcraft_doc::{Common, LwPolyline};
    use cadcraft_geom::PolyVertex;
    let mut app = CadApp::new(Session::new(), Services::default());
    let corners = [Vec2::ZERO, Vec2::new(10., 10.), Vec2::new(0., 10.), Vec2::new(10., 0.)];
    let poly =
        LwPolyline { vertices: corners.into_iter().map(PolyVertex::new).collect(), closed: true, const_width: 0., elevation: 0., plinegen: false };
    app.session.doc_mut().unwrap().add(&Space::Model, Common::default(), EntityKind::LwPolyline(poly)).unwrap();
    let custom = capture_draft(&mut app, Vec2::ZERO, corners[1]).unwrap();
    assert_eq!(custom.families.len(), 4);
}

#[test]
fn shallow_captured_edge_repeats_over_a_hundred_by_a_hundred_tiles() {
    let mut app = CadApp::new(Session::new(), Services::default());
    let tile = 10.;
    let a = Vec2::new(0., 2.);
    let b = a + Vec2::new(2047., 1.) * (tile / 2048.);
    app.session.execute("line", &json!({"points":[[a.x,a.y],[b.x,b.y]]})).unwrap();
    let capture = app.session.execute("hatch.capture", &json!({"first":[0,0],"second":[tile,tile],"name":"SHALLOW_CAPTURE_TEST"})).unwrap();
    let text = &capture["patternText"];
    let r = app.session.execute("rectang", &json!({"p1":[0,0],"p2":[1000,1000]})).unwrap();
    app.session.execute("hatch", &json!({"handles":[r["handle"]],"pattern":"SHALLOW_CAPTURE_TEST","patternText":text})).unwrap();
    let d = app.session.doc().unwrap();
    let h = d.model.iter().find(|e| matches!(e.kind, EntityKind::Hatch(_))).unwrap().handle;
    let list = cadcraft_render::build(d, &Space::Model, &Default::default());
    let runs = list.prims.iter().filter(|p| p.handle == h && p.kind == cadcraft_render::Kind::Polyline);
    let full = runs
        .filter(|p| {
            let seg = &list.verts[p.start as usize..(p.start + p.len) as usize];
            seg.len() == 2 && (seg[0].dist(seg[1]) - a.dist(b)).abs() < 1e-6
        })
        .count();
    assert_eq!(full, 10000);
}

#[test]
fn save_pattern_without_applying_it_then_use_it_in_a_new_drawing() {
    let mut app = CadApp::new(Session::new(), Services::default());
    open_create(&mut app, false);
    app.hatch_dlg.as_mut().unwrap().custom = Some(CustomPattern { name: "UNAPPLIED_TILE_TEST".into(), families: vec![PatternFamily::default()] });
    save_pattern(&mut app);
    let st = app.hatch_dlg.as_ref().unwrap();
    assert_eq!(st.fill.pattern, "UNAPPLIED_TILE_TEST");
    assert!(st.custom.is_none() && st.error.is_none() && app.session.doc().unwrap().model.iter().next().is_none());
    let (mut reopened, boundary) = app_with_rect();
    reopened.load_prefs(&app.prefs_json());
    open_create(&mut reopened, false);
    let st = reopened.hatch_dlg.as_mut().unwrap();
    st.fill.pattern = cadcraft_engine::pattern_choices().into_iter().find(|p| p.name == "UNAPPLIED_TILE_TEST").unwrap().name;
    st.handles.push(boundary);
    assert!(ok(&mut reopened));
    assert!(
        reopened
            .session
            .doc()
            .unwrap()
            .model
            .iter()
            .any(|e| matches!(&e.kind, EntityKind::Hatch(h) if h.pattern=="UNAPPLIED_TILE_TEST" && h.pattern_lines.len()==1))
    );
}

#[test]
fn gallery_filters_by_description_and_selects_the_pattern_in_list_view() {
    use egui_kittest::{Harness, kittest::Queryable};
    let mut session = Session::new();
    session.execute("hatch.patterns", &json!({"text":"*GALLERY_TEST, Quarry sample\n0,0,0,0,1\n"})).unwrap();
    let mut h = Harness::builder().with_context_setup(crate::framework::install_headless).with_size(egui::vec2(360., 420.)).build_ui_state(
        |ui, selected: &mut String| {
            if let Some(name) = crate::palettes::patterns::manager(ui, selected, &cadcraft_engine::pattern_choices()) {
                *selected = name;
            }
        },
        String::new(),
    );
    h.get_by_label("Filter").click();
    h.run_steps(3);
    h.get(egui_kittest::kittest::by().role(egui::accesskit::Role::TextInput).predicate(|node| !node.is_hidden())).click();
    h.run_steps(2);
    h.get(egui_kittest::kittest::by().role(egui::accesskit::Role::TextInput).predicate(|node| !node.is_hidden())).type_text("quarry");
    h.run_steps(3);
    assert!(h.query_by_label("ANSI31").is_none());
    h.get_by_role(egui::accesskit::Role::ComboBox).click();
    h.run_steps(3);
    h.get_by_label("List").click();
    h.run_steps(3);
    h.get_by_label("GALLERY_TEST").click();
    h.run_steps(3);
    assert_eq!(h.state(), "GALLERY_TEST");
}

#[test]
fn same_name_in_two_drawings_uses_the_active_drawings_geometry() {
    let name = "SHARED_DXF_NAME_TEST";
    let make = |spacing| {
        let (mut app, boundary) = app_with_rect();
        app.run("hatch", json!({"handles":[boundary.hex()],"pattern":name,"patternText":format!("*{name}, local\n0,0,0,0,{spacing}\n")})).unwrap();
        let reopened = cadcraft_io::read_dxf(cadcraft_io::write_dxf(app.session.doc().unwrap()).as_bytes()).unwrap();
        app.session.open_drawing(reopened, "Reopened", None);
        (app, boundary, spacing)
    };
    let first = make(3);
    let second = make(7);
    for (mut app, boundary, spacing) in [first, second] {
        open_create(&mut app, false);
        let st = app.hatch_dlg.as_mut().unwrap();
        let choice = st.choices.iter().find(|c| c.name == name).unwrap();
        assert_eq!(choice.lines[0].delta.1, f64::from(spacing));
        st.fill.pattern = name.into();
        st.handles.push(boundary);
        assert!(ok(&mut app));
        let drawing = app.session.doc().unwrap();
        let hatches: Vec<_> = drawing
            .model
            .iter()
            .filter_map(|e| match &e.kind {
                EntityKind::Hatch(h) => Some(h),
                _ => None,
            })
            .collect();
        assert_eq!(hatches.len(), 2);
        assert!(hatches.iter().all(|h| h.pattern_lines[0].delta.1 == f64::from(spacing)));
    }
}

#[test]
fn aligned_sparse_marks_still_get_a_visible_swatch() {
    let family = cadcraft_doc::library::PatternLine { angle: 0., origin: (70., 0.), delta: (100., 1.), dashes: vec![1., -99.], file: None };
    assert!(!cadcraft_render::pattern_swatch(&[family], 1.).is_empty());
}

#[test]
fn capture_refuses_a_polyline_with_a_segment_lost_to_rounding() {
    use cadcraft_doc::{Common, LwPolyline};
    use cadcraft_geom::PolyVertex;
    let mut app = CadApp::new(Session::new(), Services::default());
    let vertices = [Vec2::new(1., 1.), Vec2::new(1.001, 1.), Vec2::new(8., 6.)].into_iter().map(PolyVertex::new).collect();
    let poly = LwPolyline { vertices, closed: false, const_width: 0., elevation: 0., plinegen: false };
    app.session.doc_mut().unwrap().add(&Space::Model, Common::default(), EntityKind::LwPolyline(poly)).unwrap();
    assert_eq!(
        capture_draft(&mut app, Vec2::ZERO, Vec2::new(10., 10.)).unwrap_err(),
        crate::tl!("A segment is too small for the tile capture precision.")
    );
}

#[test]
fn applying_a_just_saved_pattern_uses_its_new_spacing() {
    let (mut app, boundary) = app_with_rect();
    let name = "SAVED_OVER_EMBEDDED_TEST";
    let old = app.run("hatch", json!({"handles":[boundary.hex()], "pattern":name, "patternText":format!("*{name}, old\n0,0,0,0,3\n")})).unwrap();
    let old = Handle::parse_hex(old["handle"].as_str().unwrap()).unwrap();
    open_create(&mut app, false);
    let st = app.hatch_dlg.as_mut().unwrap();
    st.handles.push(boundary);
    st.custom = Some(CustomPattern { name: name.into(), families: vec![PatternFamily { spacing: 7., ..Default::default() }] });
    save_pattern(&mut app);
    assert!(app.hatch_dlg.as_ref().unwrap().custom.is_none());
    assert!(ok(&mut app));
    let drawing = app.session.doc().unwrap();
    let hatches: Vec<_> = drawing
        .model
        .iter()
        .filter_map(|e| match &e.kind {
            EntityKind::Hatch(h) if h.pattern == name => Some((e.handle, h.pattern_lines[0].delta.1)),
            _ => None,
        })
        .collect();
    assert_eq!(hatches.len(), 2);
    assert!(hatches.contains(&(old, 3.)));
    assert!(hatches.iter().any(|(handle, spacing)| *handle != old && *spacing == 7.));
}

#[test]
fn reserved_user_hatch_cannot_be_shadowed_by_a_custom_pattern() {
    use cadcraft_doc::library::is_user_pattern;
    let (mut app, boundary) = app_with_rect();
    let reserved = "_uSeR";
    let ordinary = "RESERVED_NAME_CONTROL";
    let draft = CustomPattern { name: reserved.into(), families: vec![PatternFamily::default()] };
    assert!(draft.encode().is_none());
    assert!(app.run("hatch.capture", json!({"first":[0,0], "second":[10,10], "name":reserved})).is_err());

    let source = format!("*{reserved}, collision\n0,0,0,0,13\n*{ordinary}, named\n30,0,0,0,7\n");
    let registered = app.run("hatch.patterns", json!({"text":source})).unwrap();
    assert_eq!(registered["added"], json!([ordinary]));
    assert!(!registered["warnings"].as_array().unwrap().is_empty());

    app.session.cmdline("(command \"_.hatch\" \"_u\" 45 100 \"_y\" \"_l\" \"\")").unwrap();
    app.run("hatch", json!({"handles":[boundary.hex()], "pattern":ordinary})).unwrap();
    let drawing = app.session.doc().unwrap();
    let hatch = |name: &str| {
        drawing
            .model
            .iter()
            .find_map(|e| match &e.kind {
                EntityKind::Hatch(h) if h.pattern.eq_ignore_ascii_case(name) => Some(h),
                _ => None,
            })
            .unwrap()
    };
    let native = hatch(reserved);
    assert_eq!(native.pattern_lines, cadcraft_doc::library::user_defined_lines(true));
    assert_eq!(native.scale, 100.);
    assert_eq!(hatch(ordinary).pattern_lines[0].delta.1, 7.);
    cadcraft_engine::register_drawing_patterns(drawing);
    assert!(!cadcraft_engine::pattern_choices_in(drawing).iter().any(|p| is_user_pattern(&p.name)));
    assert!(!cadcraft_engine::pattern_choices().iter().any(|p| is_user_pattern(&p.name)));
}
