//! Regions (#510): REGION turns closed objects into region objects; AREA and MASSPROP measure
//! them; UNION, SUBTRACT and INTERSECT combine regions whose boundaries don't meet; they move,
//! explode and snap like other objects.

use cadcraft_doc::{EntityKind, Handle, Region, Space};
use cadcraft_engine::{Input, Session};
use cadcraft_geom::{PI, Vec2};
use serde_json::{Value, json};

fn h(v: &Value) -> Handle {
    Handle::parse_hex(v["handle"].as_str().unwrap()).unwrap()
}

fn region(s: &Session, hd: Handle) -> Region {
    match &s.doc().unwrap().entity(hd).unwrap().kind {
        EntityKind::Region(r) => r.clone(),
        k => panic!("not a region: {k:?}"),
    }
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-6 * b.abs().max(1.0)
}

/// A region from a rectangle, and one from a circle.
fn rect_region(s: &mut Session, a: [f64; 2], b: [f64; 2]) -> Handle {
    let r = h(&s.execute("rectang", &json!({"p1": a, "p2": b})).unwrap());
    s.execute("region", &json!({"handles": [r.hex()]})).unwrap();
    r
}

/// Add a circle and turn it into a region, returning the handle of the region's source circle.
fn circle_region(s: &mut Session, c: [f64; 2], r: f64) -> Handle {
    let hd = h(&s.execute("circle", &json!({"center": c, "radius": r})).unwrap());
    s.execute("region", &json!({"handles": [hd.hex()]})).unwrap();
    hd
}

/// REGION turns closed rectangles and circles into regions and refuses an open line; AREA and
/// MASSPROP then report the expected area, perimeter, centroid and moments (a rectangle's and a
/// circle's integrals are known exactly).
#[test]
fn region_from_closed_objects_measures() {
    let mut s = Session::new();
    let a = rect_region(&mut s, [0.0, 0.0], [10.0, 4.0]);
    let c = circle_region(&mut s, [20.0, 0.0], 2.0);
    s.execute("line", &json!({"points": [[0, 10], [5, 10]]})).unwrap();
    let line = s.doc().unwrap().model.iter().last().unwrap().handle;
    let r = s.execute("region", &json!({"handles": [line.hex()]})).unwrap();
    assert!(r["message"].as_str().unwrap().starts_with('0'), "an open line makes no region");
    assert_eq!(region(&s, a).loops.len(), 1);
    assert_eq!(s.doc().unwrap().entity(a).unwrap().kind.type_name(), "Region");

    let area = s.execute("area", &json!({"handle": a.hex()})).unwrap();
    assert!(near(area["area"].as_f64().unwrap(), 40.0) && near(area["perimeter"].as_f64().unwrap(), 28.0), "{area}");
    let area = s.execute("area", &json!({"handle": c.hex()})).unwrap();
    assert!(near(area["area"].as_f64().unwrap(), 4.0 * PI), "{area}");

    let m = s.execute("massprop", &json!({"handles": [a.hex()]})).unwrap();
    let r0 = &m["regions"][0];
    assert!(near(r0["area"].as_f64().unwrap(), 40.0));
    assert!(near(r0["centroid"][0].as_f64().unwrap(), 5.0) && near(r0["centroid"][1].as_f64().unwrap(), 2.0), "{r0}");
    // ∫y² dA over 0..10 × 0..4 = 10 · 4³/3; ∫x² dA = 4 · 10³/3; ∫xy dA = 100/2 · 16/2.
    assert!(near(r0["momentsOfInertia"][0].as_f64().unwrap(), 640.0 / 3.0), "{r0}");
    assert!(near(r0["momentsOfInertia"][1].as_f64().unwrap(), 4000.0 / 3.0), "{r0}");
    assert!(near(r0["productOfInertia"].as_f64().unwrap(), 400.0), "{r0}");
    assert!(m["message"].as_str().unwrap().contains("Centroid"));
    // The circle's moments about its centre come out as π r⁴ / 4 (principal, both), analytically exact.
    let m = s.execute("massprop", &json!({"handles": [c.hex()]})).unwrap();
    let pm = &m["regions"][0]["principalMoments"];
    assert!((pm[0].as_f64().unwrap() - 4.0 * PI).abs() < 1e-9 && (pm[1].as_f64().unwrap() - 4.0 * PI).abs() < 1e-9, "{pm}");
    assert!(s.execute("massprop", &json!({"handles": [line.hex()]})).is_err());
}

