//! HATCH and HATCHEDIT options (#451): HPGAPTOL gap tolerance, pattern origin, separate
//! hatches, island style, linking and unlinking boundaries, recreated boundaries, -HATCHEDIT.

use cadcraft_engine::doc::{Common, EntityKind, Handle, Hatch, Line, Space};
use cadcraft_engine::geom::{Vec2, Vec3};
use cadcraft_engine::{Input, Session};
use serde_json::{Value, json};

fn hatch(s: &Session, h: &str) -> Hatch {
    match &s.doc().unwrap().entity(Handle::parse_hex(h).unwrap()).unwrap().kind {
        EntityKind::Hatch(x) => x.clone(),
        k => panic!("not a hatch: {k:?}"),
    }
}

fn all_hatches(s: &Session) -> Vec<(String, Hatch)> {
    s.doc().unwrap().model.iter().filter_map(|e| if let EntityKind::Hatch(h) = &e.kind { Some((e.handle.hex(), h.clone())) } else { None }).collect()
}

fn handle(v: &Value) -> String {
    v["handle"].as_str().unwrap().to_string()
}

fn rect(s: &mut Session, a: [f64; 2], b: [f64; 2]) -> String {
    handle(&s.execute("rectang", &json!({ "p1": a, "p2": b })).unwrap())
}

#[test]
fn gap_tolerance_closes_small_gaps() {
    let mut s = Session::new();
    for pts in [[[0.0, 0.0], [9.5, 0.0]], [[10.0, 0.0], [10.0, 10.0]], [[10.0, 10.0], [0.0, 10.0]], [[0.0, 10.0], [0.0, 0.5]]] {
        s.execute("line", &json!({ "points": pts })).unwrap();
    }
    assert!(s.execute("hatch", &json!({ "points": [[5, 5]] })).is_err(), "open without a gap tolerance");
    s.execute("setvar", &json!({ "name": "HPGAPTOL", "value": 1 })).unwrap();
    let h = handle(&s.execute("hatch", &json!({ "points": [[5, 5]] })).unwrap());
    let hh = hatch(&s, &h);
    assert_eq!(hh.loops[0].sources.len(), 4);
    // Still associative: the gaps stay within the tolerance after a move of one line.
    let right = s.doc().unwrap().model.iter().nth(1).unwrap().handle.hex();
    s.execute("move", &json!({ "handles": [right], "delta": [0.3, 0] })).unwrap();
    assert!(hatch(&s, &h).associative);
}

#[test]
fn lines_ending_on_an_ellipse_close_a_boundary() {
    // #1690: the verticals end on the true ellipse, which the boundary tracer sees as chords
    // that pass just below those ends.
    let mut s = Session::new();
    s.execute("ellipse", &json!({ "center": [0, 0], "major": [10, 0], "ratio": 0.5 })).unwrap();
    for x in [1.0f64, 2.0] {
        let y = 5.0 * (1.0 - x * x / 100.0).sqrt();
        s.execute("line", &json!({ "points": [[x, 8.0], [x, y]] })).unwrap();
    }
    let top = s.execute("line", &json!({ "points": [[0, 8], [3, 8]] })).unwrap()["handles"][0].clone();
    let h = handle(&s.execute("hatch", &json!({ "points": [[1.5, 7]] })).unwrap());
    let hh = hatch(&s, &h);
    assert_eq!(hh.loops.len(), 1);
    assert_eq!(hh.loops[0].sources.len(), 4);
    // The associative refill traces the same way: sliding the top edge keeps the hatch.
    s.execute("move", &json!({ "handles": [top], "delta": [0.5, 0] })).unwrap();
    assert!(hatch(&s, &h).associative);
}

