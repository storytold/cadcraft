//! FILLET and CHAMFER options at the command line: Trim, Multiple, Undo, and CHAMFER's Angle,
//! mEthod and Polyline.

use std::f64::consts::PI;

use cadcraft_engine::Session;
use cadcraft_engine::doc::{Arc, Ellipse, EntityKind, Line, LwPolyline, RayLine};
use cadcraft_engine::geom::{PolyVertex, Vec2, Vec3, bulge_to_arc};
use serde_json::json;

type Seg = ((f64, f64), (f64, f64));

fn r(v: f64) -> f64 {
    (v * 1e6).round() / 1e6
}

/// Every line with its ends in a fixed order (rounded), sorted.
fn lines(s: &Session) -> Vec<Seg> {
    let mut v: Vec<Seg> = s
        .doc()
        .unwrap()
        .model
        .iter()
        .filter_map(|e| if let EntityKind::Line(l) = &e.kind { Some(((r(l.a.x), r(l.a.y)), (r(l.b.x), r(l.b.y)))) } else { None })
        .map(|(a, b)| if (a.0, a.1) <= (b.0, b.1) { (a, b) } else { (b, a) })
        .collect();
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    v
}

fn arcs(s: &Session) -> usize {
    s.doc().unwrap().model.iter().filter(|e| matches!(e.kind, EntityKind::Arc(_))).count()
}

/// A horizontal line through a vertical one, crossing at (10,0); with `top`, a second horizontal
/// line crossing the vertical one at (10,10).
fn corner(top: bool) -> Session {
    let mut s = Session::new();
    let mut ls = vec!["0,0 12,0", "10,-2 10,12"];
    if top {
        ls.push("0,10 12,10");
    }
    for l in ls {
        s.cmdline(&format!("LINE {l}")).unwrap();
        s.cmdline("").unwrap();
    }
    s
}

/// #4493: the lengths FILLET, CHAMFER and OFFSET remember are shown in the drawing's units (LUNITS and LUPREC).
#[test]
fn remembered_lengths_are_shown_in_the_drawings_units() {
    let mut s = Session::new();
    for (name, value) in [("LUNITS", 4), ("LUPREC", 4), ("CHAMMODE", 0)] {
        s.execute("setvar", &json!({ "name": name, "value": value })).unwrap();
    }
    let header = &mut s.doc_mut().unwrap().header;
    for name in ["FILLETRAD", "CHAMFERA", "CHAMFERB", "CHAMFERC", "OFFSETDIST"] {
        header.set_f64(name, 13.375);
    }
    // What each shows when it starts, then the default it offers.
    for (script, line, prompt) in [
        ("FILLET R\n", "Radius = ", "Specify fillet radius"),
        ("CHAMFER D\n", "Dist1 = ", "Specify first chamfer distance"),
        ("CHAMFER A\n", "Dist1 = ", "Specify chamfer length on the first line"),
        ("CHAMFER\n", "Length = ", "Select first line"),
        ("OFFSET\n", "", "Specify offset distance"),
    ] {
        s.log.clear();
        s.script(script).unwrap();
        let (text, feet) = (s.prompt_text(), "1'-1 3/8\"");
        assert!(text.contains(prompt), "{script}: {text}");
        assert!(prompt.starts_with("Select") || text.contains(feet), "{script}: {text}");
        assert!(line.is_empty() || s.log.iter().any(|l| l.contains(&format!("{line}{feet}"))), "{script}: {:?}", s.log);
        s.cancel();
    }
}

#[test]
fn fillet_reports_current_settings_before_the_first_pick() {
    let mut s = Session::new();
    for (name, value) in [("LUNITS", 2), ("LUPREC", 4), ("TRIMMODE", 1)] {
        s.execute("setvar", &json!({ "name": name, "value": value })).unwrap();
    }
    s.doc_mut().unwrap().header.set_f64("FILLETRAD", 25.125);
    s.cmdline("FILLET").unwrap();
    assert!(s.log.iter().any(|l| l.contains("Mode = TRIM, Radius = 25.125")));
    let before = s.log.len();
    s.cmdline("R").unwrap();
    s.cmdline("50.25").unwrap();
    assert!(s.log[before..].iter().any(|l| l.contains("Mode = TRIM, Radius = 50.25")));
    assert!(s.prompt_text().contains("Select first object"));
    let before = s.log.len();
    s.cmdline("T").unwrap();
    s.cmdline("N").unwrap();
    assert!(s.log[before..].iter().any(|l| l.contains("Mode = NOTRIM, Radius = 50.25")));
    assert!(s.prompt_text().contains("Select first object"));
    assert!(s.doc().unwrap().model.is_empty());
    s.cancel();
}