/// #1956: with feet-and-inches units MASSPROP's area is square inches and square feet and its
/// moments are plain numbers, none of them a feet-and-inches length; the perimeter stays one.
#[test]
fn massprop_area_in_architectural_units_is_not_a_length() {
    let mut s = Session::new();
    s.cmdline("setvar lunits 4").unwrap();
    let a = rect_region(&mut s, [0.0, 0.0], [240.0, 120.0]);
    let m = s.execute("massprop", &json!({"handles": [a.hex()]})).unwrap();
    let text = m["message"].as_str().unwrap();
    assert!(text.contains("Area:                    28800.0000 sq in (200.0000 sq ft)"), "{text}");
    assert!(text.contains("Perimeter:               60'"), "{text}");
    assert!(text.contains("Moments of inertia:   X: 138240000.0000"), "{text}");
}

/// #1440: MASSPROP says what it measured and what it skipped, and carries a self-check.
#[test]
fn massprop_self_check_reports_skipped_objects() {
    let mut s = Session::new();
    let a = rect_region(&mut s, [0.0, 0.0], [10.0, 4.0]);
    s.execute("line", &json!({"points": [[0, 10], [5, 10]]})).unwrap();
    let line = s.doc().unwrap().model.iter().last().unwrap().handle;
    let m = s.execute("massprop", &json!({"handles": [a.hex(), line.hex()]})).unwrap();
    let sc = &m["selfCheck"];
    assert_eq!(sc["schema"], 1);
    assert_eq!((sc["found"].clone(), sc["analyzed"].clone()), (json!(2), json!(1)), "{m}");
    assert_eq!(sc["skipped"]["Line"], json!({ "count": 1, "reason": "not a region" }));
    assert_eq!(sc["caps"], json!({}));
    assert_eq!(sc["implausible"], json!([]));
}

/// REGION typed with nothing selected asks for objects, as in AutoCAD, instead of reporting
/// "0 Region(s) created."; with objects already selected it converts them at once.
#[test]
fn typed_region_asks_for_objects() {
    let mut s = Session::new();
    let r = h(&s.execute("rectang", &json!({"p1": [0, 0], "p2": [10, 4]})).unwrap());
    s.set_selection(Vec::new());
    s.cmdline("region").unwrap();
    assert!(s.running.is_some(), "REGION should ask for objects: {}", s.prompt_text());
    s.cmdline("l").unwrap();
    s.cmdline("").unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert!(matches!(s.doc().unwrap().entity(r).unwrap().kind, EntityKind::Region(_)));
    // Preselected objects are converted at once.
    let c = h(&s.execute("circle", &json!({"center": [20, 0], "radius": 2})).unwrap());
    s.set_selection(vec![c]);
    s.cmdline("region").unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert!(matches!(s.doc().unwrap().entity(c).unwrap().kind, EntityKind::Region(_)));
}

/// Make `hd` invisible: it no longer counts towards the drawing extents.
fn hide(s: &mut Session, hd: Handle) {
    s.doc_mut().unwrap().modify_entity(hd, |e| e.common.visible = false).unwrap();
}

/// #1440 review: with no visible extents (the only region is invisible) there is no drawing bound
/// to compare an area against, so it is not flagged as larger than the extents.
#[test]
fn massprop_does_not_flag_area_without_visible_extents() {
    let mut s = Session::new();
    let a = rect_region(&mut s, [0.0, 0.0], [10.0, 4.0]);
    hide(&mut s, a);
    assert!(s.doc().unwrap().extents(&Space::Model).is_empty());
    let m = s.execute("massprop", &json!({"handles": [a.hex()]})).unwrap();
    assert_eq!(m["regions"][0]["area"], json!(40.0));
    assert_eq!(m["selfCheck"]["implausible"], json!([]), "no extents means no area bound: {m}");
}