#[test]
fn pattern_origin_options() {
    let mut s = Session::new();
    rect(&mut s, [5.0, 5.0], [15.0, 10.0]);
    let a = handle(&s.execute("hatch", &json!({ "points": [[6, 6]], "originMode": "bottomLeft" })).unwrap());
    assert_eq!(hatch(&s, &a).origin, Vec2::new(5.0, 5.0));
    let b = handle(&s.execute("hatch", &json!({ "points": [[6, 6]], "origin": [1, 2] })).unwrap());
    assert_eq!(hatch(&s, &b).origin, Vec2::new(1.0, 2.0));
    // HPORIGIN / HPORIGINMODE are the defaults.
    s.execute("setvar", &json!({ "name": "HPORIGIN", "value": [3, 4] })).unwrap();
    let c = handle(&s.execute("hatch", &json!({ "points": [[6, 6]] })).unwrap());
    assert_eq!(hatch(&s, &c).origin, Vec2::new(3.0, 4.0));
    s.execute("setvar", &json!({ "name": "HPORIGINMODE", "value": 3 })).unwrap();
    let d = handle(&s.execute("hatch", &json!({ "points": [[6, 6]] })).unwrap());
    assert_eq!(hatch(&s, &d).origin, Vec2::new(15.0, 10.0));
    s.execute("hatchedit", &json!({ "handles": [d.clone()], "originMode": "center" })).unwrap();
    assert_eq!(hatch(&s, &d).origin, Vec2::new(10.0, 7.5));
    s.execute("hatchedit", &json!({ "handles": [d.clone()], "origin": [0, 0] })).unwrap();
    assert_eq!(hatch(&s, &d).origin, Vec2::ZERO);
    assert!(s.execute("hatchedit", &json!({ "handles": [d], "originMode": "middle" })).is_err());
}

#[test]
fn separate_hatches_and_island_style() {
    let mut s = Session::new();
    rect(&mut s, [0.0, 0.0], [10.0, 10.0]);
    s.execute("circle", &json!({ "center": [5, 5], "radius": 2 })).unwrap();
    rect(&mut s, [20.0, 0.0], [30.0, 10.0]);
    let r = s.execute("hatch", &json!({ "points": [[1, 1], [21, 1]], "separate": true, "style": "outer" })).unwrap();
    assert_eq!(r["handles"].as_array().unwrap().len(), 2);
    assert!(all_hatches(&s).iter().all(|(_, h)| h.style == 1));
    s.execute("erase", &json!({ "handles": r["handles"].clone() })).unwrap();
    // One hatch for both areas, split by HATCHEDIT: the island stays with its area.
    let h = handle(&s.execute("hatch", &json!({ "points": [[1, 1], [21, 1]] })).unwrap());
    assert_eq!(hatch(&s, &h).loops.len(), 3);
    let r = s.execute("hatchedit", &json!({ "handles": [h.clone()], "separate": true, "style": "ignore" })).unwrap();
    assert_eq!(r["handles"].as_array().unwrap().len(), 1);
    let hs = all_hatches(&s);
    assert_eq!(hs.len(), 2);
    let mut loops: Vec<usize> = hs.iter().map(|(_, h)| h.loops.len()).collect();
    loops.sort();
    assert_eq!(loops, vec![1, 2]);
    assert!(hs.iter().all(|(_, h)| h.associative && h.style == 2));
    assert!(s.execute("hatchedit", &json!({ "handles": [h], "style": "odd" })).is_err());
    assert!(s.execute("hatch", &json!({ "points": [[21, 1]], "style": "odd" })).is_err());
    assert!(s.execute("hatch", &json!({ "points": [[21, 1]], "originMode": "middle" })).is_err());
}

fn pline(s: &mut Session, vertices: Value) -> String {
    handle(&s.execute("pline", &json!({ "vertices": vertices, "closed": true })).unwrap())
}

/// Hatch the closed polyline `from`, unlink the hatch, then link it to the object `to`.
fn relink(s: &mut Session, from: Value, to: &str) -> (Hatch, Value) {
    let old = pline(s, from);
    let h = handle(&s.execute("hatch", &json!({ "handles": [old] })).unwrap());
    s.execute("hatchedit", &json!({ "handles": [h.clone()], "associative": false })).unwrap();
    let v = s.execute("hatchedit", &json!({ "handles": [h.clone()], "associative": true, "boundary": [to] })).unwrap();
    (hatch(s, &h), v)
}