#[test]
fn corner_preview_follows_the_picked_side_and_matches_the_second_click() {
    for command in ["FILLET R 1", "CHAMFER D 2 1", "CHAMFER A 1 45"] {
        let mut s = corner(false);
        s.script(&format!("{command} 10,5\n")).unwrap();
        let before = s.state().unwrap().doc.clone();
        let selected = s.state().unwrap().selection.clone();
        let depth = s.state().unwrap().undo.len();

        // The second line crosses the first at (10, 0). Moving across that point
        // changes which side of the horizontal line the new corner joins.
        let left = s.preview(Vec2::new(5.0, 0.0));
        let right = s.preview(Vec2::new(11.5, 0.0));
        let connects = |k: &EntityKind, side: f64| match k {
            EntityKind::Arc(a) => (a.center.x - 10.0) * side > 0.0 && a.center.y > 0.0,
            EntityKind::Line(l) => (l.b.x - l.a.x) * side > 0.0 && l.a.y > l.b.y,
            _ => false,
        };
        assert!(left.iter().any(|e| connects(&e.kind, -1.0)), "{command}");
        assert!(right.iter().any(|e| connects(&e.kind, 1.0)), "{command}");
        assert!(s.preview(Vec2::new(40.0, 40.0)).is_empty());
        assert!(std::sync::Arc::ptr_eq(&before, &s.state().unwrap().doc));
        assert_eq!(s.state().unwrap().selection, selected);
        assert_eq!(s.state().unwrap().undo.len(), depth);

        s.cmdline("11.5,0").unwrap();
        assert!(s.running.is_none());
        let drawn = &s.doc().unwrap().model;
        assert_eq!(right.len(), drawn.len());
        assert!(right.iter().all(|e| drawn.iter().any(|after| after.kind == e.kind)), "{command}");
        assert!(s.preview(Vec2::new(5.0, 0.0)).is_empty());
    }
}

#[test]
fn corner_preview_respects_no_trim_and_stops_for_options_or_cancel() {
    let mut s = corner(false);
    let original = lines(&s);
    let pos = Vec2::new(5.0, 0.0);
    s.script("FILLET T N R 1\n").unwrap();
    assert!(s.preview(pos).is_empty(), "still choosing the first object");
    s.cmdline("10,5").unwrap();
    let preview = s.preview(pos);
    assert_eq!(preview.len(), 1);
    assert!(matches!(preview[0].kind, EntityKind::Arc(_)));
    s.cmdline("R").unwrap();
    assert!(s.preview(pos).is_empty(), "the cursor is not a second pick at the radius prompt");
    s.cmdline("2").unwrap();
    let next = s.preview(pos);
    assert!(matches!(&next[0].kind, EntityKind::Arc(a) if r(a.radius) == 2.0));
    s.cancel();
    assert!(s.preview(pos).is_empty());
    assert_eq!(lines(&s), original);
    assert_eq!(arcs(&s), 0);
}

#[test]
fn corner_preview_clears_between_multiple_picks_and_rejects_parallel_chamfers() {
    let mut s = corner(true);
    s.script("CHAMFER T N D 1 1 M 5,0\n").unwrap();
    let second = Vec2::new(10.0, 5.0);
    assert!(s.preview(Vec2::new(5.0, 10.0)).is_empty());
    assert!(s.preview(Vec2::new(6.0, 0.0)).is_empty());
    let lower = s.preview(second);
    assert!(matches!(lower.as_slice(), [e] if matches!(&e.kind, EntityKind::Line(l) if l.b.y == 1.0)));
    s.cmdline("10,5").unwrap();
    assert!(s.running.is_some());
    assert!(s.preview(second).is_empty());
    s.cmdline("5,10").unwrap();
    let upper = s.preview(second);
    assert!(matches!(upper.as_slice(), [e] if matches!(&e.kind, EntityKind::Line(l) if l.b.y == 9.0)));
}

#[test]
fn corner_preview_of_parallel_paper_lines_uses_their_gap_and_ignores_model_picks() {
    let mut s = corner(true);
    s.execute("layout.set", &json!({"name": "Layout1"})).unwrap();
    s.script("LINE 0,0 10,0\n\nLINE 0,4 8,4\n\nFILLET R 1 9,0\n").unwrap();
    assert!(s.preview(Vec2::new(10.0, 10.0)).is_empty());
    let preview = s.preview(Vec2::new(7.0, 4.0));
    assert!(preview.iter().any(|e| matches!(&e.kind, EntityKind::Arc(a) if r(a.radius) == 2.0)));
    s.cmdline("7,4").unwrap();
    let sheet = s.doc().unwrap().layout("Layout1").unwrap();
    assert!(preview.iter().all(|e| sheet.entities.iter().any(|actual| actual.kind == e.kind)));
    assert_eq!(arcs(&s), 0);
}

