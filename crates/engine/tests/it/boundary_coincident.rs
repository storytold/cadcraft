//! BOUNDARY and HATCH where curves lie on the same circle: the flattened chords of the two cross
//! each other, so the traced outline switches between them (#5306).

use cadcraft_engine::Session;
use cadcraft_engine::doc::{EntityKind, Handle};
use cadcraft_engine::geom::{PolyVertex, Polyline, Vec2, shoelace};
use serde_json::{Value, json};

/// Two circles of radius 50, 60 apart, and the lens they share.
fn circles() -> Session {
    let mut s = Session::new();
    s.execute("circle", &json!({"center": [0, 0], "radius": 50})).unwrap();
    s.execute("circle", &json!({"center": [60, 0], "radius": 50})).unwrap();
    s
}

fn last_handle(s: &Session) -> Handle {
    s.doc().unwrap().model.iter().last().unwrap().handle
}

/// The vertices of the polyline `boundary` makes at `point`.
fn boundary(s: &mut Session, point: [f64; 2]) -> Vec<PolyVertex> {
    let before = s.doc().unwrap().model.iter().count();
    s.execute("boundary", &json!({"points": [point]})).unwrap();
    assert_eq!(s.doc().unwrap().model.iter().count(), before + 1, "one new polyline");
    match &s.doc().unwrap().model.iter().last().unwrap().kind {
        EntityKind::LwPolyline(p) => p.vertices.clone(),
        other => panic!("not a polyline: {other:?}"),
    }
}

fn area(vs: &[PolyVertex]) -> f64 {
    shoelace(&Polyline { vertices: vs.to_vec(), closed: true }.tessellate(1e-4)).abs()
}

/// The lens of the two circles: two arcs, whatever else lies on them.
fn assert_lens(vs: &[PolyVertex]) {
    assert_eq!(vs.len(), 2, "{vs:?}");
    assert!(vs.iter().all(|v| v.bulge != 0.0), "{vs:?}");
    // 2 r² acos(d / 2r) - d / 2 √(4r² - d²) with r = 50 and d = 60.
    let lens = 2.0 * 2500.0 * 0.6_f64.acos() - 30.0 * 6400.0_f64.sqrt();
    assert!((area(vs) - lens).abs() < 0.1, "area {} expected {lens}", area(vs));
}

#[test]
fn a_second_and_third_boundary_pick_give_the_same_two_arcs() {
    let mut s = circles();
    for _ in 0..3 {
        assert_lens(&boundary(&mut s, [30.0, 0.0]));
    }
}

#[test]
fn a_hatch_over_a_boundary_has_two_arcs_and_keeps_every_source() {
    let mut s = circles();
    let mut expected: Vec<Handle> = s.doc().unwrap().model.iter().map(|e| e.handle).collect();
    assert_lens(&boundary(&mut s, [30.0, 0.0]));
    expected.push(last_handle(&s));
    let made = s.execute("hatch", &json!({"points": [[30, 0]]})).unwrap();
    let hatch = Handle::parse_hex(made["handle"].as_str().unwrap()).unwrap();
    // A hatch is drawn behind its boundary, so it is not the last object.
    let EntityKind::Hatch(h) = &s.doc().unwrap().entity(hatch).unwrap().kind else { panic!("not a hatch") };
    let [outline] = h.loops.as_slice() else { panic!("one loop: {:?}", h.loops) };
    assert_lens(&outline.vertices);
    let mut sources = outline.sources.clone();
    sources.sort_unstable();
    expected.sort_unstable();
    assert_eq!(sources, expected);
}

#[test]
fn curves_lying_on_part_of_a_circle_do_not_break_the_first_pick() {
    // An arc of the first circle, and a polyline arc of it: each is flattened from another angle
    // than the circle.
    let parts: [(&str, Value); 2] = [
        ("arc", json!({"center": [0, 0], "radius": 50, "start": -30, "end": 30})),
        ("pline", json!({"vertices": [{"p": [43.301_270_189_221_93, -25.0], "bulge": 0.267_949_192_431_122_7}, [43.301_270_189_221_93, 25.0]]})),
    ];
    for (command, params) in parts {
        let mut s = circles();
        s.execute(command, &params).unwrap();
        assert_lens(&boundary(&mut s, [30.0, 0.0]));
    }
}

#[test]
fn an_arc_from_the_circles_own_start_does_not_break_the_pick() {
    // Same start as the circle's flattening, another sweep: the chord step differs.
    let mut s = circles();
    s.execute("arc", &json!({"center": [0, 0], "radius": 50, "start": 0, "end": 50})).unwrap();
    assert_lens(&boundary(&mut s, [30.0, 0.0]));
}

#[test]
fn arcs_boundaries_picked_again_stay_two_arcs() {
    let mut s = Session::new();
    s.execute("arc", &json!({"center": [0, 0], "radius": 50, "start": -60, "end": 60})).unwrap();
    s.execute("arc", &json!({"center": [60, 0], "radius": 50, "start": 120, "end": 240})).unwrap();
    for _ in 0..3 {
        assert_lens(&boundary(&mut s, [30.0, 0.0]));
    }
}