/// SUBTRACT cuts a hole where a region lies inside another, and UNION adds an island when a region
/// sits inside that hole; the loops, area and containment follow, and the removed region is gone.
#[test]
fn booleans_on_separate_and_nested_regions() {
    // Subtract a circle inside a rectangle: a hole.
    let mut s = Session::new();
    let a = rect_region(&mut s, [0.0, 0.0], [10.0, 10.0]);
    let c = circle_region(&mut s, [5.0, 5.0], 2.0);
    s.execute("subtract", &json!({"from": [a.hex()], "remove": [c.hex()]})).unwrap();
    let r = region(&s, a);
    assert_eq!(r.loops.iter().map(|l| l.outer).collect::<Vec<_>>(), vec![true, false]);
    assert!(near(r.area(), 100.0 - 4.0 * PI));
    assert!(s.doc().unwrap().entity(c).is_none());
    assert!(!r.contains(Vec2::new(5.0, 5.0)) && r.contains(Vec2::new(1.0, 1.0)));

    // Union with a region inside the hole: an island in the hole.
    let d = circle_region(&mut s, [5.0, 5.0], 1.0);
    s.execute("union", &json!({"handles": [a.hex(), d.hex()]})).unwrap();
    let r = region(&s, a);
    assert_eq!(r.loops.len(), 3);
    assert!(near(r.area(), 100.0 - 4.0 * PI + PI));
    // Union with a separate region: one region of two pieces.
    let e = rect_region(&mut s, [20.0, 0.0], [22.0, 2.0]);
    s.execute("union", &json!({"handles": [a.hex(), e.hex()]})).unwrap();
    assert!(near(region(&s, a).area(), 100.0 - 3.0 * PI + 4.0));
    // Union with a region inside the filled part: absorbed.
    let f = rect_region(&mut s, [0.5, 0.5], [1.5, 1.5]);
    s.execute("union", &json!({"handles": [a.hex(), f.hex()]})).unwrap();
    assert_eq!(region(&s, a).loops.len(), 4);

    // Intersect: the inner one; separate regions leave nothing.
    let mut s = Session::new();
    let a = rect_region(&mut s, [0.0, 0.0], [10.0, 10.0]);
    let b = rect_region(&mut s, [2.0, 2.0], [3.0, 3.0]);
    s.execute("intersect", &json!({"handles": [a.hex(), b.hex()]})).unwrap();
    assert!(near(region(&s, a).area(), 1.0));
    let c = rect_region(&mut s, [20.0, 0.0], [21.0, 1.0]);
    let r = s.execute("intersect", &json!({"handles": [a.hex(), c.hex()]})).unwrap();
    assert!(r["handle"].is_null());
    assert_eq!(s.doc().unwrap().model.len(), 0);

    // Overlapping boundaries: UNION, SUBTRACT, INTERSECT produce exact combined regions.
    let mut s = Session::new();
    let a = rect_region(&mut s, [0.0, 0.0], [10.0, 10.0]);
    let b = rect_region(&mut s, [5.0, 5.0], [15.0, 15.0]);
    assert!(s.execute("subtract", &json!({"from": [a.hex()], "remove": [a.hex()]})).is_err());
    s.execute("union", &json!({"handles": [a.hex(), b.hex()]})).unwrap();
    assert!(near(region(&s, a).area(), 175.0));
    assert_eq!(s.doc().unwrap().model.len(), 1);

    let mut s = Session::new();
    let a = rect_region(&mut s, [0.0, 0.0], [10.0, 10.0]);
    let b = rect_region(&mut s, [5.0, 5.0], [15.0, 15.0]);
    s.execute("subtract", &json!({"from": [a.hex()], "remove": [b.hex()]})).unwrap();
    let sub = region(&s, a);
    assert!(near(sub.area(), 75.0));
    assert!(sub.contains(Vec2::new(2.0, 2.0)) && !sub.contains(Vec2::new(7.0, 7.0)));

    let mut s = Session::new();
    let a = circle_region(&mut s, [0.0, 0.0], 5.0);
    let b = circle_region(&mut s, [6.0, 0.0], 5.0);
    s.execute("intersect", &json!({"handles": [a.hex(), b.hex()]})).unwrap();
    let lens = 50.0 * (0.6_f64).acos() - 3.0 * (64.0_f64).sqrt();
    assert!(near(region(&s, a).area(), lens));

    // Rectangle minus overlapping circle notches out an exact semicircular bite.
    let mut s = Session::new();
    let a = rect_region(&mut s, [0.0, 0.0], [10.0, 10.0]);
    let b = circle_region(&mut s, [10.0, 5.0], 3.0);
    s.execute("subtract", &json!({"from": [a.hex()], "remove": [b.hex()]})).unwrap();
    assert!(near(region(&s, a).area(), 100.0 - 4.5 * PI));
}