#[test]
fn hatchedit_refuses_a_boundary_with_other_edges() {
    let mut s = Session::new();
    // The same five corners, extents and area: one is notched from below, the other from above.
    let above = pline(&mut s, json!([[0, 0], [10, 0], [10, 10], [5, 5], [0, 10]]));
    let (h, v) = relink(&mut s, json!([[0, 0], [5, 5], [10, 0], [10, 10], [0, 10]]), &above);
    assert!(!h.associative && h.loops[0].sources.is_empty());
    assert_eq!(v["messages"].as_array().unwrap().len(), 1, "{v}");
}

/// An outline traced twice has the same edges, but the next edit would empty the hatch: two
/// turns cancel out.
#[test]
fn hatchedit_refuses_a_boundary_traced_twice() {
    let mut s = Session::new();
    let twice = pline(&mut s, json!([[0, 0], [10, 0], [10, 10], [0, 10], [0, 0], [10, 0], [10, 10], [0, 10]]));
    let (h, v) = relink(&mut s, json!([[0, 0], [10, 0], [10, 10], [0, 10]]), &twice);
    assert!(!h.associative && h.loops[0].sources.is_empty(), "{v}");
    // A small square with many short edges, where the lengths alone can't tell.
    let split = |per_side: usize, turns: usize| -> Value {
        let side = |i: usize| i as f64 / per_side as f64 * 0.01;
        let turn: Vec<[f64; 2]> = [[0.0, 0.0], [0.01, 0.0], [0.01, 0.01], [0.0, 0.01]]
            .into_iter()
            .zip([[1.0, 0.0], [0.0, 1.0], [-1.0, 0.0], [0.0, -1.0]])
            .flat_map(|([x, y], [dx, dy])| (0..per_side).map(move |i| [x + dx * side(i), y + dy * side(i)]))
            .collect();
        json!(turn.repeat(turns))
    };
    for (turns, linked) in [(2, false), (1, true)] {
        let mut s = Session::new();
        let to = pline(&mut s, split(32, turns));
        let (h, v) = relink(&mut s, split(64, 1), &to);
        assert_eq!(h.associative, linked, "{turns} turns: {v}");
    }
}

#[test]
fn hatchedit_links_a_boundary_drawn_another_way() {
    let eighth = (std::f64::consts::PI / 8.0).tan();
    let r = std::f64::consts::FRAC_1_SQRT_2;
    let notched = json!([[0, 0], [5, 5], [10, 0], [10, 10], [0, 10]]);
    let round = json!([[0, 0], { "p": [10, 0], "bulge": 1 }, [10, 10], [0, 10]]);
    let circle = json!([{ "p": [-1, 0], "bulge": 1 }, { "p": [1, 0], "bulge": 1 }]);
    // Two arcs with a radius of 375 000, 0.27 high.
    let (flat, half) = (0.0006, 0.000_299_999_973);
    let slot = json!([[0, 0], [1000, 0], [1000, 10], [0, 10], { "p": [0, 7], "bulge": flat }, [900, 7], { "p": [900, 3], "bulge": -flat }, [0, 3]]);
    for (from, to, what) in [
        (&notched, json!([[10, 10], [10, 0], [5, 5], [0, 0], [0, 10]]), "reversed, from another corner"),
        (&notched, json!([[0, 0], [2, 2], [5, 5], [10, 0], [10, 4], [10, 7], [10, 10], [0, 10]]), "split edges"),
        (&round, json!([[0, 0], { "p": [10, 0], "bulge": eighth }, { "p": [15, 5], "bulge": eighth }, [10, 10], [0, 10]]), "a split arc"),
        (&round, json!([[0, 10], { "p": [10, 10], "bulge": -eighth }, { "p": [15, 5], "bulge": -eighth }, [10, 0], [0, 0]]), "a split arc, reversed"),
        (&circle, json!([{ "p": [r, r], "bulge": 1 }, { "p": [-r, -r], "bulge": 1 }]), "a circle from another point"),
        (
            &slot,
            json!([
                [0, 0],
                [1000, 0],
                [1000, 10],
                [0, 10],
                { "p": [0, 7], "bulge": half },
                { "p": [450, 6.73], "bulge": half },
                [900, 7],
                { "p": [900, 3], "bulge": -half },
                { "p": [450, 2.73], "bulge": -half },
                [0, 3]
            ]),
            "split arcs with a large radius",
        ),
    ] {
        let mut s = Session::new();
        let to = pline(&mut s, to);
        let (h, v) = relink(&mut s, from.clone(), &to);
        assert!(h.associative, "{what}: {v}");
        assert_eq!(h.loops[0].sources, [Handle::parse_hex(&to).unwrap()], "{what}");
    }
}