#[test]
fn corner_preview_can_join_two_segments_of_one_polyline_but_not_on_a_locked_layer() {
    let mut s = Session::new();
    s.cmdline("PLINE 0,0 10,0 10,10").unwrap();
    s.cmdline("").unwrap();
    s.script("FILLET R 2 5,0\n").unwrap();
    let pos = Vec2::new(10.0, 5.0);
    let preview = s.preview(pos);
    let [e] = preview.as_slice() else { panic!("expected a single rounded polyline") };
    assert!(matches!(&e.kind, EntityKind::LwPolyline(pl) if pl.vertices.iter().any(|v| v.bulge != 0.0)));
    s.doc_mut().unwrap().layer_mut("0").unwrap().locked = true;
    assert!(s.preview(pos).is_empty());
    s.doc_mut().unwrap().layer_mut("0").unwrap().locked = false;
    s.cmdline("10,5").unwrap();
    assert_eq!(e.kind, EntityKind::LwPolyline(only_polyline(&s)));
}

#[test]
fn fillet_no_trim_keeps_the_lines() {
    let mut s = corner(false);
    s.script("FILLET T N R 1 5,0 10,5\n").unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert_eq!(lines(&s), vec![((0.0, 0.0), (12.0, 0.0)), ((10.0, -2.0), (10.0, 12.0))]);
    assert_eq!(arcs(&s), 1);
    // The mode is remembered (TRIMMODE) and Trim switches it back.
    assert_eq!(s.doc().unwrap().header.i64("TRIMMODE", 1), 0);
    s.script("FILLET T T R 0 5,0 10,5\n").unwrap();
    assert_eq!(lines(&s), vec![((0.0, 0.0), (10.0, 0.0)), ((10.0, 0.0), (10.0, 12.0))]);
}

#[test]
fn fillet_multiple_and_undo() {
    let mut s = corner(true);
    // Two corners in one command; Undo takes the second back, Enter ends.
    s.script("FILLET M 5,0 10,5 5,10 10,5 U\n").unwrap();
    assert!(s.running.is_some(), "Multiple keeps asking");
    s.cmdline("").unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert_eq!(lines(&s), vec![((0.0, 0.0), (10.0, 0.0)), ((0.0, 10.0), (12.0, 10.0)), ((10.0, 0.0), (10.0, 12.0))]);
}

#[test]
fn chamfer_angle_and_method() {
    let mut s = corner(false);
    // Length 2 on the first line at 45 degrees from it.
    s.script("CHAMFER A 2 45 5,0 10,5\n").unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert_eq!(lines(&s), vec![((0.0, 0.0), (8.0, 0.0)), ((8.0, 0.0), (10.0, 2.0)), ((10.0, 2.0), (10.0, 12.0))]);
    assert_eq!(s.doc().unwrap().header.i64("CHAMMODE", 0), 1);
    // mEthod switches back to the two distances.
    let mut s = corner(false);
    s.script("CHAMFER A 2 45 E D D 1 3 5,0 10,5\n").unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert_eq!(lines(&s), vec![((0.0, 0.0), (9.0, 0.0)), ((9.0, 0.0), (10.0, 3.0)), ((10.0, 3.0), (10.0, 12.0))]);
}

#[test]
fn chamfer_no_trim_and_multiple() {
    let mut s = corner(true);
    s.script("CHAMFER T N D 1 1 M 5,0 10,5 5,10 10,5\n\n").unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert_eq!(
        lines(&s),
        vec![
            ((0.0, 0.0), (12.0, 0.0)),
            ((0.0, 10.0), (12.0, 10.0)),
            ((9.0, 0.0), (10.0, 1.0)),
            ((9.0, 10.0), (10.0, 9.0)),
            ((10.0, -2.0), (10.0, 12.0))
        ]
    );
}

#[test]
fn chamfer_polyline() {
    let mut s = Session::new();
    s.script("PLINE 0,0 10,0 10,10 0,10 C\n").unwrap();
    s.script("CHAMFER D 1 2 P 5,0\n").unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    let d = s.doc().unwrap();
    let pl = d.model.iter().find_map(|e| if let EntityKind::LwPolyline(p) = &e.kind { Some(p.clone()) } else { None }).unwrap();
    let pts: Vec<(f64, f64)> = pl.vertices.iter().map(|v| (r(v.p.x), r(v.p.y))).collect();
    assert_eq!(pts.len(), 8, "{pts:?}");
    // The corner at (10,0): 1 back along the incoming edge, 2 along the outgoing one.
    assert!(pts.contains(&(9.0, 0.0)) && pts.contains(&(10.0, 2.0)), "{pts:?}");
}

#[test]
fn json_chamfer_angle_and_trim() {
    let mut s = corner(false);
    let hs: Vec<String> = s.doc().unwrap().model.iter().map(|e| e.handle.hex()).collect();
    s.execute("chamfer", &json!({ "h1": hs[0], "p1": [5, 0], "h2": hs[1], "p2": [10, 5], "length": 2, "angle": 45, "trim": false })).unwrap();
    assert_eq!(lines(&s), vec![((0.0, 0.0), (12.0, 0.0)), ((8.0, 0.0), (10.0, 2.0)), ((10.0, -2.0), (10.0, 12.0))]);
}