#[test]
fn subtract_on_the_command_line() {
    let mut s = Session::new();
    let a = rect_region(&mut s, [0.0, 0.0], [10.0, 10.0]);
    let _c = circle_region(&mut s, [5.0, 5.0], 2.0);
    s.set_selection(Vec::new());
    for t in ["subtract", "0,5", "", "3,5", ""] {
        s.cmdline(t).unwrap();
    }
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert_eq!(region(&s, a).loops.len(), 2);
}

#[test]
fn regions_move_grip_explode_and_snap() {
    let mut s = Session::new();
    let a = rect_region(&mut s, [0.0, 0.0], [10.0, 4.0]);
    let c = circle_region(&mut s, [5.0, 2.0], 1.0);
    s.execute("subtract", &json!({"from": [a.hex()], "remove": [c.hex()]})).unwrap();
    s.execute("move", &json!({"handles": [a.hex()], "delta": [1, 1]})).unwrap();
    s.execute("rotate", &json!({"handles": [a.hex()], "base": [1, 1], "angle": 90})).unwrap();
    s.execute("mirror", &json!({"handles": [a.hex()], "p1": [1, 0], "p2": [1, 1], "erase": true})).unwrap();
    let a = s.doc().unwrap().model.iter().last().unwrap().handle;
    let r = region(&s, a);
    assert!(near(r.area(), 40.0 - PI));
    let b = r.bounds();
    assert!(b.min.near(Vec2::new(1.0, 1.0), 1e-9) && b.max.near(Vec2::new(5.0, 11.0), 1e-9), "{b:?}");
    // One grip in the middle; dragging it moves the region.
    let k = s.doc().unwrap().entity(a).unwrap().kind.clone();
    assert_eq!(k.grips(), vec![Vec2::new(3.0, 6.0)]);
    let EntityKind::Region(m) = cadcraft_engine::grips::stretch_grip(&k, 0, Vec2::new(4.0, 6.0)).unwrap() else { panic!() };
    assert!(m.bounds().min.near(Vec2::new(2.0, 1.0), 1e-9));
    // A corner snaps; a pick on the edge picks it.
    let d = s.doc().unwrap();
    let hit = cadcraft_engine::snap::osnap(d, &Space::Model, Vec2::new(5.05, 11.05), 0.3, cadcraft_engine::snap::mode::END, None, false).unwrap();
    assert!(hit.point.near(Vec2::new(5.0, 11.0), 1e-9));
    assert_eq!(cadcraft_engine::select::pick(d, &Space::Model, Vec2::new(3.0, 1.0), 0.1), Some(a));
    // EXPLODE: the boundary's lines and arcs.
    s.execute("explode", &json!({"handles": [a.hex()]})).unwrap();
    let d = s.doc().unwrap();
    assert_eq!(d.model.iter().filter(|e| matches!(e.kind, EntityKind::Line(_))).count(), 4);
    assert_eq!(d.model.iter().filter(|e| matches!(e.kind, EntityKind::Arc(_))).count(), 2);
}

#[test]
fn hostile_region_params_never_panic() {
    let mut s = Session::new();
    let a = rect_region(&mut s, [0.0, 0.0], [1e300, 1e300]);
    let b = circle_region(&mut s, [1.0, 1.0], 1e-9);
    for (id, p) in [
        ("union", json!({"handles": [a.hex(), b.hex(), "zz"]})),
        ("subtract", json!({"from": [a.hex()], "remove": "x"})),
        ("subtract", json!({"from": [], "remove": [b.hex()]})),
        ("intersect", json!({"handles": []})),
        ("massprop", json!({"handles": [a.hex(), b.hex()]})),
        ("region", json!({"handles": ["ffffff"]})),
    ] {
        let _ = s.execute(id, &p);
    }
    for t in ["union", "", "subtract", "", "massprop", ""] {
        let _ = s.cmdline(t);
    }
}