#[test]
fn hatchedit_unlinks_relinks_and_recreates_boundaries() {
    let mut s = Session::new();
    let r = rect(&mut s, [0.0, 0.0], [4.0, 2.0]);
    let h = handle(&s.execute("hatch", &json!({ "handles": [r.clone()] })).unwrap());
    s.execute("hatchedit", &json!({ "handles": [h.clone()], "associative": false })).unwrap();
    assert!(!hatch(&s, &h).associative);
    // Linked again to the rectangle of the same shape, it follows it.
    s.execute("hatchedit", &json!({ "handles": [h.clone()], "associative": true })).unwrap();
    assert!(hatch(&s, &h).associative);
    s.execute("move", &json!({ "handles": [r.clone()], "delta": [10, 0] })).unwrap();
    assert_eq!(hatch(&s, &h).loops[0].vertices[0].p.x, 10.0);
    // With the boundary erased, a recreated boundary takes its place.
    s.execute("erase", &json!({ "handles": [r] })).unwrap();
    assert!(!hatch(&s, &h).associative);
    let v = s.execute("hatchedit", &json!({ "handles": [h.clone()], "associative": true })).unwrap();
    assert_eq!(v["messages"].as_array().unwrap().len(), 1, "nothing to link to");
    let v = s.execute("hatchedit", &json!({ "handles": [h.clone()], "recreate": "polyline", "associate": true })).unwrap();
    let p = v["handles"][0].as_str().unwrap().to_string();
    assert!(hatch(&s, &h).associative);
    s.execute("move", &json!({ "handles": [p], "delta": [0, 10] })).unwrap();
    assert_eq!(hatch(&s, &h).loops[0].vertices[0].p.y, 10.0);
    assert!(s.execute("hatchedit", &json!({ "handles": [h], "recreate": 5 })).is_err());
}

#[test]
fn hatchedit_needs_a_hatch() {
    let mut s = Session::new();
    let r = rect(&mut s, [0.0, 0.0], [4.0, 2.0]);
    assert!(s.execute("hatchedit", &json!({ "handles": [r], "scale": 2 })).is_err());
}

#[test]
fn hatchedit_adds_and_removes_boundary_loops() {
    let mut s = Session::new();
    let outer = rect(&mut s, [0.0, 0.0], [20.0, 20.0]);
    let island = rect(&mut s, [5.0, 5.0], [10.0, 10.0]);
    rect(&mut s, [30.0, 0.0], [40.0, 10.0]);
    let h = handle(&s.execute("hatch", &json!({ "handles": [outer] })).unwrap());
    s.execute("hatchedit", &json!({ "handles": [h.clone()], "addBoundary": [island.clone()], "addPoints": [[35, 5]] })).unwrap();
    let edited = hatch(&s, &h);
    assert_eq!(edited.loops.len(), 3);
    assert_eq!(edited.loops.iter().map(|l| l.outer).collect::<Vec<_>>(), vec![true, true, false]);
    assert!(edited.associative);
    assert_eq!(edited.loops[2].sources, vec![Handle::parse_hex(&island).unwrap()]);

    s.execute("hatchedit", &json!({ "handles": [h.clone()], "removeLoops": [2] })).unwrap();
    let edited = hatch(&s, &h);
    assert_eq!(edited.loops.len(), 2);
    assert!(edited.loops.iter().all(|l| l.outer));
    s.execute("undo", &json!({})).unwrap();
    assert_eq!(hatch(&s, &h).loops.len(), 3, "one edit is one undo step");
}