fn line_at_5(a: (f64, f64), b: (f64, f64)) -> EntityKind {
    EntityKind::Line(Line { a: Vec3::new(a.0, a.1, 5.0), b: Vec3::new(b.0, b.1, 5.0) })
}

/// Runs `command` on two objects at Z 5 and checks that the three objects it leaves are there too.
fn check_stays_at_5(command: &str, first: EntityKind, second: EntityKind, params: serde_json::Value) {
    let mut s = Session::new();
    let mut p = params;
    p["h1"] = json!(s.add_entity(first).unwrap().hex());
    p["h2"] = json!(s.add_entity(second).unwrap().hex());
    s.execute(command, &p).unwrap();
    let d = s.doc().unwrap();
    assert_eq!(d.model.len(), 3, "{command} {p}");
    for e in d.model.iter() {
        let level = match &e.kind {
            EntityKind::Line(l) => l.a.z == 5.0 && l.b.z == 5.0,
            EntityKind::Ray(r) => r.base.z == 5.0 && r.dir.z == 0.0,
            EntityKind::Arc(a) => a.center.z == 5.0,
            EntityKind::Ellipse(el) => el.center.z == 5.0,
            _ => false,
        };
        assert!(level, "{command} {p}: {:?}", e.kind);
    }
}

#[test]
fn fillet_and_chamfer_keep_the_z_of_lines_rays_and_xlines() {
    let (a, b) = (line_at_5((0.0, 300.0), (10.0, 300.0)), line_at_5((10.0, 310.0), (10.0, 302.0)));
    check_stays_at_5("fillet", a.clone(), b.clone(), json!({ "p1": [5, 300], "p2": [10, 306], "radius": 2 }));
    check_stays_at_5("fillet", a.clone(), b.clone(), json!({ "p1": [5, 300], "p2": [10, 306], "radius": 2, "trim": false }));
    check_stays_at_5("chamfer", a, b, json!({ "p1": [5, 300], "p2": [10, 306], "d1": 2, "d2": 2 }));
    let ray = EntityKind::Ray(RayLine { base: Vec3::new(0.0, 300.0, 5.0), dir: Vec3::new(1.0, 0.0, 0.0) });
    let xline = EntityKind::XLine(RayLine { base: Vec3::new(10.0, 0.0, 5.0), dir: Vec3::new(0.0, 1.0, 0.0) });
    check_stays_at_5("fillet", ray, xline, json!({ "p1": [15, 300], "p2": [10, 306], "radius": 2 }));
}

#[test]
fn fillet_keeps_the_z_of_a_line_and_a_curve() {
    let arc = EntityKind::Arc(Arc { center: Vec3::new(0.0, 4.0, 5.0), radius: 3.0, start: PI, end: 2.0 * PI });
    check_stays_at_5("fillet", line_at_5((-10.0, 0.0), (10.0, 0.0)), arc, json!({ "p1": [8, 0], "p2": [3, 4], "radius": 1 }));
    // The upper half of an ellipse 8 by 4; the picks keep the line right of it and the arc below the line.
    let ellipse = EntityKind::Ellipse(Ellipse { center: Vec3::new(0.0, 0.0, 5.0), major: Vec3::new(4.0, 0.0, 0.0), ratio: 0.5, start: 0.0, end: PI });
    let on_ellipse = [4.0 * 5f64.to_radians().cos(), 2.0 * 5f64.to_radians().sin()];
    check_stays_at_5("fillet", line_at_5((-6.0, 1.0), (6.0, 1.0)), ellipse, json!({ "p1": [5, 1], "p2": on_ellipse, "radius": 0.5 }));
}

fn only_polyline(s: &Session) -> LwPolyline {
    s.doc().unwrap().model.iter().find_map(|e| if let EntityKind::LwPolyline(p) = &e.kind { Some(p.clone()) } else { None }).unwrap()
}

/// The radius of each arc segment.
fn radii(pl: &LwPolyline) -> Vec<f64> {
    let next = |i: usize| pl.vertices[(i + 1) % pl.vertices.len()].p;
    pl.vertices.iter().enumerate().filter_map(|(i, v)| bulge_to_arc(v.p, next(i), v.bulge)).map(|(a, _)| r(a.radius)).collect()
}