#[test]
fn tiny_hole_near_curved_circle_boundary_is_subtracted_accurately() {
    let mut s = Session::new();
    let big = circle_region(&mut s, [0.0, 0.0], 10.0);
    let cx = 7.007_607_818_3_f64;
    let cy = 7.133_823_145_8_f64;
    let half = 0.000_02_f64;
    let hole = rect_region(&mut s, [cx - half, cy - half], [cx + half, cy + half]);
    s.execute("subtract", &json!({"from": [big.hex()], "remove": [hole.hex()]})).unwrap();
    let r = region(&s, big);
    assert_eq!(r.loops.iter().map(|l| l.outer).collect::<Vec<_>>(), vec![true, false]);
    let expected = 100.0 * PI - 4.0 * half * half;
    let mp = s.execute("massprop", &json!({"handles": [big.hex()]})).unwrap();
    let got_area = mp["regions"][0]["area"].as_f64().unwrap();
    assert!((got_area - expected).abs() < 1e-11, "got={got_area} expected={expected}");
}

/// Put `hd` on the layer KEEP and lock it.
fn lock(s: &mut Session, hd: Handle) {
    s.execute("layer.new", &json!({"name": "KEEP"})).unwrap();
    s.execute("properties.set", &json!({"handles": [hd.hex()], "layer": "KEEP"})).unwrap();
    s.execute("layer.set", &json!({"name": "KEEP", "locked": true})).unwrap();
}

/// REGION converts the editable objects, leaves a closed one on a locked layer as it is and says so
/// (#5379).
#[test]
fn region_leaves_objects_on_locked_layers() {
    let mut s = Session::new();
    let free = h(&s.execute("circle", &json!({"center": [0, 0], "radius": 2})).unwrap());
    let locked = h(&s.execute("circle", &json!({"center": [10, 0], "radius": 2})).unwrap());
    lock(&mut s, locked);
    let r = s.execute("region", &json!({"handles": [locked.hex(), free.hex()]})).unwrap();
    assert_eq!(r["message"], "1 Region(s) created. 1 object was on a locked layer.");
    assert_eq!(region(&s, free).loops.len(), 1);
    assert!(matches!(s.doc().unwrap().entity(locked).unwrap().kind, EntityKind::Circle(_)));
}

/// UNION, SUBTRACT and INTERSECT refuse a region on a locked layer, first or not, and change
/// nothing (#5379).
#[test]
fn booleans_refuse_regions_on_locked_layers() {
    for lock_first in [false, true] {
        let mut s = Session::new();
        let a = rect_region(&mut s, [0.0, 0.0], [10.0, 10.0]);
        let b = rect_region(&mut s, [5.0, 5.0], [15.0, 15.0]);
        lock(&mut s, if lock_first { a } else { b });
        let before = (region(&s, a), region(&s, b));
        let both = json!({"handles": [a.hex(), b.hex()]});
        for (cmd, p) in [("union", both.clone()), ("intersect", both), ("subtract", json!({"from": [a.hex()], "remove": [b.hex()]}))] {
            let e = s.execute(cmd, &p).unwrap_err().to_string();
            assert!(e.contains("on a locked layer"), "{cmd}: {e}");
            assert_eq!((region(&s, a), region(&s, b)), before, "{cmd}");
        }
        // MASSPROP only reads, so it still takes both.
        let m = s.execute("massprop", &json!({"handles": [a.hex(), b.hex()]})).unwrap();
        assert_eq!(m["regions"].as_array().unwrap().len(), 2);
    }
}