#[test]
fn hatchedit_added_object_boundary_stays_associative() {
    let mut s = Session::new();
    let outer = rect(&mut s, [0.0, 0.0], [20.0, 20.0]);
    let island = rect(&mut s, [5.0, 5.0], [10.0, 10.0]);
    let h = handle(&s.execute("hatch", &json!({ "handles": [outer] })).unwrap());
    s.execute("hatchedit", &json!({ "handles": [h.clone()], "addBoundary": [island.clone()] })).unwrap();
    let edited = hatch(&s, &h);
    assert!(edited.associative, "{edited:?}");
    assert_eq!(edited.loops.iter().map(|l| l.outer).collect::<Vec<_>>(), vec![true, false]);
    assert_eq!(edited.loops[1].sources, vec![Handle::parse_hex(&island).unwrap()]);
    s.execute("move", &json!({ "handles": [island], "delta": [1, 0] })).unwrap();
    assert_eq!(hatch(&s, &h).loops[1].vertices[0].p.x, 6.0);
}

#[test]
fn hatchedit_refuses_invalid_boundary_changes_without_editing() {
    let mut s = Session::new();
    let outer = rect(&mut s, [0.0, 0.0], [10.0, 10.0]);
    let h = handle(&s.execute("hatch", &json!({ "handles": [outer] })).unwrap());
    let before = hatch(&s, &h);
    for change in [
        json!({ "removeLoops": [0] }),
        json!({ "removeLoops": [9] }),
        json!({ "addBoundary": ["BAD-HANDLE"] }),
        json!({ "addPoints": [[f64::NAN, 1.0]] }),
    ] {
        let mut p = change.as_object().unwrap().clone();
        p.insert("handles".into(), json!([h.clone()]));
        p.insert("scale".into(), json!(2.0));
        assert!(s.execute("hatchedit", &Value::Object(p)).is_err());
        assert_eq!(hatch(&s, &h), before);
    }
}

#[test]
fn hatch_origin_and_separate_keywords_at_the_command_line() {
    let mut s = Session::new();
    rect(&mut s, [0.0, 0.0], [10.0, 10.0]);
    rect(&mut s, [20.0, 0.0], [30.0, 10.0]);
    s.script("-HATCH\nE\nO\nB\n1,1\n21,1\n\n").unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    let hs = all_hatches(&s);
    assert_eq!(hs.len(), 2, "separate hatches");
    let mut origins: Vec<f64> = hs.iter().map(|(_, h)| h.origin.x).collect();
    origins.sort_by(f64::total_cmp);
    assert_eq!(origins, vec![0.0, 20.0], "each from its own bottom-left corner");
}

#[test]
fn dash_hatchedit_options_at_the_command_line() {
    let mut s = Session::new();
    let r = rect(&mut s, [0.0, 0.0], [10.0, 10.0]);
    let h = handle(&s.execute("hatch", &json!({ "points": [[1, 1]] })).unwrap());
    s.set_selection(vec![Handle::parse_hex(&h).unwrap()]);
    s.script("-HATCHEDIT\nP\nANSI32\n2\n45\n").unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    let hh = hatch(&s, &h);
    assert_eq!((hh.pattern.as_str(), hh.scale), ("ANSI32", 2.0));
    assert!((hh.angle.to_degrees() - 45.0).abs() < 1e-9);
    s.set_selection(vec![Handle::parse_hex(&h).unwrap()]);
    s.script("-HATCHEDIT\nD\n").unwrap();
    assert!(!hatch(&s, &h).associative);
    s.set_selection(Vec::new());
    s.script("-HATCHEDIT\nW\n-1,-1\n11,11\nAS\n\n").unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert!(hatch(&s, &h).associative, "{:?}", s.log);
    assert_eq!(hatch(&s, &h).loops[0].sources, vec![Handle::parse_hex(&r).unwrap()]);
}