#[test]
fn fillet_polyline_replaces_the_arcs_at_its_corners() {
    // RECTANG's own Fillet closes with an arc or not depending on the corner it starts at, so
    // turn the vertices round to have the closing segment both ways.
    for turned in 0..2 {
        let mut s = Session::new();
        s.script("RECTANG F 2 0,0 20,10\n").unwrap();
        let mut pl = only_polyline(&s);
        pl.vertices.rotate_left(turned);
        let mut s = Session::new();
        let h = s.add_entity(EntityKind::LwPolyline(pl.clone())).unwrap().hex();

        // Too large for the short sides: every arc stays, and the polyline as it was.
        let made = s.execute("fillet", &json!({"handle": h, "polyline": true, "radius": 6})).unwrap();
        assert_eq!(made["filleted"], 0);
        assert_eq!(only_polyline(&s), pl);

        let made = s.execute("fillet", &json!({"handle": h, "polyline": true, "radius": 4})).unwrap();
        assert_eq!(made["filleted"], 4);
        assert_eq!(radii(&only_polyline(&s)), vec![4.0; 4]);

        let made = s.execute("fillet", &json!({"handle": h, "polyline": true, "radius": 0})).unwrap();
        assert_eq!(made["filleted"], 4);
        let mut corners: Vec<_> = only_polyline(&s).vertices.iter().map(|v| (r(v.p.x), r(v.p.y))).collect();
        corners.sort_by(|a, b| a.partial_cmp(b).unwrap());
        assert_eq!(corners, vec![(0.0, 0.0), (0.0, 10.0), (20.0, 0.0), (20.0, 10.0)]);
    }
}

/// A fillet too large to take an arc's place leaves the arc, and not the sharp corner beside it,
/// nor the one after a corner that does not fit beside the arc, nor the arc before one that stays.
#[test]
fn fillet_polyline_fillets_the_corners_beside_an_arc_that_stays() {
    for (script, radius, after) in [
        ("PLINE 0,0 10,0 10,5 A 9,6 L 0,6 \n", 3.5, vec![3.5, 1.0]),
        ("PLINE 0,0 10,0 10,9 A 9,10 L 7,10 \n", 6.0, vec![6.0, 1.0]),
        ("PLINE 0,0 15,0 A 20,5 L 20,10 10,10 10,30 \n", 6.0, vec![5.0, 6.0]),
        // The last segment, tested after the one between the arcs, leaves the second no room.
        ("PLINE 0,0 19,0 A 20,1 L 20,9 A 19,10 L 17,10 \n", 6.0, vec![6.0, 1.0]),
        // It is the closing segment, tested last, that leaves the arc no room.
        ("PLINE 12,0 A 20,8 L 20,10 14,10 14,60 60,60 60,-40 30,-40 11.5,0 C\n", 4.0, vec![8.0, 4.0, 4.0, 4.0, 4.0, 4.0]),
    ] {
        let mut s = Session::new();
        s.script(script).unwrap();
        let h = s.doc().unwrap().model.iter().next().unwrap().handle.hex();
        let made = s.execute("fillet", &json!({"handle": h, "polyline": true, "radius": radius})).unwrap();
        assert_eq!(made["filleted"], after.len() - 1, "{script}");
        assert_eq!(radii(&only_polyline(&s)), after, "{script}");
    }
}

#[test]
fn fillet_polyline_keeps_an_arc_that_is_no_corner() {
    // A slot's round end, one whose sides are parallel only to three decimals, a bump in a
    // straight line, a loop of more than half a turn, and an arc at an open end.
    for script in [
        "PLINE 0,0 8.66,5 A 6.66,8.464 L -2,3.463 \n",
        "PLINE 0,0 10,0 A 10,4 L 0,4 \n",
        "PLINE 0,0 4,0 A S 5,1 6,0 L 10,0 \n",
        "PLINE 0,0 10,0 A S 16,8 9,9 L 9,20 \n",
        "PLINE 0,0 A 4,4 L 4,10 \n",
    ] {
        let mut s = Session::new();
        s.script(script).unwrap();
        let before = only_polyline(&s);
        for radius in [0.0, 0.5] {
            let h = s.doc().unwrap().model.iter().next().unwrap().handle.hex();
            s.execute("fillet", &json!({"handle": h, "polyline": true, "radius": radius})).unwrap();
            assert_eq!(only_polyline(&s), before, "{script} radius {radius}");
        }
    }
}

#[test]
fn corner_preview_of_a_mirrored_polyline_keeps_its_world_elevation() {
    for (command, trim) in [("FILLET T N R 2", false), ("CHAMFER T N D 2 2", false), ("FILLET R 2", true), ("CHAMFER D 2 2", true)] {
        let mut s = Session::new();
        let vertices = [(0.0, 0.0), (10.0, 0.0), (10.0, 10.0)].map(|(x, y)| PolyVertex::new(Vec2::new(x, y))).to_vec();
        let pl = LwPolyline { vertices, closed: false, const_width: 0.0, elevation: 5.0, plinegen: false };
        let h = s.add_entity(EntityKind::LwPolyline(pl)).unwrap();
        s.doc_mut().unwrap().modify_entity(h, |e| e.common.extrusion = Vec3::new(0.0, 0.0, -1.0)).unwrap();
        s.script(&format!("{command} 5,0\n")).unwrap();
        let preview = s.preview(Vec2::new(10.0, 5.0));
        let [corner] = preview.as_slice() else { panic!("expected one preview for {command}") };
        s.cmdline("10,5").unwrap();
        let actual = s.doc().unwrap().model.last().unwrap();
        match (&actual.kind, trim) {
            (EntityKind::Arc(a), false) => assert_eq!(a.center.z, -5.0),
            (EntityKind::Line(l), false) => assert_eq!((l.a.z, l.b.z), (-5.0, -5.0)),
            (EntityKind::LwPolyline(pl), true) => assert_eq!(pl.elevation * actual.common.extrusion.z, -5.0),
            _ => panic!("missing corner for {command}"),
        }
        assert_eq!(corner.kind, actual.kind, "{command}");
        assert_eq!(corner.common.extrusion, actual.common.extrusion, "{command}");
    }
}