/// At the prompts SUBTRACT refuses a locked region in either selection and keeps asking for that
/// selection: with the locked region removed from it, the command goes on.
#[test]
fn subtract_asks_again_after_a_locked_region() {
    let mut s = Session::new();
    let a = rect_region(&mut s, [0.0, 0.0], [10.0, 10.0]);
    let c = circle_region(&mut s, [5.0, 5.0], 2.0);
    let locked = rect_region(&mut s, [20.0, 0.0], [22.0, 2.0]);
    lock(&mut s, locked);
    s.set_selection(Vec::new());
    s.cmdline("subtract").unwrap();
    for h in [a, c] {
        s.input(Input::Pick(vec![h, locked])).unwrap();
        let said = |s: &Session| s.log.iter().filter(|l| l.contains("A region is on a locked layer.")).count();
        let n = said(&s);
        s.input(Input::Enter).unwrap();
        assert_eq!(said(&s), n + 1, "{:?}", s.log);
        assert!(s.running.is_some() && s.doc().unwrap().model.len() == 3);
        s.input(Input::Text("r".into())).unwrap();
        s.input(Input::Pick(vec![locked])).unwrap();
        s.input(Input::Enter).unwrap();
    }
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert_eq!(region(&s, a).loops.len(), 2);
    assert!(s.doc().unwrap().entity(c).is_none() && s.doc().unwrap().entity(locked).is_some());
}

/// A region of the first selection locked while the second one is picked sends SUBTRACT back to the
/// first selection, which is kept to take that region out of it.
#[test]
fn subtract_goes_back_when_a_first_region_gets_locked() {
    let mut s = Session::new();
    let a = rect_region(&mut s, [0.0, 0.0], [10.0, 10.0]);
    let b = rect_region(&mut s, [20.0, 0.0], [22.0, 2.0]);
    let c = circle_region(&mut s, [5.0, 5.0], 2.0);
    s.set_selection(Vec::new());
    s.cmdline("subtract").unwrap();
    s.input(Input::Pick(vec![a, b])).unwrap();
    s.input(Input::Enter).unwrap();
    lock(&mut s, b);
    s.input(Input::Pick(vec![c])).unwrap();
    s.input(Input::Enter).unwrap();
    assert!(s.log.iter().any(|l| l.contains("A region is on a locked layer.")), "{:?}", s.log);
    assert!(s.doc().unwrap().model.len() == 3);
    s.input(Input::Text("r".into())).unwrap();
    s.input(Input::Pick(vec![b])).unwrap();
    s.input(Input::Enter).unwrap();
    s.input(Input::Pick(vec![c])).unwrap();
    s.input(Input::Enter).unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert_eq!(region(&s, a).loops.len(), 2);
    assert!(s.doc().unwrap().entity(c).is_none() && s.doc().unwrap().entity(b).is_some());
}

/// SUBTRACT does not go on to the second selection without a region to subtract from: not with a
/// first selection that holds none, and not once the regions of the first one are erased.
#[test]
fn subtract_needs_a_region_to_subtract_from() {
    let mut s = Session::new();
    let line = Handle::parse_hex(s.execute("line", &json!({"points": [[30, 0], [31, 0]]})).unwrap()["handles"][0].as_str().unwrap()).unwrap();
    let gone = rect_region(&mut s, [20.0, 0.0], [22.0, 2.0]);
    let a = rect_region(&mut s, [0.0, 0.0], [10.0, 10.0]);
    let c = circle_region(&mut s, [5.0, 5.0], 2.0);
    s.set_selection(Vec::new());
    s.cmdline("subtract").unwrap();
    s.input(Input::Pick(vec![line])).unwrap();
    s.input(Input::Enter).unwrap();
    // The whole line: the message the command begins with starts the same way.
    assert!(s.log.iter().any(|l| l == "Select regions to subtract from."), "{:?}", s.log);
    // The selection is still the first one: a region added to it goes on.
    s.input(Input::Pick(vec![gone])).unwrap();
    s.input(Input::Enter).unwrap();
    s.execute("erase", &json!({"handles": [gone.hex()]})).unwrap();
    s.input(Input::Pick(vec![c])).unwrap();
    s.input(Input::Enter).unwrap();
    // Both selections are asked for again.
    for hd in [a, c] {
        s.input(Input::Pick(vec![hd])).unwrap();
        s.input(Input::Enter).unwrap();
    }
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert_eq!(region(&s, a).loops.len(), 2);
    assert!(s.doc().unwrap().entity(c).is_none());
}