/// Review of #3916: HATCHEDIT's add Object counts the loops a pick closes, not its objects,
/// against the room a hatch has. On a hatch of 1999 loops, two squares of LINEs would make 2001:
/// that pick is taken back with the reason, and one square, the 2000th loop, still goes in.
#[test]
fn hatchedit_add_object_counts_the_loops_a_pick_closes() {
    let mut s = Session::new();
    for i in 0..1999 {
        s.execute("circle", &json!({ "center": [3.0 * f64::from(i), 0], "radius": 1 })).unwrap();
    }
    let circles: Vec<String> = s.doc().unwrap().model.handles().iter().map(|h| h.hex()).collect();
    let h = handle(&s.execute("hatch", &json!({ "handles": circles })).unwrap());
    assert_eq!(hatch(&s, &h).loops.len(), 1999);
    let square = |s: &mut Session, x: f64| {
        let before = s.doc().unwrap().model.handles();
        s.execute("line", &json!({ "points": [[x, 10], [x + 10.0, 10], [x + 10.0, 20], [x, 20], [x, 10]] })).unwrap();
        s.doc().unwrap().model.handles().into_iter().filter(|l| !before.contains(l)).collect::<Vec<Handle>>()
    };
    let (one, two) = (square(&mut s, 0.0), square(&mut s, 20.0));
    s.set_selection(vec![Handle::parse_hex(&h).unwrap()]);
    s.start("hatchedit").unwrap();
    s.input(Input::Keyword("add Object".into())).unwrap();
    s.input(Input::Pick(one.iter().chain(&two).copied().collect())).unwrap();
    assert!(s.log.iter().any(|l| l.contains("room for 1")), "{:?}", s.log);
    assert_eq!(hatch(&s, &h).loops.len(), 1999, "nothing is added");
    s.input(Input::Pick(one)).unwrap();
    assert_eq!(hatch(&s, &h).loops.len(), 2000, "{:?}", s.log.last());
}

#[test]
fn dash_hatchedit_adds_and_removes_boundaries() {
    let mut s = Session::new();
    let outer = rect(&mut s, [0.0, 0.0], [20.0, 20.0]);
    let island = rect(&mut s, [5.0, 5.0], [10.0, 10.0]);
    let h = handle(&s.execute("hatch", &json!({ "handles": [outer] })).unwrap());
    let selected = Handle::parse_hex(&h).unwrap();
    s.set_selection(vec![selected]);
    s.start("hatchedit").unwrap();
    s.input(Input::Keyword("add Object".into())).unwrap();
    s.input(Input::Pick(vec![Handle::parse_hex(&island).unwrap()])).unwrap();
    assert_eq!(hatch(&s, &h).loops.len(), 2);

    s.set_selection(vec![selected]);
    s.start("hatchedit").unwrap();
    s.input(Input::Keyword("remove Boundary".into())).unwrap();
    s.input(Input::Text("2".into())).unwrap();
    assert_eq!(hatch(&s, &h).loops.len(), 1);
}

#[test]
fn hatchedit_refuses_unknown_patterns_and_region_boundaries() {
    let mut s = Session::new();
    let r = rect(&mut s, [0.0, 0.0], [4.0, 2.0]);
    let h = handle(&s.execute("hatch", &json!({ "handles": [r] })).unwrap());
    let before = hatch(&s, &h).pattern;
    assert!(s.execute("hatchedit", &json!({ "handles": [h.clone()], "pattern": "NO-SUCH-PATTERN" })).is_err());
    assert_eq!(hatch(&s, &h).pattern, before);
    // Its own pattern, SOLID and library patterns are fine.
    s.execute("hatchedit", &json!({ "handles": [h.clone()], "pattern": before.to_lowercase() })).unwrap();
    s.execute("hatchedit", &json!({ "handles": [h.clone()], "pattern": "solid" })).unwrap();
    assert!(hatch(&s, &h).solid);
    // Region boundaries need REGION objects; the hatch is left as it was.
    assert!(s.execute("hatchedit", &json!({ "handles": [h], "recreate": "region" })).is_err());
}