#[test]
fn untrimmed_corner_of_a_raised_polyline_is_at_its_elevation() {
    for (command, size) in [("fillet", json!({ "radius": 2 })), ("chamfer", json!({ "d1": 2, "d2": 2 }))] {
        let mut s = Session::new();
        let vertices = [(0.0, 0.0), (10.0, 0.0), (10.0, 10.0)].map(|(x, y)| PolyVertex::new(Vec2::new(x, y))).to_vec();
        let pl = LwPolyline { vertices, closed: false, const_width: 0.0, elevation: 5.0, plinegen: false };
        let h = s.add_entity(EntityKind::LwPolyline(pl)).unwrap().hex();
        let mut p = size;
        p["h1"] = json!(h);
        p["h2"] = json!(h);
        p["p1"] = json!([5, 0]);
        p["p2"] = json!([10, 5]);
        p["trim"] = json!(false);
        s.execute(command, &p).unwrap();
        let d = s.doc().unwrap();
        assert_eq!(d.model.len(), 2, "{command}");
        match &d.model.iter().last().unwrap().kind {
            EntityKind::Arc(a) => assert_eq!(a.center.z, 5.0),
            EntityKind::Line(l) => assert_eq!((l.a.z, l.b.z), (5.0, 5.0)),
            k => panic!("{command}: unexpected {k:?}"),
        }
    }
}

/// A polyline at height 7 and a line rising from its end: the chamfer line, drawn on its own,
/// meets each at its height.
#[test]
fn untrimmed_chamfer_of_a_polyline_and_a_sloping_line_meets_both() {
    for polyline_first in [true, false] {
        let (mut s, params) = raised_polyline_and_line([7.0, 17.0], polyline_first);
        s.execute("chamfer", &with(params, &json!({ "d1": 2, "d2": 2, "trim": false }))).unwrap();
        let made = s.doc().unwrap().model.iter().last().unwrap().kind.clone();
        let EntityKind::Line(l) = made else { panic!("{made:?}") };
        let near = |p: Vec3, x: f64, y: f64, z: f64| (p - Vec3::new(x, y, z)).len() < 1e-9;
        assert!(near(l.a, 8.0, 0.0, 7.0) && near(l.b, 10.0, 2.0, 9.0), "{polyline_first}: {l:?}");
    }
}

/// A line that is not at the polyline's height cannot join it without losing its own: both stay.
/// One at its height joins it, also when a difference is as small as PEDIT's Join allows.
#[test]
fn a_line_at_another_height_does_not_join_a_polyline() {
    for (heights, joins) in [([7.0, 17.0], false), ([0.0, 0.0], false), ([7.0, 7.0], true), ([7.000_000_5, 7.000_000_5], true)] {
        for polyline_first in [true, false] {
            for (command, size, cut) in [
                ("fillet", json!({ "radius": 2 }), &[(8.0, 0.0), (10.0, 2.0)][..]),
                ("fillet", json!({ "radius": 0 }), &[(10.0, 0.0)][..]),
                ("chamfer", json!({ "d1": 2, "d2": 2 }), &[(8.0, 0.0), (10.0, 2.0)][..]),
            ] {
                let (mut s, params) = raised_polyline_and_line(heights, polyline_first);
                let before: Vec<_> = s.doc().unwrap().model.iter().map(|e| e.kind.clone()).collect();
                let joined = s.execute(command, &with(params, &size)).is_ok();
                let after: Vec<_> = s.doc().unwrap().model.iter().map(|e| e.kind.clone()).collect();
                assert_eq!((joined, after == before), (joins, !joins), "{command} {heights:?}: {after:?}");
                if joins {
                    check_joined(&s, cut);
                }
            }
        }
    }
}