#[test]
fn a_circle_inside_the_area_stays_an_island_of_its_own() {
    let mut s = circles();
    s.execute("circle", &json!({"center": [30, 0], "radius": 5})).unwrap();
    let before = s.doc().unwrap().model.len();
    s.execute("boundary", &json!({"points": [[30, 20]]})).unwrap();
    let loops: Vec<_> = s
        .doc()
        .unwrap()
        .model
        .iter()
        .skip(before)
        .map(|e| if let EntityKind::LwPolyline(p) = &e.kind { p.vertices.clone() } else { panic!("not a polyline: {:?}", e.kind) })
        .collect();
    let [outer, island] = loops.as_slice() else { panic!("two loops: {loops:?}") };
    assert_lens(outer);
    assert!((area(island) - std::f64::consts::PI * 25.0).abs() < 0.1, "area {}", area(island));
}

#[test]
fn a_circle_drawn_inside_close_to_another_stays_a_separate_curve() {
    // A circle 0.5 inside the first one: not the same curve, so the outline follows it.
    let mut s = circles();
    s.execute("circle", &json!({"center": [0, 0], "radius": 49.5})).unwrap();
    let vs = boundary(&mut s, [30.0, 0.0]);
    assert_eq!(vs.len(), 2, "{vs:?}");
    // The lens of radius 49.5 and radius 50 centred 60 apart is smaller than the 50/50 one.
    let lens = 2.0 * 2500.0 * 0.6_f64.acos() - 30.0 * 6400.0_f64.sqrt();
    assert!(area(&vs) < lens - 10.0, "area {}", area(&vs));
}

#[test]
fn two_arcs_of_one_circle_inside_the_area_do_not_become_the_circle() {
    // The chords of the two arcs cross, so they enclose a sliver along the curve: an island with
    // next to no area, not a disc that isn't in the drawing.
    let mut s = Session::new();
    s.execute("rectang", &json!({"p1": [0, 0], "p2": [200, 200]})).unwrap();
    s.execute("arc", &json!({"center": [100, 100], "radius": 50, "start": 0, "end": 90})).unwrap();
    s.execute("arc", &json!({"center": [100, 100], "radius": 50, "start": 10, "end": 80})).unwrap();
    let made = s.execute("hatch", &json!({"points": [[20, 20]]})).unwrap();
    let hatch = Handle::parse_hex(made["handle"].as_str().unwrap()).unwrap();
    let EntityKind::Hatch(h) = &s.doc().unwrap().entity(hatch).unwrap().kind else { panic!("not a hatch") };
    let mut areas: Vec<f64> = h.loops.iter().map(|l| area(&l.vertices)).collect();
    areas.sort_unstable_by(f64::total_cmp);
    assert!(areas.pop().is_some_and(|a| (a - 40_000.0).abs() < 1e-6), "the rectangle");
    assert!(areas.iter().all(|a| *a < 1.0), "{areas:?}");
}

#[test]
fn a_circle_joined_to_the_outline_by_a_line_stays_unhatched() {
    // The outline runs in along the line, all the way round the circle and back out: the circle as
    // two half arcs, and as one object.
    let arc = |start: i32, end: i32| ("arc", json!({"center": [100, 100], "radius": 50, "start": start, "end": end}));
    let circle = ("circle", json!({"center": [100, 100], "radius": 50}));
    for curves in [vec![arc(0, 180), arc(180, 360)], vec![circle]] {
        let mut s = Session::new();
        s.execute("rectang", &json!({"p1": [0, 0], "p2": [200, 200]})).unwrap();
        for (command, params) in &curves {
            s.execute(command, params).unwrap();
        }
        let (sin, cos) = 200.0_f64.to_radians().sin_cos();
        let y = 100.0 + 50.0 * sin;
        s.execute("line", &json!({"points": [[0, y], [100.0 + 50.0 * cos, y]]})).unwrap();
        let made = s.execute("hatch", &json!({"points": [[20, 20]]})).unwrap();
        let hatch = Handle::parse_hex(made["handle"].as_str().unwrap()).unwrap();
        let EntityKind::Hatch(h) = &s.doc().unwrap().entity(hatch).unwrap().kind else { panic!("not a hatch") };
        let drawn = cadcraft_engine::render::hatch_fill_loops(h, 1e-3);
        let filled = |x: f64, y: f64| drawn.iter().filter(|l| cadcraft_engine::geom::point_in_polygon(l, Vec2::new(x, y))).count() % 2 == 1;
        for (x, y) in [(100.0, 100.0), (60.0, 110.0), (140.0, 90.0), (100.0, 55.0), (100.0, 145.0)] {
            assert!(!filled(x, y), "{curves:?}: hatched at {x}, {y}");
        }
        for (x, y) in [(20.0, 20.0), (100.0, 40.0), (100.0, 160.0), (180.0, 100.0)] {
            assert!(filled(x, y), "{curves:?}: not hatched at {x}, {y}");
        }
    }
}