#[test]
fn multiline_wall_hatch_keeps_the_room_as_an_island() {
    // A closed multiline wall: picking inside the wall hatches the band between its outer and
    // inner lines; the room the inner lines enclose is an island, not filled.
    let mut s = Session::new();
    s.execute("mline", &json!({ "points": [[0, 0], [10, 0], [10, 10], [0, 10]], "closed": true, "scale": 1, "justification": "zero" })).unwrap();
    let h = handle(&s.execute("hatch", &json!({ "points": [[0, 5]], "pattern": "SOLID" })).unwrap());
    assert_eq!(hatch(&s, &h).loops.len(), 2, "outer face + the room as an island");
}

/// A drawing with more curves than the boundary search takes at once, far from the origin.
fn crowded(s: &mut Session) {
    let d = s.doc_mut().unwrap();
    for i in 0..70_000u32 {
        let (x, y) = (1000.0 + f64::from(i % 500) * 3.0, 1000.0 + f64::from(i / 500) * 3.0);
        let line = Line { a: Vec3::new(x, y, 0.0), b: Vec3::new(x + 1.0, y + 1.0, 0.0) };
        d.add(&Space::Model, Common::default(), EntityKind::Line(line)).unwrap();
    }
}

#[test]
fn pick_point_in_a_crowded_drawing_finds_the_boundary() {
    // #1014: the whole drawing went into the boundary search, which gives up above its cap.
    let mut s = Session::new();
    crowded(&mut s);
    let r = rect(&mut s, [0.0, 0.0], [10.0, 10.0]);
    let island = rect(&mut s, [4.0, 4.0], [6.0, 6.0]);
    let h = handle(&s.execute("hatch", &json!({ "points": [[2, 2]], "pattern": "SOLID" })).unwrap());
    let hh = hatch(&s, &h);
    assert_eq!(hh.loops.len(), 2, "outer loop and island");
    assert_eq!(hh.loops[0].sources, vec![Handle::parse_hex(&r).unwrap()]);
    assert_eq!(hh.loops[1].sources, vec![Handle::parse_hex(&island).unwrap()]);
    // A boundary much larger than the first windows around the point, made of separate lines.
    for pts in [[[-900, -900], [900, -900]], [[900, -900], [900, 900]], [[900, 900], [-900, 900]], [[-900, 900], [-900, -900]]] {
        s.execute("line", &json!({ "points": pts })).unwrap();
    }
    let big = handle(&s.execute("hatch", &json!({ "points": [[-500, -500]], "pattern": "SOLID" })).unwrap());
    let bh = hatch(&s, &big);
    assert_eq!(bh.loops[0].sources.len(), 4);
    assert_eq!(bh.loops.len(), 3, "the rectangle and the square nested in it are islands");
    // No boundary at all, and one inside the crowd: errors, never a hang or a panic.
    assert!(s.execute("hatch", &json!({ "points": [[-5000, -5000]] })).is_err());
    assert!(s.execute("hatch", &json!({ "points": [[1700.2, 1200.9]] })).is_err());
}