/// Two polylines at different heights stay as they are too; at the same height they join.
#[test]
fn polylines_at_different_heights_do_not_join() {
    for (height, joins) in [(0.0, false), (7.0, true)] {
        for (command, size) in [("fillet", json!({ "radius": 2 })), ("chamfer", json!({ "d1": 2, "d2": 2 }))] {
            let mut s = Session::new();
            let mut add = |points: [(f64, f64); 2], elevation: f64| {
                let vertices = points.map(|(x, y)| PolyVertex::new(Vec2::new(x, y))).to_vec();
                let pl = LwPolyline { vertices, closed: false, const_width: 0.0, elevation, plinegen: false };
                s.add_entity(EntityKind::LwPolyline(pl)).unwrap().hex()
            };
            let (a, b) = (add([(0.0, 0.0), (10.0, 0.0)], 7.0), add([(10.0, 0.0), (10.0, 10.0)], height));
            let before: Vec<_> = s.doc().unwrap().model.iter().map(|e| e.kind.clone()).collect();
            let params = json!({ "h1": a, "p1": [5, 0], "h2": b, "p2": [10, 5] });
            let joined = s.execute(command, &with(params, &size)).is_ok();
            let after: Vec<_> = s.doc().unwrap().model.iter().map(|e| e.kind.clone()).collect();
            assert_eq!((joined, after == before), (joins, !joins), "{command} {height}: {after:?}");
            if joins {
                check_joined(&s, &[(8.0, 0.0), (10.0, 2.0)]);
            }
        }
    }
}

/// Checks that one polyline is left, at height 7, running from 0,0 through `cut` to 10,10.
fn check_joined(s: &Session, cut: &[(f64, f64)]) {
    assert_eq!(s.doc().unwrap().model.len(), 1);
    let pl = only_polyline(s);
    let points: Vec<_> = pl.vertices.iter().map(|v| (r(v.p.x), r(v.p.y))).collect();
    assert_eq!(points, [&[(0.0, 0.0)], cut, &[(10.0, 10.0)]].concat());
    assert_eq!(pl.elevation, 7.0);
}

/// A polyline 0,0 to 10,0 at height 7 and a line 10,0 to 10,10 between two heights, with the
/// parameters to pick them in either order.
fn raised_polyline_and_line([z0, z1]: [f64; 2], polyline_first: bool) -> (Session, serde_json::Value) {
    let mut s = Session::new();
    let vertices = [(0.0, 0.0), (10.0, 0.0)].map(|(x, y)| PolyVertex::new(Vec2::new(x, y))).to_vec();
    let pl = LwPolyline { vertices, closed: false, const_width: 0.0, elevation: 7.0, plinegen: false };
    let pl = s.add_entity(EntityKind::LwPolyline(pl)).unwrap().hex();
    let l = s.execute("line", &json!({ "points": [[10, 0, z0], [10, 10, z1]] })).unwrap()["handles"][0].clone();
    let (a, b) = if polyline_first { ("1", "2") } else { ("2", "1") };
    let params = json!({ (format!("h{a}")): pl, (format!("p{a}")): [5, 0], (format!("h{b}")): l, (format!("p{b}")): [10, 5] });
    (s, params)
}

fn with(mut params: serde_json::Value, more: &serde_json::Value) -> serde_json::Value {
    for (k, v) in more.as_object().unwrap() {
        params[k] = v.clone();
    }
    params
}

#[test]
fn tilted_normal_keeps_polyline_height() {
    let (mut s, p) = raised_polyline_and_line([7., 7.], true);
    let h = s.doc().unwrap().model.iter().next().unwrap().handle;
    s.doc_mut().unwrap().modify_entity(h, |e| e.common.extrusion = Vec3::new(0., 2e-9, 1.)).unwrap();
    s.execute("chamfer", &with(p, &json!({"d1":2,"d2":2,"trim":false}))).unwrap();
    assert_eq!(s.doc().unwrap().model.len(), 3);
    let EntityKind::Line(l) = &s.doc().unwrap().model.last().unwrap().kind else { panic!() };
    assert_eq!((l.a.z, l.b.z), (7., 7.));
}

#[test]
fn short_projection_chamfer_meets_line_endpoint() {
    let (mut s, p) = raised_polyline_and_line([17., 7.], true);
    let h = s.doc().unwrap().model.last().unwrap().handle;
    s.doc_mut()
        .unwrap()
        .modify_entity(h, |e| {
            if let EntityKind::Line(l) = &mut e.kind {
                l.a.y = 2.0000000005;
                l.b.y = 2.;
            }
        })
        .unwrap();
    s.execute("chamfer", &with(p, &json!({"d1":2,"d2":2,"trim":false}))).unwrap();
    assert_eq!(s.doc().unwrap().model.len(), 3);
    let EntityKind::Line(l) = &s.doc().unwrap().model.last().unwrap().kind else { panic!() };
    assert_eq!(l.b.z, 7.);
}

#[test]
fn tiny_fillet_stays_planar() {
    let (mut s, p) = raised_polyline_and_line([17., 17.], true);
    s.execute("fillet", &with(p, &json!({"radius":1e-10,"trim":false}))).unwrap();
    let EntityKind::Line(l) = &s.doc().unwrap().model.last().unwrap().kind else { panic!() };
    assert_eq!((l.a.z, l.b.z), (7., 7.));
}