#[test]
fn a_gap_bridge_chain_from_outside_the_search_window_does_not_close_the_boundary() {
    // A square whose right side has a 0.8 gap, HPGAPTOL 1, and free line ends above it, in x
    // order: w, x, y. Gap bridges go greedily, so in the whole drawing w takes x, y takes the
    // gap's upper end and the square stays open: no boundary. The drawing is 896 x 896, so one
    // of the windows around the pick reaches 7 units out, holds the square with a margin of
    // the gap and every line but w's; without w, x takes y, the gap closes, and the search
    // must not stop at that square.
    let mut s = Session::new();
    s.execute("setvar", &json!({ "name": "HPGAPTOL", "value": 1 })).unwrap();
    let mut lines = Vec::new();
    for pts in [
        [[0.0, 0.0], [10.0, 0.0]],
        [[0.0, 0.0], [0.0, 10.0]],
        [[0.0, 10.0], [10.0, 10.0]],
        [[10.0, 0.0], [10.0, 9.0]],
        [[10.0, 10.0], [10.0, 9.8]],
        [[9.7, 10.6], [11.5, 10.6]], // y
        [[8.0, 11.4], [9.2, 11.4]],  // x
        [[8.9, 12.3], [8.9, 13.5]],  // w
        [[895.0, 895.0], [896.0, 896.0]],
    ] {
        lines.push(s.execute("line", &json!({ "points": pts })).unwrap()["handles"][0].clone());
    }
    let e = s.execute("hatch", &json!({ "points": [[5, 5]], "pattern": "SOLID" })).unwrap_err();
    assert_eq!(e.to_string(), "Valid hatch boundary not found.");
    // Without the line that starts the chain, the gap closes in the whole drawing too.
    s.execute("erase", &json!({ "handles": [lines[7]] })).unwrap();
    let h = handle(&s.execute("hatch", &json!({ "points": [[5, 5]], "pattern": "SOLID" })).unwrap());
    assert_eq!(hatch(&s, &h).loops[0].sources.len(), 5, "the square's five lines, bridged");
}

/// A hatch in the current space without its outline.
fn lone_hatch(s: &mut Session) -> String {
    let r = rect(s, [0.0, 0.0], [4.0, 2.0]);
    let h = handle(&s.execute("hatch", &json!({ "handles": [r.clone()], "associative": false })).unwrap());
    s.execute("erase", &json!({ "handles": [r] })).unwrap();
    h
}

#[test]
fn recreating_a_boundary_refuses_a_hatch_of_another_space_before_any_change() {
    let mut s = Session::new();
    let in_model = lone_hatch(&mut s);
    s.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
    let in_layout = lone_hatch(&mut s);
    let state = |s: &Session| (s.doc().unwrap().entity_count(), hatch(s, &in_model), hatch(s, &in_layout));
    let before = state(&s);
    // The hatch of the current space first: it must not be changed before the other is refused.
    for hs in [vec![&in_model], vec![&in_layout, &in_model]] {
        for associate in [false, true] {
            let e = s.execute("hatchedit", &json!({ "handles": hs, "recreate": "polyline", "associate": associate, "scale": 2 })).unwrap_err();
            assert!(e.to_string().contains("not in the current space"), "{e}");
            assert_eq!(state(&s), before, "{hs:?}, associate {associate}");
        }
    }
    // -HATCHEDIT with that hatch selected ends with the same message.
    for answer in ["No", "Yes"] {
        let logged = s.log.len();
        s.set_selection(vec![Handle::parse_hex(&in_model).unwrap()]);
        s.start("hatchedit").unwrap();
        for k in ["recreate Boundary", "Polyline", answer] {
            s.input(Input::Keyword(k.into())).unwrap();
        }
        assert!(s.running.is_none(), "{}", s.prompt_text());
        assert!(s.log[logged..].iter().any(|m| m.contains("not in the current space")), "{:?}", &s.log[logged..]);
        assert_eq!(state(&s), before, "-HATCHEDIT, link {answer}");
    }
    // Edits that add no boundary still reach a hatch of another space.
    s.execute("hatchedit", &json!({ "handles": [in_model], "scale": 2 })).unwrap();
    assert_ne!(hatch(&s, &in_model).scale, hatch(&s, &in_layout).scale);
    // In its own space, here a layout, the boundary is made there and linked.
    let v = s.execute("hatchedit", &json!({ "handles": [in_layout], "recreate": "polyline", "associate": true })).unwrap();
    let made = Handle::parse_hex(v["handles"][0].as_str().unwrap()).unwrap();
    assert_eq!(s.doc().unwrap().space_of(made), Some(s.space()));
    assert_eq!(hatch(&s, &in_layout).loops[0].sources, [made]);
}