#[test]
fn join_checks_total_rise() {
    let (mut s, p) = raised_polyline_and_line([7. - 7.5e-7, 7. + 7.5e-7], true);
    assert!(s.execute("fillet", &with(p, &json!({"radius":2}))).is_err());
}

fn handles(s: &Session) -> (String, String) {
    let hs: Vec<String> = s.doc().unwrap().model.iter().map(|e| e.handle.hex()).collect();
    (hs[0].clone(), hs[1].clone())
}

/// #5605: a radius or chamfer distance longer than what a line has on the picked side is refused
/// before anything changes; so is one that takes the whole of it, when the lines are trimmed.
#[test]
fn a_corner_that_does_not_fit_its_lines_is_refused_before_any_change() {
    // The lines meet at (10, 0). Picked at (5, 0) the first has 10 left, at (11, 0) only 2;
    // picked at (10, 5) the second has 12.
    let cases = [
        ("fillet", json!({ "radius": 11 }), 5.0, true),
        ("fillet", json!({ "radius": 11 }), 5.0, false),
        ("fillet", json!({ "radius": 3 }), 11.0, true),
        ("fillet", json!({ "radius": 10 }), 5.0, true),
        ("chamfer", json!({ "d1": 11, "d2": 1 }), 5.0, true),
        ("chamfer", json!({ "d1": 11, "d2": 1 }), 5.0, false),
        ("chamfer", json!({ "d1": 1, "d2": 13 }), 5.0, true),
        ("chamfer", json!({ "d1": 10, "d2": 1 }), 5.0, true),
    ];
    for (command, mut params, x, trim) in cases {
        let mut s = corner(false);
        let before = lines(&s);
        let (a, b) = handles(&s);
        for (key, value) in [("h1", json!(a)), ("h2", json!(b)), ("p1", json!([x, 0])), ("p2", json!([10, 5])), ("trim", json!(trim))] {
            params[key] = value;
        }
        let what = format!("{command} {params}");
        let made = s.execute(command, &params);
        assert!(made.as_ref().is_err_and(|e| e.to_string().contains("too large")), "{what}: {made:?}");
        assert_eq!(lines(&s), before, "{what}");
        assert_eq!(s.doc().unwrap().model.len(), 2, "{what}");
    }
    // Typed at the command line.
    let mut s = corner(false);
    let before = lines(&s);
    s.script("FILLET R 11 5,0\n").unwrap();
    let mark = s.log_mark();
    s.cmdline("10,5").unwrap();
    assert!(s.log_since(mark).iter().any(|m| m.contains("too large")), "{:?}", s.log_since(mark));
    assert_eq!((lines(&s), arcs(&s)), (before, 0));
}

/// The far end given to a ray is no limit when the rays are left alone: they have no end.
#[test]
fn a_ray_is_not_cut_short_at_its_synthetic_end_when_not_trimmed() {
    let mut s = Session::new();
    for (base, dir) in [([0.0, 0.0, 0.0], [1.0, 0.0, 0.0]), ([0.0, 0.0, 0.0], [0.0, 1.0, 0.0])] {
        let ray = EntityKind::Ray(RayLine { base: Vec3::new(base[0], base[1], base[2]), dir: Vec3::new(dir[0], dir[1], dir[2]) });
        s.add_entity(ray).unwrap();
    }
    let (a, b) = handles(&s);
    let params = json!({ "h1": a, "h2": b, "p1": [1, 0], "p2": [0, 1], "radius": 2e8, "trim": false });
    s.execute("fillet", &params).unwrap();
    assert_eq!(arcs(&s), 1);
    assert_eq!(s.doc().unwrap().model.iter().filter(|e| matches!(e.kind, EntityKind::Ray(_))).count(), 2);
    let mut params = params;
    params["trim"] = json!(true);
    assert!(s.execute("fillet", &params).is_err());
}

/// #5605: what still fits is made, and an exact fit is too when the lines are left alone.
#[test]
fn a_corner_that_fits_its_lines_is_still_made() {
    let mut s = corner(false);
    let (a, b) = handles(&s);
    let before = lines(&s);
    let picks = json!({ "h1": a, "h2": b, "p1": [5, 0], "p2": [10, 5] });
    let with = |more: serde_json::Value| {
        let mut p = picks.clone();
        for (k, v) in more.as_object().unwrap() {
            p[k] = v.clone();
        }
        p
    };
    s.execute("fillet", &with(json!({ "radius": 10, "trim": false }))).unwrap();
    assert_eq!((lines(&s), arcs(&s)), (before, 1));
    s.execute("fillet", &with(json!({ "radius": 9.999 }))).unwrap();
    assert_eq!(lines(&s), [((0.0, 0.0), (0.001, 0.0)), ((10.0, 9.999), (10.0, 12.0))]);
}
