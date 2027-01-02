use cadcraft_doc::{EntityKind, Handle, Space};
use cadcraft_geom::{Arc, Line, PolyVertex, Polyline, Segment, Vec2, Vec3};
use serde_json::{Value, json};

use super::Chain;
use crate::Session;

fn last(s: &Session) -> EntityKind {
    s.doc().unwrap().model.last().unwrap().kind.clone()
}

fn kind(s: &Session, h: &str) -> EntityKind {
    s.doc().unwrap().entity(Handle::parse_hex(h).unwrap()).unwrap().kind.clone()
}

fn h(r: &Value) -> String {
    r["handle"].as_str().or_else(|| r["handles"][0].as_str()).unwrap().to_string()
}

fn near(a: Vec2, x: f64, y: f64) -> bool {
    a.near(Vec2::new(x, y), 1e-6)
}

fn pline(s: &mut Session, pts: Value, closed: bool) -> String {
    h(&s.execute("pline", &json!({"vertices": pts, "closed": closed})).unwrap())
}

fn poly(k: &EntityKind) -> cadcraft_doc::LwPolyline {
    match k {
        EntityKind::LwPolyline(p) => p.clone(),
        k => panic!("not a polyline: {k:?}"),
    }
}

fn arc_of(k: &EntityKind) -> Arc {
    match k {
        EntityKind::Arc(a) => Arc::new(a.center.xy(), a.radius, a.start, a.end),
        k => panic!("not an arc: {k:?}"),
    }
}

// ---------------- PEDIT ----------------

#[test]
fn pedit_json_options() {
    let mut s = Session::new();
    let p = pline(&mut s, json!([[0, 0], [10, 0], [10, 10], [0, 10]]), false);
    s.execute("pedit", &json!({"handle": p, "option": "close"})).unwrap();
    assert!(poly(&kind(&s, &p)).closed);
    s.execute("pedit", &json!({"handle": p, "option": "open"})).unwrap();
    assert!(!poly(&kind(&s, &p)).closed);
    s.execute("pedit", &json!({"handle": p, "option": "width", "width": 0.5})).unwrap();
    assert_eq!(poly(&kind(&s, &p)).const_width, 0.5);
    s.execute("pedit", &json!({"handle": p, "option": "fit"})).unwrap();
    let f = poly(&kind(&s, &p));
    assert_eq!(f.vertices.len(), 7);
    assert!(f.vertices.iter().take(6).all(|v| v.bulge.abs() > 1e-6), "fit curve is all arcs");
    // Tangent continuity at an original vertex.
    let segs = Polyline { vertices: f.vertices.clone(), closed: false }.segments();
    assert!(segs[1].tangent(1.0).near(segs[2].tangent(0.0), 1e-6));
    assert!(near(f.vertices[2].p, 10.0, 0.0), "original vertices are kept");
    s.execute("pedit", &json!({"handle": p, "option": "decurve"})).unwrap();
    assert!(poly(&kind(&s, &p)).vertices.iter().all(|v| v.bulge == 0.0));
    let q = pline(&mut s, json!([[0, 20], [10, 20], [10, 30], [0, 30]]), false);
    s.execute("pedit", &json!({"handle": q, "option": "spline"})).unwrap();
    let sp = poly(&kind(&s, &q));
    assert_eq!(sp.vertices.len(), 25);
    assert!(near(sp.vertices[0].p, 0.0, 20.0) && near(sp.vertices[24].p, 0.0, 30.0));
    s.execute("pedit", &json!({"handle": q, "option": "reverse"})).unwrap();
    assert!(near(poly(&kind(&s, &q)).vertices[0].p, 0.0, 30.0));
    s.execute("pedit", &json!({"handle": q, "option": "ltypegen"})).unwrap();
    assert!(poly(&kind(&s, &q)).plinegen);
    // Vertex editing.
    let r = pline(&mut s, json!([[0, 50], [5, 50], [10, 50]]), false);
    s.execute("pedit", &json!({"handle": r, "option": "vertex", "action": "move", "index": 1, "to": [5, 55]})).unwrap();
    assert!(near(poly(&kind(&s, &r)).vertices[1].p, 5.0, 55.0));
    s.execute("pedit", &json!({"handle": r, "option": "vertex", "action": "insert", "index": 0, "to": [2, 52]})).unwrap();
    assert_eq!(poly(&kind(&s, &r)).vertices.len(), 4);
    s.execute("pedit", &json!({"handle": r, "option": "vertex", "action": "width", "index": 0, "startWidth": 1, "endWidth": 0})).unwrap();
    assert_eq!(poly(&kind(&s, &r)).vertices[0].start_width, 1.0);
    assert!(s.execute("pedit", &json!({"handle": r, "option": "vertex", "index": 99, "to": [0, 0]})).is_err());
    assert!(s.execute("pedit", &json!({"handle": r, "option": "bogus"})).is_err());
    // A line is converted, then joined with a touching arc and polyline.
    let l = h(&s.execute("line", &json!({"points": [[0, 100], [10, 100]]})).unwrap());
    let a = h(&s.execute("arc", &json!({"center": [10, 105], "radius": 5, "start": -90, "end": 90})).unwrap());
    let far = h(&s.execute("line", &json!({"points": [[50, 50], [60, 60]]})).unwrap());
    let tail = pline(&mut s, json!([[10, 110], [0, 110]]), false);
    let r = s.execute("pedit", &json!({"handle": l, "option": "join", "handles2": [a, tail, far]})).unwrap();
    assert_eq!(r["joined"], 2);
    let j = poly(&kind(&s, &l));
    assert_eq!(j.vertices.len(), 4);
    assert!(j.vertices[1].bulge > 0.9);
    assert!(s.doc().unwrap().entity(Handle::parse_hex(&far).unwrap()).is_some(), "unconnected objects stay");
    let c = h(&s.execute("circle", &json!({"center": [0, 0], "radius": 1})).unwrap());
    assert!(s.execute("pedit", &json!({"handle": c, "option": "close"})).is_err());
}

fn spline_taper_frame(s: &mut Session, start: f64, end: f64) -> String {
    pline(
        s,
        json!([
            {"p": [0, 0], "startWidth": start, "endWidth": 1.0},
            {"p": [3, 5], "startWidth": 1.0, "endWidth": 0.5},
            {"p": [7, -2], "startWidth": 0.5, "endWidth": end},
            {"p": [12, 3]},
        ]),
        false,
    )
}

fn assert_spline_taper(p: &cadcraft_doc::LwPolyline, start: f64, end: f64) {
    assert!(!p.closed && p.vertices.len() > 4);
    let (_, segments) = p.vertices.split_last().unwrap();
    assert_eq!(segments.first().unwrap().start_width, start, "first segment width");
    assert_eq!(segments.last().unwrap().end_width, end, "last segment width");
    assert!(segments.windows(2).all(|pair| (pair[0].end_width - pair[1].start_width).abs() < 1e-9));
    let lower = start.min(end);
    let upper = start.max(end);
    let bounds = (lower - 1e-9)..=(upper + 1e-9);
    for segment in segments {
        assert!(bounds.contains(&segment.start_width) && bounds.contains(&segment.end_width));
        let change = segment.end_width - segment.start_width;
        assert!(change * (end - start).signum() >= -1e-9);
    }
    if lower < upper {
        let middle = segments.len() / 2;
        let length = |vertices: &[PolyVertex]| vertices.windows(2).map(|pair| pair[0].p.dist(pair[1].p)).sum::<f64>();
        let length_fraction = length(&p.vertices[..=middle]) / length(&p.vertices);
        let index_fraction = middle as f64 / segments.len() as f64;
        assert!((length_fraction - index_fraction).abs() > 0.01, "the fixture must have uneven sample spacing");
        let expected = start + (end - start) * length_fraction;
        let actual = segments[middle].start_width;
        assert!((actual - expected).abs() < 1e-9, "width {actual} at sampled length fraction {length_fraction} should be {expected}");
    }
}

#[test]
fn pedit_spline_tapers_between_open_frame_widths() {
    for (start, end, reversed) in [(2.0, 1.0, false), (0.0, 2.0, false), (2.0, 0.0, false), (2.0, 2.0, false), (0.0, 0.0, false), (2.0, 1.0, true)] {
        let mut s = Session::new();
        let handle = spline_taper_frame(&mut s, start, end);
        if reversed {
            s.execute("pedit", &json!({"handle": handle, "option": "reverse"})).unwrap();
        }
        s.execute("pedit", &json!({"handle": handle, "option": "spline"})).unwrap();
        let (start, end) = if reversed { (end, start) } else { (start, end) };
        assert_spline_taper(&poly(&kind(&s, &handle)), start, end);
    }
}

#[test]
fn pedit_spline_typed_taper_survives_dxf_roundtrip() {
    let mut s = Session::new();
    let handle = spline_taper_frame(&mut s, 2.0, 1.0);
    s.cmdline("pedit 0,0 s").unwrap();
    s.cmdline("").unwrap();
    assert_spline_taper(&poly(&kind(&s, &handle)), 2.0, 1.0);

    let dxf = cadcraft_io::write_dxf(s.doc().unwrap());
    let read = cadcraft_io::read_dxf(dxf.as_bytes()).unwrap();
    let entity = read.entity(Handle::parse_hex(&handle).unwrap()).unwrap();
    assert_spline_taper(&poly(&entity.kind), 2.0, 1.0);
}

#[test]
fn pedit_spline_preserves_uniform_widths_and_short_frames() {
    for closed in [false, true] {
        let mut s = Session::new();
        let frame = json!({"points": [[0, 0], [3, 5], [7, -2], [12, 3]], "width": 2.0, "closed": closed});
        let handle = h(&s.execute("pline", &frame).unwrap());
        s.execute("pedit", &json!({"handle": handle, "option": "spline"})).unwrap();
        let spline = poly(&kind(&s, &handle));
        assert_eq!(spline.const_width, 2.0);
        assert_eq!(spline.closed, closed);
        assert!(spline.vertices.len() > 4);
    }

    let mut s = Session::new();
    let handle = pline(&mut s, json!([{"p": [0, 0], "startWidth": 2.0, "endWidth": 1.0}, {"p": [3, 5]}]), false);
    let before = poly(&kind(&s, &handle));
    s.execute("pedit", &json!({"handle": handle, "option": "spline"})).unwrap();
    assert_eq!(poly(&kind(&s, &handle)), before);
}

#[test]
fn join_keeps_selected_objects_outside_the_chain() {
    let mut s = Session::new();
    let a = h(&s.execute("line", &json!({"points": [[0, 0], [5, 0]]})).unwrap());
    let b = h(&s.execute("line", &json!({"points": [[5, 0], [5, 5]]})).unwrap());
    let far = h(&s.execute("line", &json!({"points": [[50, 50], [60, 60]]})).unwrap());
    let c = h(&s.execute("circle", &json!({"center": [50, 50], "radius": 2})).unwrap());
    let r = s.execute("join", &json!({"handles": [a, b, far, c]})).unwrap();
    let joined = r["handle"].as_str().unwrap().to_string();
    assert_eq!(poly(&kind(&s, &joined)).vertices.len(), 3);
    let d = s.doc().unwrap();
    assert!(d.entity(Handle::parse_hex(&a).unwrap()).is_none());
    assert!(d.entity(Handle::parse_hex(&b).unwrap()).is_none());
    assert!(d.entity(Handle::parse_hex(&far).unwrap()).is_some(), "unconnected line stays");
    assert!(d.entity(Handle::parse_hex(&c).unwrap()).is_some(), "unrelated circle stays");
}

#[test]
fn join_multiple_polygons_simultaneously() {
    let mut s = Session::new();
    // Square 1 (4 lines)
    let s1_1 = h(&s.execute("line", &json!({"points": [[0, 0], [10, 0]]})).unwrap());
    let s1_2 = h(&s.execute("line", &json!({"points": [[10, 0], [10, 10]]})).unwrap());
    let s1_3 = h(&s.execute("line", &json!({"points": [[10, 10], [0, 10]]})).unwrap());
    let s1_4 = h(&s.execute("line", &json!({"points": [[0, 10], [0, 0]]})).unwrap());

    // Square 2 (4 lines)
    let s2_1 = h(&s.execute("line", &json!({"points": [[20, 0], [30, 0]]})).unwrap());
    let s2_2 = h(&s.execute("line", &json!({"points": [[30, 0], [30, 10]]})).unwrap());
    let s2_3 = h(&s.execute("line", &json!({"points": [[30, 10], [20, 10]]})).unwrap());
    let s2_4 = h(&s.execute("line", &json!({"points": [[20, 10], [20, 0]]})).unwrap());

    // Open line strip (3 lines)
    let o_1 = h(&s.execute("line", &json!({"points": [[40, 0], [50, 0]]})).unwrap());
    let o_2 = h(&s.execute("line", &json!({"points": [[50, 0], [50, 5]]})).unwrap());
    let o_3 = h(&s.execute("line", &json!({"points": [[50, 5], [60, 5]]})).unwrap());

    // Unconnected line
    let far = h(&s.execute("line", &json!({"points": [[100, 100], [110, 110]]})).unwrap());

    let all_handles = [
        s1_1.clone(),
        s1_2.clone(),
        s1_3.clone(),
        s1_4.clone(),
        s2_1.clone(),
        s2_2.clone(),
        s2_3.clone(),
        s2_4.clone(),
        o_1.clone(),
        o_2.clone(),
        o_3.clone(),
        far.clone(),
    ];

    let r = s.execute("join", &json!({"handles": all_handles})).unwrap();
    let created = r["handles"].as_array().unwrap();
    assert_eq!(created.len(), 3, "expected 3 polylines: square 1, square 2, and open strip");
    assert_eq!(r["handle"].as_str(), created.first().and_then(|h| h.as_str()), "`handle` is the first result");

    let d = s.doc().unwrap();
    // 11 source lines are consumed
    for hex in [&s1_1, &s1_2, &s1_3, &s1_4, &s2_1, &s2_2, &s2_3, &s2_4, &o_1, &o_2, &o_3] {
        assert!(d.entity(Handle::parse_hex(hex).unwrap()).is_none());
    }
    // Unconnected line stays
    assert!(d.entity(Handle::parse_hex(&far).unwrap()).is_some());

    // Check closed squares and open polyline
    let mut closed_count = 0;
    let mut open_count = 0;
    for h_val in created {
        let hex = h_val.as_str().unwrap();
        let p = poly(&kind(&s, hex));
        if p.closed {
            closed_count += 1;
            assert_eq!(p.vertices.len(), 4);
        } else {
            open_count += 1;
            assert_eq!(p.vertices.len(), 4);
        }
    }
    assert_eq!(closed_count, 2);
    assert_eq!(open_count, 1);
}

/// A line between two points given with their heights.
fn line_at(s: &mut Session, [a, b]: [[f64; 3]; 2]) -> String {
    let hex = h(&s.execute("line", &json!({ "points": [[a[0], a[1]], [b[0], b[1]]] })).unwrap());
    s.doc_mut()
        .unwrap()
        .modify_entity(cadcraft_doc::Handle::parse_hex(&hex).unwrap(), |e| {
            if let EntityKind::Line(l) = &mut e.kind {
                (l.a.z, l.b.z) = (a[2], b[2]);
            }
        })
        .unwrap();
    hex
}

/// Only the first object's chain may flatten sloped lines: later chains leave them as they are.
#[test]
fn join_later_chains_leave_sloped_lines_alone() {
    let mut s = Session::new();
    let picks: Vec<String> = [
        [[0.0, 0.0, 0.0], [5.0, 0.0, 0.0]],
        [[5.0, 0.0, 0.0], [5.0, 5.0, 0.0]],
        [[20.0, 0.0, 0.0], [25.0, 0.0, 5.0]],
        [[25.0, 0.0, 5.0], [30.0, 0.0, 10.0]],
    ]
    .into_iter()
    .map(|ends| line_at(&mut s, ends))
    .collect();
    let sloped: Vec<EntityKind> = picks[2..].iter().map(|p| kind(&s, p)).collect();

    let r = s.execute("join", &json!({ "handles": picks })).unwrap();
    assert_eq!(r["handles"].as_array().unwrap().len(), 1, "only the level lines join");
    for (p, before) in picks[2..].iter().zip(sloped) {
        assert_eq!(kind(&s, p), before);
    }
}

/// A first pick that joins nothing stays; the chains among the later picks are still made, and
/// sloped lines among them are still left alone.
#[test]
fn join_goes_on_past_an_isolated_first_pick() {
    let mut s = Session::new();
    let picks: Vec<String> = [
        [[100.0, 100.0, 0.0], [110.0, 110.0, 0.0]],
        [[20.0, 0.0, 0.0], [25.0, 0.0, 5.0]],
        [[25.0, 0.0, 5.0], [30.0, 0.0, 10.0]],
        [[0.0, 0.0, 0.0], [5.0, 0.0, 0.0]],
        [[5.0, 0.0, 0.0], [5.0, 5.0, 0.0]],
    ]
    .into_iter()
    .map(|ends| line_at(&mut s, ends))
    .collect();
    let kept: Vec<EntityKind> = picks[..3].iter().map(|p| kind(&s, p)).collect();

    let r = s.execute("join", &json!({ "handles": picks })).unwrap();
    assert_eq!(r["handles"].as_array().unwrap().len(), 1, "the level lines join");
    for (p, before) in picks[..3].iter().zip(kept) {
        assert_eq!(kind(&s, p), before);
    }
}

/// A chain that consumes only part of a source polyline must not delete the entity and lose the
/// segments left out (a self-touching open polyline with a tail).
#[test]
fn join_partial_owner_rejected_to_prevent_loss() {
    let mut s = Session::new();
    // Open polyline with loop (0,0 -> 10,0 -> 10,10 -> 0,0) and tail (0,0 -> 0,-10)
    let p = pline(&mut s, json!([[0, 0], [10, 0], [10, 10], [0, 0], [0, -10]]), false);
    let far = h(&s.execute("line", &json!({"points": [[100, 100], [110, 110]]})).unwrap());

    // JOIN should reject because the polyline is not fully consumed into a clean chain
    let r = s.execute("join", &json!({"handles": [p.clone(), far.clone()]}));
    assert!(r.is_err());

    // Both entities remain intact in document
    let d = s.doc().unwrap();
    assert!(d.entity(Handle::parse_hex(&p).unwrap()).is_some());
    assert!(d.entity(Handle::parse_hex(&far).unwrap()).is_some());
}

#[test]
fn pedit_command_line() {
    let mut s = Session::new();
    pline(&mut s, json!([[0, 0], [10, 0], [10, 10]]), false);
    s.cmdline("pedit 5,0 c").unwrap();
    assert!(poly(&last(&s)).closed);
    s.cmdline("w 0.25").unwrap();
    s.cmdline("f").unwrap();
    assert!(poly(&last(&s)).vertices.len() > 3);
    s.cmdline("d").unwrap();
    assert_eq!(poly(&last(&s)).vertices.len(), 3, "decurve restores the frame");
    s.cmdline("u").unwrap();
    assert!(poly(&last(&s)).vertices.len() > 3, "undo the decurve");
    s.cmdline("u u").unwrap();
    s.cmdline("o").unwrap();
    assert!(!poly(&last(&s)).closed);
    s.cmdline("e n m 10,-5 x").unwrap();
    assert!(near(poly(&last(&s)).vertices[1].p, 10.0, -5.0));
    s.cmdline("").unwrap();
    assert!(s.running.is_none());
    assert_eq!(s.state().unwrap().undo.len(), 2, "one undo step for the PEDIT session");
    // Line conversion and join.
    let mut s = Session::new();
    s.execute("line", &json!({"points": [[0, 0], [5, 0]]})).unwrap();
    s.execute("line", &json!({"points": [[5, 0], [5, 5]]})).unwrap();
    s.cmdline("pedit 2,0 y j 5,3").unwrap();
    s.cmdline("").unwrap();
    s.cmdline("").unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert_eq!(s.doc().unwrap().model.len(), 1);
    assert_eq!(poly(&last(&s)).vertices.len(), 3);
}

// ---------------- SPLINEDIT ----------------

#[test]
fn splinedit_json_and_command_line() {
    splinedit_json_edits();
    splinedit_command_line_edits();
}

fn splinedit_json_edits() {
    let mut s = Session::new();
    let sp = h(&s.execute("spline", &json!({"fit": [[0, 0], [2, 2], [4, 0], [6, 2]]})).unwrap());
    s.execute("splinedit", &json!({"handle": sp, "option": "close"})).unwrap();
    assert!(matches!(kind(&s, &sp), EntityKind::Spline(x) if x.closed && x.is_periodic() && x.fit.len() == 4));
    s.execute("splinedit", &json!({"handle": sp, "option": "open"})).unwrap();
    assert!(matches!(kind(&s, &sp), EntityKind::Spline(x) if !x.closed && x.fit.len() == 4));
    s.execute("splinedit", &json!({"handle": sp, "option": "reverse"})).unwrap();
    assert!(matches!(kind(&s, &sp), EntityKind::Spline(x) if near(x.fit[0], 6.0, 2.0)));
    s.execute("splinedit", &json!({"handle": sp, "option": "move", "index": 0, "to": [7, 3]})).unwrap();
    assert!(matches!(kind(&s, &sp), EntityKind::Spline(x) if near(x.fit[0], 7.0, 3.0)));
    s.execute("splinedit", &json!({"handle": sp, "option": "refit", "fit": [[0, 0], [1, 1], [2, 0]]})).unwrap();
    assert!(matches!(kind(&s, &sp), EntityKind::Spline(x) if x.fit.len() == 3));
    s.execute("splinedit", &json!({"handle": sp, "option": "purge"})).unwrap();
    assert!(matches!(kind(&s, &sp), EntityKind::Spline(x) if x.fit.is_empty()));
    assert!(s.execute("splinedit", &json!({"handle": sp, "option": "refit"})).is_err());
    s.execute("splinedit", &json!({"handle": sp, "option": "move", "index": 1, "to": [1, 5]})).unwrap();
    s.execute("splinedit", &json!({"handle": sp, "option": "polyline", "precision": 4})).unwrap();
    assert!(matches!(kind(&s, &sp), EntityKind::LwPolyline(p) if p.vertices.len() > 4));
    assert!(s.execute("splinedit", &json!({"handle": sp, "option": "close"})).is_err());
}

fn splinedit_command_line_edits() {
    let mut s = Session::new();
    s.execute("spline", &json!({"control": [[0, 0], [2, 3], [4, 0], [6, 3]]})).unwrap();
    s.cmdline("splinedit 0,0 c").unwrap();
    assert!(matches!(last(&s), EntityKind::Spline(x) if x.closed));
    s.cmdline("o r u").unwrap();
    assert!(matches!(last(&s), EntityKind::Spline(x) if !x.closed && near(x.control[0], 0.0, 0.0)));
    s.cmdline("f p 4").unwrap();
    assert!(s.running.is_none());
    assert!(matches!(last(&s), EntityKind::LwPolyline(_)));
}

// ---------------- LENGTHEN ----------------

#[test]
fn lengthen_json() {
    let mut s = Session::new();
    let l = h(&s.execute("line", &json!({"points": [[0, 0], [10, 0]]})).unwrap());
    assert_eq!(s.execute("lengthen", &json!({"handle": l})).unwrap()["length"], 10.0);
    s.execute("lengthen", &json!({"handle": l, "delta": 2})).unwrap();
    assert!(matches!(kind(&s, &l), EntityKind::Line(x) if (x.b.x - 12.0).abs() < 1e-9));
    s.execute("lengthen", &json!({"handle": l, "delta": -2, "pick": [0, 0]})).unwrap();
    assert!(matches!(kind(&s, &l), EntityKind::Line(x) if (x.a.x - 2.0).abs() < 1e-9));
    s.execute("lengthen", &json!({"handle": l, "percent": 50})).unwrap();
    assert!(matches!(kind(&s, &l), EntityKind::Line(x) if (x.b.x - 7.0).abs() < 1e-9));
    s.execute("lengthen", &json!({"handle": l, "total": 3})).unwrap();
    assert!(matches!(kind(&s, &l), EntityKind::Line(x) if (x.b.x - 5.0).abs() < 1e-9));
    s.execute("lengthen", &json!({"handle": l, "to": [9, 4]})).unwrap();
    assert!(matches!(kind(&s, &l), EntityKind::Line(x) if (x.b.x - 9.0).abs() < 1e-9 && x.b.y == 0.0));
    assert!(s.execute("lengthen", &json!({"handle": l, "delta": -100})).is_err());
    assert!(s.execute("lengthen", &json!({"handle": l, "deltaAngle": 10})).is_err());
    let a = h(&s.execute("arc", &json!({"center": [0, 0], "radius": 1, "start": 0, "end": 90})).unwrap());
    s.execute("lengthen", &json!({"handle": a, "deltaAngle": 90})).unwrap();
    assert!((arc_of(&kind(&s, &a)).sweep() - std::f64::consts::PI).abs() < 1e-9);
    s.execute("lengthen", &json!({"handle": a, "totalAngle": 45, "pick": [1, 0]})).unwrap();
    let g = arc_of(&kind(&s, &a));
    assert!((g.sweep() - std::f64::consts::FRAC_PI_4).abs() < 1e-9 && near(g.end_point(), -1.0, 0.0));
    s.execute("lengthen", &json!({"handle": a, "total": std::f64::consts::FRAC_PI_2})).unwrap();
    assert!((arc_of(&kind(&s, &a)).sweep() - std::f64::consts::FRAC_PI_2).abs() < 1e-9);
    assert!(s.execute("lengthen", &json!({"handle": a, "percent": 1000})).is_err());
    let p = pline(&mut s, json!([[0, 10], [5, 10], [5, 15]]), false);
    s.execute("lengthen", &json!({"handle": p, "delta": 5})).unwrap();
    assert!(near(poly(&kind(&s, &p)).vertices[2].p, 5.0, 20.0));
    s.execute("lengthen", &json!({"handle": p, "total": 20, "pick": [0, 10]})).unwrap();
    assert!(near(poly(&kind(&s, &p)).vertices[0].p, -5.0, 10.0));
}

#[test]
fn lengthen_keeps_elevation() {
    let mut s = Session::new();
    let l = h(&s.execute("line", &json!({"points": [[0, 0], [10, 0]]})).unwrap());
    let a = h(&s.execute("arc", &json!({"center": [0, 0], "radius": 1, "start": 0, "end": 90})).unwrap());
    let doc = s.doc_mut().unwrap();
    doc.modify_entity(Handle::parse_hex(&l).unwrap(), |e| {
        if let EntityKind::Line(x) = &mut e.kind {
            x.a.z = 5.0;
            x.b.z = 5.0;
        }
    })
    .unwrap();
    doc.modify_entity(Handle::parse_hex(&a).unwrap(), |e| {
        if let EntityKind::Arc(x) = &mut e.kind {
            x.center.z = 3.0;
        }
    })
    .unwrap();
    s.execute("lengthen", &json!({"handle": l, "delta": 2})).unwrap();
    let EntityKind::Line(x) = kind(&s, &l) else { panic!("not a line") };
    assert_eq!((x.a.x, x.a.y, x.a.z), (0.0, 0.0, 5.0));
    assert_eq!((x.b.x, x.b.y, x.b.z), (12.0, 0.0, 5.0));
    s.execute("lengthen", &json!({"handle": l, "delta": 1, "pick": [0, 0]})).unwrap();
    let EntityKind::Line(x) = kind(&s, &l) else { panic!("not a line") };
    assert_eq!((x.a.x, x.a.y, x.a.z), (-1.0, 0.0, 5.0));
    assert_eq!((x.b.x, x.b.y, x.b.z), (12.0, 0.0, 5.0));
    s.execute("lengthen", &json!({"handle": a, "deltaAngle": 10})).unwrap();
    let EntityKind::Arc(x) = kind(&s, &a) else { panic!("not an arc") };
    assert_eq!(x.center.z, 3.0);
    assert!((arc_of(&kind(&s, &a)).sweep() - 100f64.to_radians()).abs() < 1e-9);
}

/// A line from (0, 0, 0) to (3, 0, 4): 5 long, 3 of it in plan.
fn sloped_line(s: &mut Session) -> String {
    let l = h(&s.execute("line", &json!({"points": [[0, 0], [3, 0]]})).unwrap());
    let doc = s.doc_mut().unwrap();
    doc.modify_entity(Handle::parse_hex(&l).unwrap(), |e| {
        if let EntityKind::Line(x) = &mut e.kind {
            x.b.z = 4.0;
        }
    })
    .unwrap();
    l
}

#[track_caller]
fn assert_ends(s: &Session, l: &str, a: [f64; 3], b: [f64; 3]) {
    let EntityKind::Line(x) = kind(s, l) else { panic!("not a line") };
    for (got, want) in [(x.a, a), (x.b, b)] {
        assert!((got - cadcraft_geom::Vec3::new(want[0], want[1], want[2])).len() < 1e-9, "{:?} {:?}, expected {a:?} {b:?}", x.a, x.b);
    }
}

#[test]
fn lengthen_runs_along_a_sloped_line() {
    // Every mode counts the 3D length and leaves the line on its slope, whichever end moves (#4484).
    for (p, length, a, b) in [
        (json!({"delta": 5, "pick": [3, 0]}), 10.0, [0.0, 0.0, 0.0], [6.0, 0.0, 8.0]),
        (json!({"delta": 5, "pick": [0, 0]}), 10.0, [-3.0, 0.0, -4.0], [3.0, 0.0, 4.0]),
        (json!({"delta": -2.5}), 2.5, [0.0, 0.0, 0.0], [1.5, 0.0, 2.0]),
        (json!({"percent": 300}), 15.0, [0.0, 0.0, 0.0], [9.0, 0.0, 12.0]),
        (json!({"total": 10}), 10.0, [0.0, 0.0, 0.0], [6.0, 0.0, 8.0]),
        // A point is in plan, so the end goes above it.
        (json!({"to": [6, 1]}), 10.0, [0.0, 0.0, 0.0], [6.0, 0.0, 8.0]),
        (json!({"to": [-3, 1], "pick": [0, 0]}), 10.0, [-3.0, 0.0, -4.0], [3.0, 0.0, 4.0]),
    ] {
        let mut s = Session::new();
        let l = sloped_line(&mut s);
        assert_eq!(s.execute("lengthen", &json!({"handle": l})).unwrap()["length"], 5.0);
        let mut p = p;
        p["handle"] = json!(l);
        let got = s.execute("lengthen", &p).unwrap()["length"].as_f64().unwrap();
        assert!((got - length).abs() < 1e-9, "{p}: length {got}");
        assert_ends(&s, &l, a, b);
    }
    let mut s = Session::new();
    let l = sloped_line(&mut s);
    assert!(s.execute("lengthen", &json!({"handle": l, "delta": -5})).is_err());
    assert_ends(&s, &l, [0.0, 0.0, 0.0], [3.0, 0.0, 4.0]);
}

#[test]
fn lengthen_a_level_line_keeps_exact_coordinates() {
    // 15 / 11 is not exact, so scaling the ends by it would leave 14.999999999999998.
    let mut s = Session::new();
    let l = h(&s.execute("line", &json!({"points": [[0, 0], [11, 0]]})).unwrap());
    s.execute("lengthen", &json!({"handle": l, "total": 15})).unwrap();
    let EntityKind::Line(x) = kind(&s, &l) else { panic!("not a line") };
    assert_eq!((x.b.x, x.b.y, x.b.z), (15.0, 0.0, 0.0));
}

#[test]
fn lengthen_a_line_sloped_in_x_and_y() {
    // (2, 3, 6) long: 7.
    let mut s = Session::new();
    let l = sloped_line(&mut s);
    let doc = s.doc_mut().unwrap();
    doc.modify_entity(Handle::parse_hex(&l).unwrap(), |e| {
        if let EntityKind::Line(x) = &mut e.kind {
            x.a = cadcraft_geom::Vec3::new(1.0, 2.0, 3.0);
            x.b = cadcraft_geom::Vec3::new(3.0, 5.0, 9.0);
        }
    })
    .unwrap();
    s.execute("lengthen", &json!({"handle": l, "delta": 7})).unwrap();
    assert_ends(&s, &l, [1.0, 2.0, 3.0], [5.0, 8.0, 15.0]);
    s.execute("lengthen", &json!({"handle": l, "to": [3, 5]})).unwrap();
    assert_ends(&s, &l, [1.0, 2.0, 3.0], [3.0, 5.0, 9.0]);
}

#[test]
fn lengthen_a_vertical_line() {
    let mut s = Session::new();
    let l = sloped_line(&mut s);
    let doc = s.doc_mut().unwrap();
    doc.modify_entity(Handle::parse_hex(&l).unwrap(), |e| {
        if let EntityKind::Line(x) = &mut e.kind {
            x.b.x = 0.0;
        }
    })
    .unwrap();
    s.execute("lengthen", &json!({"handle": l, "delta": 2})).unwrap();
    assert_ends(&s, &l, [0.0, 0.0, 0.0], [0.0, 0.0, 6.0]);
    // Seen from above it is a point, so a point in plan says nothing about its length.
    let e = s.execute("lengthen", &json!({"handle": l, "to": [5, 0]})).unwrap_err();
    assert!(e.to_string().contains("vertical"), "{e}");
    assert_ends(&s, &l, [0.0, 0.0, 0.0], [0.0, 0.0, 6.0]);
}

/// Give the line `h` new ends.
fn set_ends(s: &mut Session, h: &str, a: [f64; 3], b: [f64; 3]) {
    let v = |p: [f64; 3]| cadcraft_geom::Vec3::new(p[0], p[1], p[2]);
    s.doc_mut()
        .unwrap()
        .modify_entity(Handle::parse_hex(h).unwrap(), |e| {
            if let EntityKind::Line(l) = &mut e.kind {
                (l.a, l.b) = (v(a), v(b));
            }
        })
        .unwrap();
}

#[test]
fn lengthen_refuses_a_line_too_long_to_measure() {
    // Finite ends, but a length past the largest number: dividing by it collapsed the line.
    let mut s = Session::new();
    let l = sloped_line(&mut s);
    for (a, b) in [([0.0; 3], [1.5e308, 0.0, 1.5e308]), ([0.0, 0.0, -1e308], [0.0, 0.0, 1e308])] {
        set_ends(&mut s, &l, a, b);
        let before = kind(&s, &l);
        let e = s.execute("lengthen", &json!({"handle": l, "total": 10})).unwrap_err().to_string();
        assert!(e.contains("out of range"), "{e}");
        assert_eq!(kind(&s, &l), before);
        assert!(s.execute("lengthen", &json!({"handle": l})).is_err(), "no length to report");
    }
}

#[test]
fn lengthen_refuses_a_new_end_out_of_range() {
    // Refused where it is worked out: left to the check when a command ends, it would also take
    // back the edits made before it in the same LENGTHEN.
    let (a, b) = (cadcraft_geom::Vec3::new(1.0, 2.0, 1e308), cadcraft_geom::Vec3::new(1.0, 2.0, 1.1e308));
    let k = EntityKind::Line(cadcraft_doc::Line { a, b });
    assert!(super::lengthen::lengthen_kind(&k, None, super::lengthen::LenMode::Total(1e308)).is_err());
    assert!(super::lengthen::lengthen_kind(&k, None, super::lengthen::LenMode::Total(1e307)).is_ok());
}

#[test]
fn lengthen_command_line_leaves_a_locked_layer_alone() {
    // By a total, and by the dynamic new end.
    for keys in [["T", "10", "3,0"], ["DY", "3,0", "20,0"]] {
        let mut s = Session::new();
        let l = sloped_line(&mut s);
        s.execute("layer.new", &json!({"name": "K"})).unwrap();
        s.execute("properties.set", &json!({"handles": [l], "layer": "K"})).unwrap();
        s.execute("layer.set", &json!({"name": "K", "locked": true})).unwrap();
        let before = kind(&s, &l);
        s.cmdline("LENGTHEN").unwrap();
        for k in keys {
            let _ = s.cmdline(k);
        }
        assert!(s.log.iter().any(|x| x.contains("locked layer")), "{:?}", s.log);
        assert_eq!(kind(&s, &l), before);
        s.cancel();
    }
}

#[test]
fn lengthen_command_line_on_a_sloped_line() {
    let mut s = Session::new();
    let l = sloped_line(&mut s);
    s.cmdline("lengthen 1,0").unwrap();
    assert!(s.log.iter().any(|l| l.contains("Current length: 5.0000")));
    s.cmdline("de 5 3,0").unwrap();
    s.cmdline("").unwrap();
    assert_ends(&s, &l, [0.0, 0.0, 0.0], [6.0, 0.0, 8.0]);
    s.cmdline("lengthen dy 6,0 3,1").unwrap();
    s.cmdline("").unwrap();
    assert_ends(&s, &l, [0.0, 0.0, 0.0], [3.0, 0.0, 4.0]);
}

#[test]
fn lengthen_command_line() {
    let mut s = Session::new();
    s.execute("line", &json!({"points": [[0, 0], [10, 0]]})).unwrap();
    s.cmdline("lengthen 5,0").unwrap();
    assert!(s.log.iter().any(|l| l.contains("Current length: 10.0000")));
    s.cmdline("de 2 9,0 9,0 u").unwrap();
    assert!(matches!(last(&s), EntityKind::Line(x) if (x.b.x - 12.0).abs() < 1e-9));
    s.cmdline("").unwrap();
    assert!(s.running.is_none());
    s.cmdline("lengthen t 4 1,0").unwrap();
    s.cmdline("").unwrap();
    assert!(matches!(last(&s), EntityKind::Line(x) if (x.a.x - 8.0).abs() < 1e-9));
    s.cmdline("lengthen p 50 11,0").unwrap();
    s.cmdline("").unwrap();
    assert!(matches!(last(&s), EntityKind::Line(x) if (x.b.x - 10.0).abs() < 1e-9));
    s.cmdline("lengthen dy 9.5,0 20,3").unwrap();
    s.cmdline("").unwrap();
    assert!(matches!(last(&s), EntityKind::Line(x) if (x.b.x - 20.0).abs() < 1e-9));
    s.execute("arc", &json!({"center": [50, 0], "radius": 1, "start": 0, "end": 90})).unwrap();
    s.cmdline("lengthen de a 90 50,1").unwrap();
    s.cmdline("").unwrap();
    assert!((arc_of(&last(&s)).sweep() - std::f64::consts::PI).abs() < 1e-9);
}

// ---------------- ALIGN / BLEND / REVERSE ----------------

#[test]
fn align_json_and_command_line() {
    let mut s = Session::new();
    let l = h(&s.execute("line", &json!({"points": [[0, 0], [2, 0]]})).unwrap());
    s.execute("align", &json!({"handles": [l], "s1": [0, 0], "d1": [5, 5], "s2": [2, 0], "d2": [5, 9], "scale": true})).unwrap();
    assert!(matches!(kind(&s, &l), EntityKind::Line(x) if near(x.a.xy(), 5.0, 5.0) && near(x.b.xy(), 5.0, 9.0)));
    s.execute("align", &json!({"handles": [l], "s1": [5, 5], "d1": [0, 0]})).unwrap();
    assert!(matches!(kind(&s, &l), EntityKind::Line(x) if near(x.a.xy(), 0.0, 0.0) && near(x.b.xy(), 0.0, 4.0)));

    let mut s = Session::new();
    s.execute("line", &json!({"points": [[0, 0], [2, 0]]})).unwrap();
    s.cmdline("align 1,0").unwrap();
    s.cmdline("").unwrap();
    s.cmdline("0,0 10,10 2,0 10,11").unwrap();
    s.cmdline("").unwrap();
    s.cmdline("n").unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert!(matches!(last(&s), EntityKind::Line(x) if near(x.a.xy(), 10.0, 10.0) && near(x.b.xy(), 10.0, 12.0)));
    // One pair only: a move.
    s.cmdline("align 10,11").unwrap();
    s.cmdline("").unwrap();
    s.cmdline("10,10 0,0").unwrap();
    s.cmdline("").unwrap();
    assert!(s.running.is_none());
    assert!(matches!(last(&s), EntityKind::Line(x) if near(x.a.xy(), 0.0, 0.0)));
}

#[test]
fn blend_json_and_command_line() {
    let mut s = Session::new();
    let a = h(&s.execute("line", &json!({"points": [[0, 0], [5, 0]]})).unwrap());
    let b = h(&s.execute("line", &json!({"points": [[10, 3], [15, 3]]})).unwrap());
    let r = s.execute("blend", &json!({"h1": a, "p1": [4, 0], "h2": b, "p2": [11, 3]})).unwrap();
    match kind(&s, &h(&r)) {
        EntityKind::Spline(sp) => {
            assert_eq!(sp.degree, 3);
            assert!(near(sp.control[0], 5.0, 0.0) && near(sp.control[3], 10.0, 3.0));
            assert!(sp.control[1].y.abs() < 1e-9 && sp.control[1].x > 5.0, "tangent to the first line");
            assert!((sp.control[2].y - 3.0).abs() < 1e-9 && sp.control[2].x < 10.0, "tangent to the second line");
        }
        k => panic!("{k:?}"),
    }
    let r = s.execute("blend", &json!({"h1": a, "p1": [1, 0], "h2": b, "p2": [14, 3], "continuity": "smooth"})).unwrap();
    assert!(matches!(kind(&s, &h(&r)), EntityKind::Spline(sp) if sp.degree == 5 && near(sp.control[0], 0.0, 0.0)));
    let c = h(&s.execute("circle", &json!({"center": [30, 0], "radius": 1})).unwrap());
    assert!(s.execute("blend", &json!({"h1": a, "p1": [1, 0], "h2": c, "p2": [31, 0]})).is_err());

    let mut s = Session::new();
    s.execute("line", &json!({"points": [[0, 0], [5, 0]]})).unwrap();
    s.execute("arc", &json!({"center": [10, 0], "radius": 2, "start": 90, "end": 180})).unwrap();
    s.cmdline("blend con s 4,0 8,0").unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert!(matches!(last(&s), EntityKind::Spline(sp) if sp.degree == 5 && near(*sp.control.last().unwrap(), 8.0, 0.0)));
}

#[test]
fn reverse_json_and_command_line() {
    let mut s = Session::new();
    let l = h(&s.execute("line", &json!({"points": [[0, 0], [5, 0]]})).unwrap());
    let p = pline(&mut s, json!([{"p": [0, 5], "bulge": 1}, [2, 5], [4, 6]]), false);
    let sp = h(&s.execute("spline", &json!({"control": [[0, 10], [1, 12], [3, 12], [4, 10]]})).unwrap());
    let p3 = h(&s.execute("3dpoly", &json!({"points": [[0, 20, 0], [1, 20, 1]]})).unwrap());
    let c = h(&s.execute("circle", &json!({"center": [0, 30], "radius": 1})).unwrap());
    let before = Polyline { vertices: poly(&kind(&s, &p)).vertices, closed: false }.tessellate(1e-3);
    let r = s.execute("reverse", &json!({"handles": [l, p, sp, p3, c]})).unwrap();
    assert_eq!(r["reversed"], 4);
    assert!(matches!(kind(&s, &l), EntityKind::Line(x) if near(x.a.xy(), 5.0, 0.0)));
    let after = Polyline { vertices: poly(&kind(&s, &p)).vertices, closed: false }.tessellate(1e-3);
    assert!(after.first().unwrap().near(*before.last().unwrap(), 1e-9));
    let mid_b = before[before.len() / 2];
    assert!(after.iter().any(|q| q.near(mid_b, 1e-2)), "same shape");
    assert!(matches!(kind(&s, &sp), EntityKind::Spline(x) if near(x.eval(x.domain().0), 4.0, 10.0)));
    assert!(matches!(kind(&s, &p3), EntityKind::Polyline3d(x) if x.points[0].z == 1.0));

    let mut s = Session::new();
    s.execute("line", &json!({"points": [[0, 0], [5, 0]]})).unwrap();
    s.cmdline("reverse 2,0").unwrap();
    s.cmdline("").unwrap();
    assert!(s.running.is_none());
    assert!(matches!(last(&s), EntityKind::Line(x) if near(x.a.xy(), 5.0, 0.0)));
}

// ---------------- NCOPY / CHSPACE / FLATTEN ----------------

fn make_block(s: &mut Session) -> String {
    let a = h(&s.execute("line", &json!({"points": [[0, 0], [1, 0]]})).unwrap());
    let c = h(&s.execute("circle", &json!({"center": [3, 0], "radius": 0.5})).unwrap());
    s.execute("block", &json!({"name": "PART", "base": [0, 0], "handles": [a, c], "keep": "delete"})).unwrap();
    h(&s.execute("insert", &json!({"name": "PART", "at": [10, 10], "rotation": 90})).unwrap())
}

#[test]
fn ncopy_json_and_command_line() {
    let mut s = Session::new();
    let ins = make_block(&mut s);
    let r = s.execute("ncopy", &json!({"handle": ins, "pick": [10, 13]})).unwrap();
    assert_eq!(r["handles"].as_array().unwrap().len(), 1);
    assert!(matches!(last(&s), EntityKind::Circle(c) if near(c.center.xy(), 10.0, 13.0)));
    let r = s.execute("ncopy", &json!({"handle": ins, "delta": [5, 0]})).unwrap();
    assert_eq!(r["handles"].as_array().unwrap().len(), 2);
    assert!(matches!(last(&s), EntityKind::Circle(c) if near(c.center.xy(), 15.0, 13.0)));
    let line = h(&s.execute("line", &json!({"points": [[50, 50], [51, 50]]})).unwrap());
    assert!(s.execute("ncopy", &json!({"handle": line})).is_err());

    let mut s = Session::new();
    make_block(&mut s);
    s.cmdline("ncopy 10,10.5").unwrap();
    s.cmdline("").unwrap();
    s.cmdline("0,0 20,0").unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert!(matches!(last(&s), EntityKind::Line(l) if near(l.a.xy(), 30.0, 10.0) && near(l.b.xy(), 30.0, 11.0)));
}

#[test]
fn chspace_json_and_command_line() {
    let mut s = Session::new();
    let l = h(&s.execute("line", &json!({"points": [[0, 0], [10, 0]]})).unwrap());
    // A viewport on Layout1 showing model (0,0) at paper (5,5) at scale 1:2.
    let vp = cadcraft_doc::Viewport {
        center: cadcraft_geom::Vec3::new(5.0, 5.0, 0.0),
        width: 8.0,
        height: 6.0,
        view_center: Vec2::ZERO,
        view_height: 12.0,
        id: 2,
        locked: false,
        frozen_layers: Vec::new(),
        layer_colors: Vec::new(),
        clip: None,
        on: true,
        ucs: None,
        ucs_per_viewport: false,
        from_below: false,
        extra: Vec::new(),
        twist: 0.0,
    };
    s.doc_mut().unwrap().add(&Space::Paper("Layout1".into()), Default::default(), EntityKind::Viewport(vp)).unwrap();
    let r = s.execute("chspace", &json!({"handles": [l]})).unwrap();
    assert_eq!(r["moved"], 1);
    assert_eq!(r["to"], "Layout1");
    let hh = Handle::parse_hex(&l).unwrap();
    let d = s.doc().unwrap();
    assert_eq!(d.space_of(hh), Some(Space::Paper("Layout1".into())));
    assert!(matches!(&d.entity(hh).unwrap().kind, EntityKind::Line(x) if near(x.a.xy(), 5.0, 5.0) && near(x.b.xy(), 10.0, 5.0)));
    // Back to model space from the layout.
    s.state_mut().unwrap().space = Space::Paper("Layout1".into());
    s.execute("chspace", &json!({"handles": [l]})).unwrap();
    let d = s.doc().unwrap();
    assert_eq!(d.space_of(hh), Some(Space::Model));
    assert!(matches!(&d.entity(hh).unwrap().kind, EntityKind::Line(x) if near(x.b.xy(), 10.0, 0.0)));
    s.state_mut().unwrap().space = Space::Model;
    assert!(s.execute("chspace", &json!({"handles": [l], "to": "Nope"})).is_err());

    s.cmdline("chspace 5,0").unwrap();
    s.cmdline("").unwrap();
    assert!(s.running.is_none());
    assert_eq!(s.doc().unwrap().space_of(hh), Some(Space::Paper("Layout1".into())));
    assert!(s.log.iter().any(|l| l.contains("changed from MODEL space to PAPER space")));
}

#[test]
fn flatten_json_and_command_line() {
    let mut s = Session::new();
    let p3 = h(&s.execute("3dpoly", &json!({"points": [[0, 0, 5], [1, 0, 6], [1, 1, 7]]})).unwrap());
    let l = h(&s.execute("line", &json!({"points": [[0, 5], [3, 5]]})).unwrap());
    s.doc_mut()
        .unwrap()
        .modify_entity(Handle::parse_hex(&l).unwrap(), |e| {
            if let EntityKind::Line(x) = &mut e.kind {
                x.a.z = 4.0;
            }
            e.common.thickness = 2.0;
        })
        .unwrap();
    let r = s.execute("flatten", &json!({"handles": [p3, l]})).unwrap();
    assert_eq!(r["flattened"], 2);
    assert!(matches!(kind(&s, &p3), EntityKind::LwPolyline(p) if p.vertices.len() == 3));
    assert!(matches!(kind(&s, &l), EntityKind::Line(x) if x.a.z == 0.0));
    assert_eq!(s.doc().unwrap().entity(Handle::parse_hex(&l).unwrap()).unwrap().common.thickness, 0.0);

    let mut s = Session::new();
    s.execute("3dpoly", &json!({"points": [[0, 0, 5], [4, 0, 6]]})).unwrap();
    s.cmdline("flatten 2,0").unwrap();
    s.cmdline("").unwrap();
    assert!(s.running.is_none());
    assert!(matches!(last(&s), EntityKind::LwPolyline(_)));
}

// ---------------- FILLET extensions ----------------

#[test]
fn fillet_line_arc_and_arcs() {
    let mut s = Session::new();
    let l = h(&s.execute("line", &json!({"points": [[-10, 0], [10, 0]]})).unwrap());
    let a = h(&s.execute("arc", &json!({"center": [0, 4], "radius": 3, "start": 180, "end": 360})).unwrap());
    // Arc bottom is at y=1; a fillet of radius 1 between the line (below) and the arc.
    let r = s.execute("fillet", &json!({"h1": l, "p1": [8, 0], "h2": a, "p2": [3, 4], "radius": 1})).unwrap();
    let fa = arc_of(&kind(&s, r["arc"].as_str().unwrap()));
    assert!((fa.radius - 1.0).abs() < 1e-9 && (fa.center.y - 1.0).abs() < 1e-9 && fa.center.x > 0.0, "{fa:?}");
    // Tangent points: the line now ends under the fillet centre; the arc ends where it touches.
    assert!(matches!(kind(&s, &l), EntityKind::Line(x) if (x.a.x - fa.center.x).abs() < 1e-9 && x.b.x == 10.0));
    let ga = arc_of(&kind(&s, &a));
    assert!((ga.start_point().dist(fa.center) - 1.0).abs() < 1e-6 || (ga.end_point().dist(fa.center) - 1.0).abs() < 1e-6);
    // Endpoints connect.
    assert!(fa.start_point().near(Vec2::new(fa.center.x, 0.0), 1e-6) || fa.end_point().near(Vec2::new(fa.center.x, 0.0), 1e-6));

    // Two arcs.
    let mut s = Session::new();
    let a1 = h(&s.execute("arc", &json!({"center": [0, 0], "radius": 2, "start": 0, "end": 90})).unwrap());
    let a2 = h(&s.execute("arc", &json!({"center": [5, 0], "radius": 2, "start": 90, "end": 180})).unwrap());
    let r = s.execute("fillet", &json!({"h1": a1, "p1": [1.4, 1.4], "h2": a2, "p2": [3.6, 1.4], "radius": 1})).unwrap();
    let fa = arc_of(&kind(&s, r["arc"].as_str().unwrap()));
    assert!((fa.center.x - 2.5).abs() < 1e-9 && fa.center.y > 0.0);
    let g1 = arc_of(&kind(&s, &a1));
    let g2 = arc_of(&kind(&s, &a2));
    assert!(
        fa.start_point().near(g1.start_point(), 1e-6) || fa.start_point().near(g1.end_point(), 1e-6) || fa.end_point().near(g1.end_point(), 1e-6)
    );
    assert!(
        fa.start_point().near(g2.start_point(), 1e-6) || fa.end_point().near(g2.start_point(), 1e-6) || fa.end_point().near(g2.end_point(), 1e-6)
    );
    // Zero radius: sharp corner between a line and an arc.
    let mut s = Session::new();
    let l = h(&s.execute("line", &json!({"points": [[-10, 0], [-5, 0]]})).unwrap());
    let a = h(&s.execute("arc", &json!({"center": [0, 0], "radius": 3, "start": 90, "end": 150})).unwrap());
    s.execute("fillet", &json!({"h1": l, "p1": [-8, 0], "h2": a, "p2": [0, 3], "radius": 0})).unwrap();
    assert!(matches!(kind(&s, &l), EntityKind::Line(x) if near(x.b.xy(), -3.0, 0.0)));
    assert!(near(arc_of(&kind(&s, &a)).end_point(), -3.0, 0.0));
    // Unsupported pairs report an error.
    let t = h(&s.execute("text", &json!({"at": [0, 0], "text": "x"})).unwrap());
    assert!(s.execute("fillet", &json!({"h1": l, "p1": [-8, 0], "h2": t, "p2": [0, 0], "radius": 1})).is_err());
}

#[test]
fn fillet_polyline_json_and_command_line() {
    let mut s = Session::new();
    let p = pline(&mut s, json!([[0, 0], [10, 0], [10, 10], [0, 10]]), true);
    let r = s.execute("fillet", &json!({"handle": p, "polyline": true, "radius": 1})).unwrap();
    assert_eq!(r["filleted"], 4);
    let pl = poly(&kind(&s, &p));
    assert_eq!(pl.vertices.len(), 8);
    let area = Polyline { vertices: pl.vertices.clone(), closed: true }.area();
    assert!((area - (100.0 - 4.0 + std::f64::consts::PI)).abs() < 1e-3, "{area}");
    // Too-large radius: corners that do not fit are skipped.
    let q = pline(&mut s, json!([[0, 20], [2, 20], [2, 22]]), false);
    assert_eq!(s.execute("fillet", &json!({"handle": q, "polyline": true, "radius": 5})).unwrap()["filleted"], 0);

    let mut s = Session::new();
    pline(&mut s, json!([[0, 0], [10, 0], [10, 10]]), false);
    s.cmdline("fillet r 2").unwrap();
    s.cmdline("p 5,0").unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert_eq!(poly(&last(&s)).vertices.len(), 4);
    assert!(s.log.iter().any(|l| l.contains("1 lines were filleted")));
}

#[test]
fn fillet_command_line_line_and_arc() {
    let mut s = Session::new();
    s.execute("line", &json!({"points": [[-10, 0], [10, 0]]})).unwrap();
    s.execute("arc", &json!({"center": [0, 4], "radius": 3, "start": 180, "end": 360})).unwrap();
    s.cmdline("fillet r 1").unwrap();
    s.cmdline("8,0 3,4").unwrap();
    assert!(s.running.is_none());
    assert!(matches!(last(&s), EntityKind::Arc(a) if (a.radius - 1.0).abs() < 1e-9));
}

// ---------------- TRIM / EXTEND for ellipses and splines ----------------

#[test]
fn trim_and_extend_ellipse_and_spline() {
    let mut s = Session::new();
    let e = h(&s.execute("ellipse", &json!({"center": [0, 0], "major": [4, 0], "ratio": 0.5})).unwrap());
    s.execute("line", &json!({"points": [[0, -5], [0, 5]]})).unwrap();
    let r = s.execute("trim", &json!({"handle": e, "pick": [4, 0]})).unwrap();
    let nh = r["handles"][0].as_str().unwrap().to_string();
    match kind(&s, &nh) {
        EntityKind::Ellipse(x) => {
            let ge = cadcraft_geom::Ellipse { center: x.center.xy(), major: x.major.xy(), ratio: x.ratio, start: x.start, end: x.end };
            assert!((ge.sweep() - std::f64::consts::PI).abs() < 1e-6);
            assert!(ge.at_param(ge.start + ge.sweep() / 2.0).x < 0.0, "the right half was removed");
        }
        k => panic!("{k:?}"),
    }
    // Extend the elliptical arc back to a new edge.
    s.execute("line", &json!({"points": [[3, -5], [3, 5]]})).unwrap();
    let mut s2 = Session::new();
    let ea = h(&s2.execute("ellipse", &json!({"center": [0, 0], "major": [4, 0], "ratio": 0.5, "start": 90, "end": 180})).unwrap());
    s2.execute("line", &json!({"points": [[2, -5], [2, 5]]})).unwrap();
    s2.execute("extend", &json!({"handle": ea, "pick": [0, 2]})).unwrap();
    match kind(&s2, &ea) {
        EntityKind::Ellipse(x) => {
            let ge = cadcraft_geom::Ellipse { center: x.center.xy(), major: x.major.xy(), ratio: x.ratio, start: x.start, end: x.end };
            assert!((ge.at_param(ge.start).x - 2.0).abs() < 1e-6, "{:?}", ge.at_param(ge.start));
        }
        k => panic!("{k:?}"),
    }
    // Splines.
    let mut s = Session::new();
    let sp = h(&s.execute("spline", &json!({"control": [[0, 0], [3, 3], [6, -3], [9, 0]]})).unwrap());
    s.execute("line", &json!({"points": [[4.5, -5], [4.5, 5]]})).unwrap();
    let r = s.execute("trim", &json!({"handle": sp, "pick": [8.9, 0.0]})).unwrap();
    let nh = r["handles"][0].as_str().unwrap().to_string();
    match kind(&s, &nh) {
        EntityKind::Spline(x) => {
            assert!(near(x.eval(x.domain().0), 0.0, 0.0));
            assert!((x.eval(x.domain().1).x - 4.5).abs() < 1e-6);
        }
        k => panic!("{k:?}"),
    }
    assert!(s.execute("extend", &json!({"handle": nh, "pick": [4.5, 0]})).is_err());
}

#[test]
fn new_modify_commands_survive_garbage_input() {
    let ids = ["pedit", "splinedit", "lengthen", "align", "blend", "reverse", "ncopy", "chspace", "flatten", "fillet", "trim", "extend"];
    let mut s = Session::new();
    let l = h(&s.execute("line", &json!({"points": [[0, 0], [10, 0]]})).unwrap());
    let sp = h(&s.execute("spline", &json!({"control": [[0, 1], [1, 2], [2, 1]]})).unwrap());
    let e = h(&s.execute("ellipse", &json!({"center": [5, 5], "major": [1, 0], "ratio": 0.5})).unwrap());
    for id in ids {
        for p in [
            json!({"handle": l, "option": "vertex", "action": "insert", "index": u64::MAX, "to": [1e308, 1e308]}),
            json!({"handle": sp, "option": "move", "index": 1e10, "to": [0, 0]}),
            json!({"handle": l, "delta": 1e308, "percent": -1, "to": [1e308, -1e308]}),
            json!({"handles": [l, sp, e], "s1": [0, 0], "d1": [0, 0], "s2": [0, 0], "d2": [1e308, 0], "scale": true}),
            json!({"h1": l, "p1": [0, 0], "h2": l, "p2": [0, 0], "radius": 1e308}),
            json!({"handle": e, "pick": [1e308, 0], "polyline": true}),
            json!({"handle": sp, "pick": [0, 0]}),
            json!({"handles": ["zz"], "to": ""}),
        ] {
            let _ = s.execute(id, &p);
        }
        s.start(id).unwrap();
        for t in ["5,0", "", "x", "1e999", "c", "e", "n", "m", "0,0", "5,5", "u", "x", "", ""] {
            if s.running.is_none() {
                break;
            }
            let _ = s.cmdline(t);
        }
        let _ = s.preview(Vec2::new(-1e300, 1e300));
        s.cancel();
    }
}

#[test]
fn arraypath_json_and_command_line() {
    let mut s = Session::new();
    let dot = h(&s.execute("circle", &json!({"center": [0, 1], "radius": 0.25})).unwrap());
    let path = h(&s.execute("line", &json!({"points": [[0, 0], [10, 0]]})).unwrap());
    let r = s.execute("arraypath", &json!({"handles": [dot], "path": path, "count": 6})).unwrap();
    assert_eq!(r["handles"].as_array().unwrap().len(), 5);
    assert!(matches!(last(&s), EntityKind::Circle(c) if near(c.center.xy(), 10.0, 1.0)));
    let r = s.execute("arraypath", &json!({"handles": [dot], "path": path, "spacing": 4})).unwrap();
    assert_eq!(r["handles"].as_array().unwrap().len(), 2);
    // Aligned along an arc: the copy turns with the tangent.
    let arc = h(&s.execute("arc", &json!({"center": [0, 20], "radius": 5, "start": 0, "end": 180})).unwrap());
    let tick = h(&s.execute("line", &json!({"points": [[5, 20], [6, 20]]})).unwrap());
    s.execute("arraypath", &json!({"handles": [tick], "path": arc, "count": 2})).unwrap();
    assert!(matches!(last(&s), EntityKind::Line(l) if near(l.a.xy(), -5.0, 20.0) && near(l.b.xy(), -6.0, 20.0)));
    assert!(s.execute("arraypath", &json!({"handles": [dot], "path": dot})).is_err());

    // By spacing, AutoCAD 2024 fills a closed path with floor(length / spacing) items and an open
    // one with one more, at the end (measured on a 100 square and on the same square open).
    let square = [[0, 0], [100, 0], [100, 100], [0, 100]];
    let r400 = 400.0 / std::f64::consts::TAU;
    for (closed, spacing, items) in
        [(true, 100, 4), (true, 30, 13), (true, 200, 2), (true, 400, 1), (true, 399, 1), (false, 100, 4), (false, 30, 11), (false, 300, 2)]
    {
        let mut s = Session::new();
        let dot = h(&s.execute("circle", &json!({"center": [0, 0], "radius": 1})).unwrap());
        let path = h(&s.execute("pline", &json!({"points": square, "closed": closed})).unwrap());
        let r = s.execute("arraypath", &json!({"handles": [dot], "path": path, "spacing": spacing})).unwrap();
        assert_eq!(r["handles"].as_array().map(Vec::len), Some(items - 1), "closed {closed}, spacing {spacing}");
    }
    // A circle 400 round: 4 items at 100, none on the first (AutoCAD 2024, measured).
    let mut s = Session::new();
    let dot = h(&s.execute("circle", &json!({"center": [0, 0], "radius": 1})).unwrap());
    let path = h(&s.execute("circle", &json!({"center": [0, r400], "radius": r400})).unwrap());
    let r = s.execute("arraypath", &json!({"handles": [dot], "path": path, "spacing": 100})).unwrap();
    assert_eq!(r["handles"].as_array().map(Vec::len), Some(3));
    // Three sides of 0.35 add up to a hair under 3 × 0.35; the item at the end still fits.
    let mut s = Session::new();
    let dot = h(&s.execute("circle", &json!({"center": [0, 0], "radius": 0.01})).unwrap());
    let path = h(&s.execute("pline", &json!({"points": [[0, 0], [0.35, 0], [0.35, 0.35], [0, 0.35]]})).unwrap());
    let r = s.execute("arraypath", &json!({"handles": [dot], "path": path, "spacing": 0.35})).unwrap();
    assert_eq!(r["handles"].as_array().map(Vec::len), Some(3));

    let mut s = Session::new();
    s.execute("circle", &json!({"center": [0, 1], "radius": 0.25})).unwrap();
    s.execute("line", &json!({"points": [[0, 0], [10, 0]]})).unwrap();
    s.cmdline("arraypath 0.25,1").unwrap();
    s.cmdline("").unwrap();
    s.cmdline("5,0 3").unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert_eq!(s.doc().unwrap().model.len(), 4);
}

#[test]
fn arraypath_item_count_as_autocad_takes_it() {
    // AutoCAD 2024 at "Enter number of items along path": a whole number from 1 to 32767 in plain
    // decimals, 5. and 5.0 included; 4.5, 1e1, 8/2, 3', 0 and 32768 are refused.
    let mut s = Session::new();
    s.execute("circle", &json!({"center": [0, 1], "radius": 0.25})).unwrap();
    s.execute("line", &json!({"points": [[0, 0], [10, 0]]})).unwrap();
    s.cmdline("arraypath 0.25,1").unwrap();
    s.cmdline("").unwrap();
    s.cmdline("5,0").unwrap();
    let asked = s.prompt_text();
    // Measured, then texts that aren't plain whole numbers (not measured).
    for t in ["4.5", "1e1", "8/2", "3'", "0", "32768", "+", ".5", "5.0.0", "5.1"] {
        s.cmdline(t).unwrap();
        assert_eq!(s.log.last().map(String::as_str), Some("Requires an integer between 1 and 32767."), "{t}");
        assert_eq!(s.prompt_text(), asked, "{t}");
    }
    s.cmdline("3").unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    // The ends of the range, without drawing 32,767 copies.
    assert_eq!((super::patharray::item_count("1"), super::patharray::item_count("32767")), (Some(1), Some(32_767)));
    for (typed, items) in [("5", 5), ("5.", 5), ("5.0", 5), ("5.00", 5), ("05.0", 5), ("+5.0", 5), ("05", 5), ("+4", 4), ("1", 1)] {
        let mut s = Session::new();
        s.execute("circle", &json!({"center": [0, 1], "radius": 0.25})).unwrap();
        s.execute("line", &json!({"points": [[0, 0], [10, 0]]})).unwrap();
        for t in ["arraypath 0.25,1", "", "5,0", typed] {
            s.cmdline(t).unwrap();
        }
        assert!(s.running.is_none(), "{typed}: {}", s.prompt_text());
        // The path and the items (the original is the first).
        assert_eq!(s.doc().unwrap().model.len(), 1 + items, "{typed}");
    }
}

#[test]
fn textedit_json_and_command_line() {
    let mut s = Session::new();
    let t = h(&s.execute("text", &json!({"at": [0, 0], "text": "old"})).unwrap());
    s.execute("textedit", &json!({"handle": t, "text": "new"})).unwrap();
    assert!(matches!(kind(&s, &t), EntityKind::Text(x) if x.value == "new"));
    let m = h(&s.execute("mtext", &json!({"at": [0, 5], "text": "a"})).unwrap());
    s.execute("textedit", &json!({"handle": m, "text": "x\ny"})).unwrap();
    assert!(matches!(kind(&s, &m), EntityKind::MText(x) if x.contents == "x\\Py"));
    let l = h(&s.execute("line", &json!({"points": [[0, 10], [1, 10]]})).unwrap());
    assert!(s.execute("textedit", &json!({"handle": l, "text": "x"})).is_err());
    s.cmdline("textedit 0,0").unwrap();
    s.cmdline("hello world").unwrap();
    s.cmdline("").unwrap();
    assert!(s.running.is_none());
    assert!(matches!(kind(&s, &t), EntityKind::Text(x) if x.value == "hello world"));
}

#[test]
fn explode_polyline3d_keeps_elevations() {
    let mut s = Session::new();
    let p = h(&s.execute("3dpoly", &json!({"points": [[0, 0, 5], [1, 0, 6], [1, 1, 7]]})).unwrap());
    s.execute("explode", &json!({"handles": [p]})).unwrap();
    let lines: Vec<(f64, f64)> = s
        .doc()
        .unwrap()
        .model
        .iter()
        .filter_map(|e| match &e.kind {
            EntityKind::Line(l) => Some((l.a.z, l.b.z)),
            _ => None,
        })
        .collect();
    assert_eq!(lines, vec![(5.0, 6.0), (6.0, 7.0)]);
}

/// A closed 3D polyline explodes with its closing side, once also when its points repeat the start.
#[test]
fn explode_closed_polyline3d_keeps_its_closing_side() {
    for repeat_start in [false, true] {
        let mut s = Session::new();
        let mut points = vec![[1, 2, 3], [8, 2, 11], [8, 9, 5]];
        if repeat_start {
            points.push(points[0]);
        }
        let p = h(&s.execute("3dpoly", &json!({"points": points, "closed": true})).unwrap());
        s.execute("explode", &json!({"handles": [p]})).unwrap();
        let lines: Vec<(Vec3, Vec3)> = s
            .doc()
            .unwrap()
            .model
            .iter()
            .filter_map(|e| match &e.kind {
                EntityKind::Line(l) => Some((l.a, l.b)),
                _ => None,
            })
            .collect();
        assert_eq!(lines.len(), 3, "{lines:?}");
        assert_eq!(lines[2], (lines[1].1, lines[0].0));
    }
}

/// The lines and arcs of a polyline are at its height: its elevation, which for one facing down
/// runs the other way.
#[test]
fn explode_keeps_a_polylines_height() {
    for (up, z) in [(1.0, 25.0), (-1.0, -25.0)] {
        let mut s = Session::new();
        let p = h(&s.execute("pline", &json!({"vertices": [[0, 0], {"p": [10, 0], "bulge": 1}, [10, 10]]})).unwrap());
        s.doc_mut()
            .unwrap()
            .modify_entity(Handle::parse_hex(&p).unwrap(), |e| {
                e.common.extrusion.z = up;
                e.kind.place_heights(0.0, 1.0, 25.0);
            })
            .unwrap();
        s.execute("explode", &json!({"handles": [p]})).unwrap();
        let heights: Vec<(f64, f64)> = s
            .doc()
            .unwrap()
            .model
            .iter()
            .filter_map(|e| match &e.kind {
                EntityKind::Line(l) => Some((l.a.z, l.b.z)),
                EntityKind::Arc(a) => Some((a.center.z, a.center.z)),
                _ => None,
            })
            .collect();
        assert_eq!(heights, vec![(z, z); 2]);
    }
}

#[test]
fn explode_keeps_the_height_of_multiline_text() {
    let mut s = Session::new();
    let t = h(&s.execute("mtext", &json!({"at": [3, 4], "height": 2, "text": "one\ntwo"})).unwrap());
    s.doc_mut().unwrap().modify_entity(Handle::parse_hex(&t).unwrap(), |e| e.kind.place_heights(0.0, 1.0, 25.0)).unwrap();
    s.execute("explode", &json!({"handles": [t]})).unwrap();
    let texts: Vec<f64> = s
        .doc()
        .unwrap()
        .model
        .iter()
        .filter_map(|e| match &e.kind {
            EntityKind::Text(t) => Some(t.insert.z),
            _ => None,
        })
        .collect();
    assert_eq!(texts, vec![25.0; 2]);
}

/// Snapshot of every model entity, to prove a command left the drawing untouched.
fn model_dump(s: &Session) -> String {
    format!("{:?}", s.doc().unwrap().model.iter().map(|e| e.kind.clone()).collect::<Vec<_>>())
}

#[test]
fn editing_commands_leave_locked_layer_objects_alone() {
    let mut s = Session::new();
    let a = h(&s.execute("line", &json!({"points": [[0, 0], [10, 0]]})).unwrap());
    let b = h(&s.execute("line", &json!({"points": [[5, -5], [5, 5]]})).unwrap());
    let c = h(&s.execute("line", &json!({"points": [[0, 0], [0, 10]]})).unwrap());
    let e = h(&s.execute("line", &json!({"points": [[0, 10], [3, 10]]})).unwrap());
    let r = h(&s.execute("rectang", &json!({"p1": [20, 0], "p2": [25, 5]})).unwrap());
    let sp = h(&s.execute("spline", &json!({"control": [[0, 20], [2, 23], [4, 23], [6, 20]], "degree": 3})).unwrap());
    s.execute("layer.set", &json!({"name": "0", "locked": true})).unwrap();
    let before = model_dump(&s);
    // Commands that reject the request.
    assert!(s.execute("trim", &json!({"handle": a, "pick": [2, 0], "edges": [b]})).is_err());
    assert!(s.execute("extend", &json!({"handle": e, "pick": [3, 10], "edges": [b]})).is_err());
    assert!(s.execute("fillet", &json!({"h1": a, "p1": [8, 0], "h2": c, "p2": [0, 8], "radius": 2})).is_err());
    assert!(s.execute("splinedit", &json!({"handle": sp, "option": "move", "index": 1, "to": [2, 29]})).is_err());
    // Commands that skip the locked objects.
    s.execute("select", &json!({"handles": [a, r]})).unwrap();
    assert_eq!(s.execute("erase.selection", &json!({})).unwrap()["erased"], 0);
    assert_eq!(s.execute("cutclip", &json!({"handles": [a]})).unwrap()["cut"], 0);
    assert_eq!(s.execute("stretch", &json!({"window": [[-1, -1], [11, 1]], "delta": [10, 0]})).unwrap()["stretched"], 0);
    s.execute("explode", &json!({"handles": [r]})).unwrap();
    // The interactive STRETCH (crossing window, base point, second point) too.
    s.start("stretch").unwrap();
    for (x, y) in [(-1.0, -1.0), (11.0, 1.0), (0.0, 0.0), (10.0, 0.0)] {
        s.input(crate::Input::Point(Vec2::new(x, y))).unwrap();
    }
    assert_eq!(model_dump(&s), before);
    // Unlocked, the same edits work.
    s.execute("layer.set", &json!({"name": "0", "locked": false})).unwrap();
    s.execute("trim", &json!({"handle": a, "pick": [2, 0], "edges": [b]})).unwrap();
    s.execute("explode", &json!({"handles": [r]})).unwrap();
    assert_ne!(model_dump(&s), before);
}

#[test]
fn pedit_preselected_line_asks_to_convert() {
    // Yes converts the pre-selected line and continues with the option prompt.
    let mut s = Session::new();
    let l = h(&s.execute("line", &json!({"points": [[0, 0], [10, 0]]})).unwrap());
    s.set_selection(vec![Handle::parse_hex(&l).unwrap()]);
    s.cmdline("pedit").unwrap();
    assert!(s.running.is_some());
    assert!(matches!(kind(&s, &l), EntityKind::Line(_)), "nothing changes before the answer");
    s.cmdline("y").unwrap();
    assert!(matches!(kind(&s, &l), EntityKind::LwPolyline(_)));
    s.cmdline("c").unwrap();
    s.cmdline("").unwrap();
    assert!(s.running.is_none());

    // No ends the command and leaves the line alone.
    let m = h(&s.execute("line", &json!({"points": [[0, 5], [10, 5]]})).unwrap());
    s.set_selection(vec![Handle::parse_hex(&m).unwrap()]);
    s.cmdline("pedit").unwrap();
    s.cmdline("n").unwrap();
    assert!(s.running.is_none());
    assert!(matches!(kind(&s, &m), EntityKind::Line(_)));
}

#[test]
fn offset_polyline_arc_bulge_follows_joined_endpoints() {
    let mut s = Session::new();
    // A diagonal line into a CCW semicircle centred on (10, 5); offsetting inward moves the arc start.
    let pl = pline(&mut s, json!([[0, -5], {"p": [10, 0], "bulge": 1}, [10, 10]]), false);
    s.execute("offset", &json!({"handle": pl, "distance": 1, "side": [12, 5]})).unwrap();
    let p = poly(&last(&s));
    let (a, b) = (p.vertices[1], p.vertices[2]);
    let (arc, ccw) = cadcraft_geom::bulge_to_arc(a.p, b.p, a.bulge).unwrap();
    assert!(ccw);
    assert!(near(arc.center, 10.0, 5.0), "arc centre drifted to {:?}", arc.center);
    assert!((arc.radius - 4.0).abs() < 1e-6, "radius {}", arc.radius);
}

/// Offset the polyline `pl` by 1 towards `side` with OFFSETGAPTYPE = `gap`.
fn offset_with_gap(pts: Value, closed: bool, side: [f64; 2], gap: i64) -> cadcraft_doc::LwPolyline {
    let mut s = Session::new();
    s.execute("setvar", &json!({"name": "OFFSETGAPTYPE", "value": gap})).unwrap();
    let pl = pline(&mut s, pts, closed);
    s.execute("offset", &json!({"handle": pl, "distance": 1, "side": side})).unwrap();
    poly(&last(&s))
}

fn area(p: &cadcraft_doc::LwPolyline) -> f64 {
    Polyline { vertices: p.vertices.clone(), closed: p.closed }.area()
}

fn square() -> Value {
    json!([[0, 0], [10, 0], [10, 10], [0, 10]])
}

#[test]
fn offset_gap_type_extends_fillets_or_chamfers_outside_corners() {
    let p = offset_with_gap(square(), true, [12.0, 5.0], 0);
    assert_eq!(p.vertices.len(), 4);
    assert!(p.vertices.iter().all(|v| v.bulge == 0.0));
    assert!((area(&p) - 144.0).abs() < 1e-9, "area {}", area(&p));

    let p = offset_with_gap(square(), true, [12.0, 5.0], 1);
    assert_eq!(p.vertices.len(), 8);
    let q = (std::f64::consts::PI / 8.0).tan();
    assert_eq!(p.vertices.iter().filter(|v| (v.bulge - q).abs() < 1e-9).count(), 4, "{:?}", p.vertices);
    assert_eq!(p.vertices.iter().filter(|v| v.bulge == 0.0).count(), 4);
    assert!((area(&p) - (140.0 + std::f64::consts::PI)).abs() < 1e-9, "area {}", area(&p));
    for v in p.vertices.iter().filter(|v| v.bulge != 0.0) {
        let (arc, ccw) = cadcraft_geom::bulge_to_arc(v.p, p.vertices[(p.vertices.iter().position(|w| w == v).unwrap() + 1) % 8].p, v.bulge).unwrap();
        assert!(ccw && (arc.radius - 1.0).abs() < 1e-9, "{arc:?}");
        assert!([(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)].iter().any(|&(x, y)| near(arc.center, x, y)), "{arc:?}");
    }

    let p = offset_with_gap(square(), true, [12.0, 5.0], 2);
    assert_eq!(p.vertices.len(), 8);
    assert!(p.vertices.iter().all(|v| v.bulge == 0.0));
    let k = std::f64::consts::SQRT_2 - 1.0;
    assert!(p.vertices.iter().any(|v| near(v.p, 10.0 + k, -1.0)) && p.vertices.iter().any(|v| near(v.p, 11.0, -k)), "{:?}", p.vertices);
    // Every chamfer lies at distance 1 from its corner.
    let corners = [Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0), Vec2::new(10.0, 10.0), Vec2::new(0.0, 10.0)];
    for i in 0..8 {
        let (a, b) = (p.vertices[i].p, p.vertices[(i + 1) % 8].p);
        if a.dist(b) < 2.0 {
            let c = corners.iter().min_by(|x, y| x.dist(a).total_cmp(&y.dist(a))).unwrap();
            assert!((cadcraft_geom::Line::new(a, b).dist(*c) - 1.0).abs() < 1e-9, "chamfer {a:?}-{b:?}");
        }
    }
    assert!((area(&p) - (144.0 - 2.0 * (1.0 - k) * (1.0 - k))).abs() < 1e-9, "area {}", area(&p));
}

#[test]
fn offset_gap_type_handles_open_outside_corners_in_both_orientations() {
    let k = std::f64::consts::SQRT_2 - 1.0;
    // A left turn offset to the right and a right turn offset to the left: the corner at (10, 0)
    // is outside in both, with the copies at y = -1 / x = 11 and y = 1 / x = 11.
    for (pts, side, sy) in [(json!([[0, 0], [10, 0], [10, 10]]), [5.0, -2.0], -1.0), (json!([[0, 0], [10, 0], [10, -10]]), [5.0, 2.0], 1.0)] {
        let p = offset_with_gap(pts.clone(), false, side, 1);
        assert_eq!(p.vertices.len(), 4, "{:?}", p.vertices);
        assert!(near(p.vertices[1].p, 10.0, sy) && near(p.vertices[2].p, 11.0, 0.0), "{:?}", p.vertices);
        let (arc, ccw) = cadcraft_geom::bulge_to_arc(p.vertices[1].p, p.vertices[2].p, p.vertices[1].bulge).unwrap();
        assert_eq!(ccw, sy < 0.0, "{arc:?}");
        assert!(near(arc.center, 10.0, 0.0) && (arc.radius - 1.0).abs() < 1e-9, "{arc:?}");

        let p = offset_with_gap(pts, false, side, 2);
        assert_eq!(p.vertices.len(), 4, "{:?}", p.vertices);
        assert!(p.vertices.iter().all(|v| v.bulge == 0.0));
        let (a, b) = (p.vertices[1].p, p.vertices[2].p);
        assert!(near(a, 10.0 + k, sy) && near(b, 11.0, sy * k), "{:?}", p.vertices);
        assert!((cadcraft_geom::Line::new(a, b).dist(Vec2::new(10.0, 0.0)) - 1.0).abs() < 1e-9, "chamfer {a:?}-{b:?}");
    }
}

#[test]
fn offset_gap_type_leaves_inside_corners_and_arc_joints_alone() {
    let inward: Vec<_> = (0..3).map(|g| offset_with_gap(square(), true, [5.0, 2.0], g).vertices).collect();
    assert_eq!(inward[0].len(), 4);
    assert!(inward.iter().all(|v| *v == inward[0]));
    // An L's inside corner.
    let l = json!([[0, 0], [10, 0], [10, 10]]);
    let inside: Vec<_> = (0..3).map(|g| offset_with_gap(l.clone(), false, [8.0, 2.0], g).vertices).collect();
    assert!(near(inside[0][1].p, 9.0, 1.0), "{:?}", inside[0]);
    assert!(inside.iter().all(|v| *v == inside[0]));
    // A line into an arc keeps its join.
    let la = json!([[0, -5], {"p": [10, 0], "bulge": 1}, [10, 10]]);
    let arcs: Vec<_> = (0..3).map(|g| offset_with_gap(la.clone(), false, [12.0, 5.0], g).vertices).collect();
    assert!(arcs.iter().all(|v| *v == arcs[0]));
    let outward: Vec<_> = (0..3).map(|g| offset_with_gap(la.clone(), false, [9.0, 5.0], g).vertices).collect();
    assert!(outward.iter().all(|v| *v == outward[0]));
}

#[test]
fn offset_gap_type_leaves_lines_around_a_collapsed_arc_joined() {
    // Offset 1 towards the centre of the radius-0.5 arc collapses it; the lines either side of
    // it never met, so no gap type fills a corner between them.
    let pts = json!([[-2, 0], {"p": [0, 0], "bulge": 1}, [0, -1], [1, -4]]);
    let joined: Vec<_> = (0..3).map(|g| offset_with_gap(pts.clone(), false, [-0.3, -0.5], g).vertices).collect();
    assert!(joined[0].iter().all(|v| v.bulge == 0.0), "arc collapsed: {:?}", joined[0]);
    assert!(joined.iter().all(|v| *v == joined[0]), "{joined:?}");
}

#[test]
fn offset_echoes_the_gap_type() {
    let mut s = Session::new();
    s.execute("setvar", &json!({"name": "OFFSETGAPTYPE", "value": 1})).unwrap();
    s.cmdline("offset").unwrap();
    assert!(s.log.iter().any(|l| l.contains("OFFSETGAPTYPE=1")), "{:?}", s.log);
}

#[test]
fn interactive_offset_previews_and_makes_the_gap_type_fill() {
    for (gap, bulged) in [(1, 4), (2, 0)] {
        let mut s = Session::new();
        s.execute("setvar", &json!({"name": "OFFSETGAPTYPE", "value": gap})).unwrap();
        pline(&mut s, square(), true);
        s.cmdline("offset 1").unwrap();
        s.input(crate::Input::Point(Vec2::new(10.0, 5.0))).unwrap();
        let shown: Vec<_> = s.preview(Vec2::new(12.0, 5.0)).into_iter().map(|e| poly(&e.kind)).collect();
        assert_eq!(shown.len(), 1, "gap {gap}");
        s.input(crate::Input::Point(Vec2::new(12.0, 5.0))).unwrap();
        let made = poly(&last(&s));
        assert_eq!(made.vertices.len(), 8, "gap {gap}: {:?}", made.vertices);
        assert_eq!(made.vertices.iter().filter(|v| v.bulge != 0.0).count(), bulged, "gap {gap}: {:?}", made.vertices);
        assert_eq!(shown.first().map(|p| &p.vertices), Some(&made.vertices), "gap {gap}: preview matches the copy");
    }
}

#[test]
fn offset_elliptical_arc_follows_picked_side() {
    let max_x = |side: Value| {
        let mut s = Session::new();
        let e = h(&s.execute("ellipse", &json!({"center": [0, 0], "major": [10, 0], "ratio": 0.5, "start": 0, "end": 90})).unwrap());
        s.execute("offset", &json!({"handle": e, "distance": 1, "side": side})).unwrap();
        let p = poly(&last(&s));
        p.vertices.iter().map(|v| v.p.x).fold(f64::MIN, f64::max)
    };
    let centre = max_x(json!([0, 0]));
    assert!((centre - 9.0).abs() < 0.05, "centre side went outward: max x = {centre}");
    let outer = max_x(json!([20, 20]));
    assert!((outer - 11.0).abs() < 0.05, "outer side went inward: max x = {outer}");
}

/// Nested references multiply visits even when no leaf results; NCOPY refuses past its visit budget.
#[test]
fn ncopy_charges_every_nested_visit() {
    use cadcraft_doc::{Block, Common, Entity, Insert};
    let mut s = Session::new();
    let d = s.doc_mut().unwrap();
    let mut n = 1;
    for level in 0..15 {
        let mut b = Block::new(&format!("B{level}"));
        for _ in 0..100 {
            let ins = Insert { block: format!("B{}", level + 1), ..Insert::default() };
            b.entities.push(Entity::new(Handle(n), EntityKind::Insert(ins)));
            n += 1;
        }
        d.blocks.insert(b.name.clone(), std::sync::Arc::new(b));
    }
    d.blocks.insert("B15".into(), std::sync::Arc::new(Block::new("B15")));
    let h = d.add(&Space::Model, Common::default(), EntityKind::Insert(Insert { block: "B0".into(), ..Insert::default() })).unwrap();
    let err = s.execute("ncopy", &json!({ "handle": h.hex() })).unwrap_err().to_string();
    assert!(err.contains("nests too many objects"), "{err}");
}

/// NCOPY copies up to the cap on generated objects, counting the pieces of a stretched polyline, and
/// refuses past it instead of copying more.
#[test]
fn ncopy_counts_pieces_against_the_cap() {
    use crate::cmd::curves::MAX_GEN;
    use cadcraft_doc::{Block, Common, Entity, Insert, LwPolyline};
    use cadcraft_geom::PolyVertex;
    let mut s = Session::new();
    let d = s.doc_mut().unwrap();
    // A closed polyline with four arc segments: four pieces under a stretched insertion.
    let vertex = |x: f64| PolyVertex { p: Vec2::new(x, 0.0), bulge: 1.0, start_width: 0.0, end_width: 0.0 };
    let mut b = Block::new("P");
    let poly =
        LwPolyline { vertices: (0..4).map(|i| vertex(f64::from(i))).collect(), closed: true, const_width: 0.0, elevation: 0.0, plinegen: false };
    b.entities.push(Entity::new(Handle(1), EntityKind::LwPolyline(poly)));
    d.blocks.insert("P".into(), std::sync::Arc::new(b));
    let mut copy = |n: usize| {
        let mut outer = Block::new("O");
        for i in 0..n {
            let ins = Insert { block: "P".into(), ..Insert::default() };
            outer.entities.push(Entity::new(Handle(10 + i as u64), EntityKind::Insert(ins)));
        }
        let d = s.doc_mut().unwrap();
        d.blocks.insert("O".into(), std::sync::Arc::new(outer));
        let at = Insert { block: "O".into(), scale: cadcraft_geom::Vec3::new(2.0, 0.5, 1.0), ..Insert::default() };
        let h = d.add(&Space::Model, Common::default(), EntityKind::Insert(at)).unwrap();
        s.execute("ncopy", &json!({ "handle": h.hex() }))
    };
    assert_eq!(copy(MAX_GEN / 4).unwrap()["handles"].as_array().unwrap().len(), MAX_GEN);
    let err = copy(MAX_GEN / 4 + 1).unwrap_err().to_string();
    assert!(err.contains("nests too many objects"), "{err}");
}

/// A pick copies one object, so a reference holding more than the cap on generated objects can still
/// be picked from, though not copied whole.
#[test]
fn ncopy_picks_from_a_block_larger_than_the_cap() {
    use crate::cmd::curves::MAX_GEN;
    use cadcraft_doc::{Block, Common, Entity, Insert, Line};
    let mut s = Session::new();
    let d = s.doc_mut().unwrap();
    let mut b = Block::new("L");
    for i in 0..=MAX_GEN + 5_000 {
        let y = i as f64;
        let line = Line { a: cadcraft_geom::Vec3::new(0.0, y, 0.0), b: cadcraft_geom::Vec3::new(1.0, y, 0.0) };
        b.entities.push(Entity::new(Handle(1 + i as u64), EntityKind::Line(line)));
    }
    d.blocks.insert("L".into(), std::sync::Arc::new(b));
    let h = d.add(&Space::Model, Common::default(), EntityKind::Insert(Insert { block: "L".into(), ..Insert::default() })).unwrap();
    let r = s.execute("ncopy", &json!({ "handle": h.hex(), "pick": [0.5, 3.0] })).unwrap();
    assert_eq!(r["handles"].as_array().unwrap().len(), 1);
    let copied = kind(&s, r["handles"][0].as_str().unwrap());
    assert!(matches!(&copied, EntityKind::Line(l) if (l.a.y - 3.0).abs() < 1e-9), "{copied:?}");
    let err = s.execute("ncopy", &json!({ "handle": h.hex() })).unwrap_err().to_string();
    assert!(err.contains("nests too many objects"), "{err}");
}

/// In a stretched reference, a polyline with arcs is more than the cap on generated objects as
/// pieces: picking a line next to it still copies the line, picking the polyline is refused, and
/// the status line names the polyline, not its first piece.
#[test]
fn ncopy_pick_of_a_stretched_polyline_is_refused_only_for_its_own_pieces() {
    use crate::cmd::curves::MAX_GEN;
    use cadcraft_doc::{Block, Common, Entity, Insert, Line, LwPolyline};
    use cadcraft_geom::{PolyVertex, Vec3};
    let mut s = Session::new();
    let d = s.doc_mut().unwrap();
    let mut b = Block::new("M");
    let line = Line { a: Vec3::new(0.0, 0.0, 0.0), b: Vec3::new(1.0, 0.0, 0.0) };
    b.entities.push(Entity::new(Handle(1), EntityKind::Line(line)));
    let vertices = (0..MAX_GEN + 10).map(|i| PolyVertex { p: Vec2::new(i as f64, 100.0), bulge: 1.0, start_width: 0.0, end_width: 0.0 }).collect();
    let poly = LwPolyline { vertices, closed: true, const_width: 0.0, elevation: 0.0, plinegen: false };
    b.entities.push(Entity::new(Handle(2), EntityKind::LwPolyline(poly)));
    d.blocks.insert("M".into(), std::sync::Arc::new(b));
    let at = Insert { block: "M".into(), scale: Vec3::new(2.0, 0.5, 1.0), ..Insert::default() };
    let h = d.add(&Space::Model, Common::default(), EntityKind::Insert(at)).unwrap();
    let r = s.execute("ncopy", &json!({ "handle": h.hex(), "pick": [1.0, 0.0], "delta": [0, -20] })).unwrap();
    assert!(matches!(kind(&s, r["handles"][0].as_str().unwrap()), EntityKind::Line(_)));
    let err = s.execute("ncopy", &json!({ "handle": h.hex(), "pick": [100.0, 50.0] })).unwrap_err().to_string();
    assert!(err.contains("Too many objects"), "{err}");
    // The same pick at the prompt: refused, then the line next to it, named as what it is.
    s.cmdline("ncopy").unwrap();
    let _ = s.input(crate::Input::Point(Vec2::new(100.0, 50.0)));
    assert!(s.log.iter().any(|l| l.contains("Too many objects")), "{:?}", s.log);
    assert!(!s.log.iter().any(|l| l.contains("Nested object")), "{:?}", s.log);
    s.input(crate::Input::Point(Vec2::new(1.0, 0.0))).unwrap();
    assert!(s.log.iter().any(|l| l.contains("Nested object: Line")), "{:?}", s.log);
}

/// Bulges that never become arcs (rounding noise, or on a segment of no length) leave a polyline
/// without arcs too: a stretched reference copies it whole, however many vertices it has.
#[test]
fn ncopy_keeps_a_polyline_whose_bulges_are_not_arcs_whole() {
    use crate::cmd::curves::MAX_GEN;
    use cadcraft_doc::{Block, Common, Entity, Insert, LwPolyline};
    use cadcraft_geom::{PolyVertex, Vec3};
    for noise in [true, false] {
        let mut s = Session::new();
        let d = s.doc_mut().unwrap();
        let n = MAX_GEN + 2;
        // Noise: a bulge of 1e-13 everywhere. Else: one bulge, on a segment between equal points.
        let vertex = |i: usize| {
            let (x, bulge) = if noise { (i as f64, 1e-13) } else { (i as f64, if i == 1 { 1.0 } else { 0.0 }) };
            let x = if !noise && i == 2 { 1.0 } else { x };
            PolyVertex { p: Vec2::new(x, 0.0), bulge, start_width: 0.0, end_width: 0.0 }
        };
        let poly = LwPolyline { vertices: (0..n).map(vertex).collect(), closed: false, const_width: 0.0, elevation: 0.0, plinegen: false };
        let mut b = Block::new("N");
        b.entities.push(Entity::new(Handle(1), EntityKind::LwPolyline(poly)));
        d.blocks.insert("N".into(), std::sync::Arc::new(b));
        let at = Insert { block: "N".into(), scale: Vec3::new(2.0, 0.5, 1.0), ..Insert::default() };
        let h = d.add(&Space::Model, Common::default(), EntityKind::Insert(at)).unwrap();
        let r = s.execute("ncopy", &json!({ "handle": h.hex() })).unwrap();
        assert_eq!(r["handles"].as_array().unwrap().len(), 1, "noise {noise}");
        assert!(matches!(kind(&s, r["handles"][0].as_str().unwrap()), EntityKind::LwPolyline(_)), "noise {noise}");
    }
}

/// An open polyline whose only bulge is on its last vertex has no arc: a stretched reference copies
/// it whole, as one polyline, however many vertices it has.
#[test]
fn ncopy_keeps_an_open_polyline_without_an_arc_whole() {
    use crate::cmd::curves::MAX_GEN;
    use cadcraft_doc::{Block, Common, Entity, Insert, LwPolyline};
    use cadcraft_geom::{PolyVertex, Vec3};
    let mut s = Session::new();
    let d = s.doc_mut().unwrap();
    let n = MAX_GEN + 2;
    let vertices = (0..n)
        .map(|i| PolyVertex { p: Vec2::new(i as f64, 0.0), bulge: if i + 1 == n { 1.0 } else { 0.0 }, start_width: 0.0, end_width: 0.0 })
        .collect();
    let poly = LwPolyline { vertices, closed: false, const_width: 0.0, elevation: 0.0, plinegen: false };
    let mut b = Block::new("O");
    b.entities.push(Entity::new(Handle(1), EntityKind::LwPolyline(poly)));
    d.blocks.insert("O".into(), std::sync::Arc::new(b));
    let at = Insert { block: "O".into(), scale: Vec3::new(2.0, 0.5, 1.0), ..Insert::default() };
    let h = d.add(&Space::Model, Common::default(), EntityKind::Insert(at)).unwrap();
    let r = s.execute("ncopy", &json!({ "handle": h.hex() })).unwrap();
    assert_eq!(r["handles"].as_array().unwrap().len(), 1);
    assert!(matches!(kind(&s, r["handles"][0].as_str().unwrap()), EntityKind::LwPolyline(_)));
}

/// STRETCH against what AutoCAD 2024 stores for the same crossing window and displacement (5, 3)
/// (black-box: synthetic objects in accoreconsole, read back with `entget`): the ends of an arc
/// that are inside move and the arc keeps its height (bulge × chord / 2), as does a polyline arc
/// segment; the centre alone moves nothing; a spline's control points inside move.
#[test]
fn stretch_arcs_bulges_and_splines_match_autocad() {
    enum Want {
        Arc([f64; 2], f64, f64, f64),
        Bulges(&'static [f64]),
        Control(&'static [[f64; 2]]),
    }
    // ((seed command, params), crossing window, what AutoCAD stores)
    let cases: Vec<((&str, Value), [[f64; 2]; 2], Want)> = vec![
        // SX-ARC-1END: one end of the arc inside.
        (
            ("arc", json!({"center": [0.0, 0.0], "radius": 20.0, "start": 0.0, "end": 90.0})),
            [[15.0, -5.0], [30.0, 5.0]],
            Want::Arc([3.17984478246544, -2.20611061402141], 22.43262716319083, 0.2342130724507349, 1.713026264953702),
        ),
        // SX2-ARC-ENDPT: the other end inside.
        (
            ("arc", json!({"center": [0.0, 0.0], "radius": 20.0, "start": 0.0, "end": 90.0})),
            [[-5.0, 15.0], [5.0, 25.0]],
            Want::Arc([1.476584509301813, 4.310815984327269], 19.01841360081773, 6.054532724492258, 1.384456456611818),
        ),
        // SX2-ARC-BIG-END: an arc over 180 degrees, its end inside.
        (
            ("arc", json!({"center": [0.0, 0.0], "radius": 20.0, "start": 30.0, "end": 300.0})),
            [[5.0, -25.0], [15.0, -12.0]],
            Want::Arc([1.341732093243006, -0.7463649967436295], 19.25631435504786, 0.5920576993601167, 5.500876277544912),
        ),
        // SX2-ARC-CEN: only the centre inside: unchanged.
        (
            ("arc", json!({"center": [0.0, 0.0], "radius": 20.0, "start": 0.0, "end": 90.0})),
            [[-3.0, -3.0], [16.0, 16.0]],
            Want::Arc([0.0, 0.0], 20.0, 0.0, std::f64::consts::FRAC_PI_2),
        ),
        // SX-ARC-ALL: the whole arc inside: moved.
        (
            ("arc", json!({"center": [0.0, 0.0], "radius": 20.0, "start": 0.0, "end": 90.0})),
            [[-5.0, -5.0], [30.0, 30.0]],
            Want::Arc([5.0, 3.0], 20.0, 0.0, std::f64::consts::FRAC_PI_2),
        ),
        // A full-sweep arc (start = end) inside the window: moved whole, though its chord is zero.
        (
            ("arc", json!({"center": [0.0, 0.0], "radius": 20.0, "start": 45.0, "end": 45.0})),
            [[-25.0, -25.0], [25.0, 25.0]],
            Want::Arc([5.0, 3.0], 20.0, std::f64::consts::FRAC_PI_4, std::f64::consts::FRAC_PI_4),
        ),
        // SX-PLA-V1: the vertex starting an arc segment.
        (
            (
                "pline",
                json!({"vertices": [{"p": [0.0, 0.0], "bulge": 0.0}, {"p": [30.0, 0.0], "bulge": 0.5}, {"p": [45.0, 20.0], "bulge": 0.0}, {"p": [60.0, 20.0], "bulge": 0.0}], "closed": false}),
            ),
            [[25.0, -5.0], [35.0, 5.0]],
            Want::Bulges(&[0.0, 0.6337751582042422, 0.0, 0.0]),
        ),
        // SX-PLA-V2: the vertex ending an arc segment.
        (
            (
                "pline",
                json!({"vertices": [{"p": [0.0, 0.0], "bulge": 0.0}, {"p": [30.0, 0.0], "bulge": 0.5}, {"p": [45.0, 20.0], "bulge": 0.0}, {"p": [60.0, 20.0], "bulge": 0.0}], "closed": false}),
            ),
            [[40.0, 15.0], [50.0, 25.0]],
            Want::Bulges(&[0.0, 0.4101116968279916, 0.0, 0.0]),
        ),
        // SX2-PLA-NEG: a negative bulge over 180 degrees.
        (
            (
                "pline",
                json!({"vertices": [{"p": [0.0, 0.0], "bulge": 0.0}, {"p": [30.0, 0.0], "bulge": -1.5}, {"p": [45.0, 20.0], "bulge": 0.0}, {"p": [60.0, 20.0], "bulge": 0.0}], "closed": false}),
            ),
            [[40.0, 15.0], [50.0, 25.0]],
            Want::Bulges(&[0.0, -1.230335090483974, 0.0, 0.0]),
        ),
        // SX3-SPL-CV-ONLY: a window holding a control point but missing the drawn curve selects
        // nothing in AutoCAD ("0 found"), so the spline stays as it was.
        (
            ("spline", json!({"control": [[0.0, 0.0], [10.0, 100.0], [20.0, 100.0], [30.0, 0.0]], "degree": 3})),
            [[5.0, 95.0], [15.0, 105.0]],
            Want::Control(&[[0.0, 0.0], [10.0, 100.0], [20.0, 100.0], [30.0, 0.0]]),
        ),
        // SX3-SPL-CV-CROSS: the same control point in a window that also crosses the curve moves.
        (
            ("spline", json!({"control": [[0.0, 0.0], [10.0, 100.0], [20.0, 100.0], [30.0, 0.0]], "degree": 3})),
            [[5.0, 40.0], [15.0, 105.0]],
            Want::Control(&[[0.0, 0.0], [15.0, 103.0], [20.0, 100.0], [30.0, 0.0]]),
        ),
        // SX-SPL: two control points inside.
        (
            ("spline", json!({"control": [[0.0, 0.0], [10.0, 10.0], [20.0, 0.0], [30.0, 10.0]], "degree": 3})),
            [[15.0, -5.0], [35.0, 15.0]],
            Want::Control(&[[0.0, 0.0], [10.0, 10.0], [25.0, 3.0], [35.0, 13.0]]),
        ),
    ];
    let same = |a: f64, b: f64| (a - b).abs() <= 1e-9 * a.abs().max(b.abs()).max(1.0);
    let same_angle = |a: f64, b: f64| {
        let d = (a - b).rem_euclid(std::f64::consts::TAU);
        d < 1e-9 || std::f64::consts::TAU - d < 1e-9
    };
    for ((seed, params), window, want) in cases {
        let mut s = Session::new();
        let hd = h(&s.execute(seed, &params).unwrap());
        s.execute("stretch", &json!({"window": window, "delta": [5.0, 3.0]})).unwrap();
        match (kind(&s, &hd), want) {
            (EntityKind::Arc(a), Want::Arc(c, r, start, end)) => assert!(
                same(a.center.x, c[0]) && same(a.center.y, c[1]) && same(a.radius, r) && same_angle(a.start, start) && same_angle(a.end, end),
                "{window:?}: {a:?}"
            ),
            (EntityKind::LwPolyline(p), Want::Bulges(want)) => {
                let got: Vec<f64> = p.vertices.iter().map(|v| v.bulge).collect();
                assert!(got.len() == want.len() && got.iter().zip(want).all(|(a, b)| same(*a, *b)), "{window:?}: {got:?} / {want:?}");
            }
            (EntityKind::Spline(sp), Want::Control(want)) => {
                let ok = sp.control.len() == want.len() && sp.control.iter().zip(want).all(|(p, w)| same(p.x, w[0]) && same(p.y, w[1]));
                assert!(ok, "{window:?}: {:?} / {want:?}", sp.control);
            }
            (k, _) => panic!("{window:?}: {k:?}"),
        }
    }
    // A spline built from fit points: the fit points inside move and it is fitted through them
    // again, keeping its fit data; all of them inside, it moves whole (AutoCAD 2024, `entget`
    // after STRETCH of a spline stored with these fit points only).
    let fit = [[200.0, 0.0], [210.0, 10.0], [220.0, 0.0], [230.0, 10.0]];
    let fit_cases: [([[f64; 2]; 2], [f64; 2], [[f64; 2]; 4]); 3] = [
        ([[225.0, 5.0], [235.0, 15.0]], [5.0, 0.0], [[200.0, 0.0], [210.0, 10.0], [220.0, 0.0], [235.0, 10.0]]),
        ([[205.0, 5.0], [215.0, 15.0]], [0.0, 5.0], [[200.0, 0.0], [210.0, 15.0], [220.0, 0.0], [230.0, 10.0]]),
        ([[195.0, -5.0], [235.0, 15.0]], [5.0, 5.0], [[205.0, 5.0], [215.0, 15.0], [225.0, 5.0], [235.0, 15.0]]),
    ];
    for (window, delta, want) in fit_cases {
        let mut s = Session::new();
        let hd = h(&s.execute("spline", &json!({ "fit": fit })).unwrap());
        s.execute("stretch", &json!({ "window": window, "delta": delta })).unwrap();
        let EntityKind::Spline(sp) = kind(&s, &hd) else { panic!("not a spline") };
        let got: Vec<[f64; 2]> = sp.fit.iter().map(|p| [p.x, p.y]).collect();
        assert!(got.len() == 4 && got.iter().zip(want).all(|(g, w)| same(g[0], w[0]) && same(g[1], w[1])), "{window:?}: {got:?}");
        // The curve still runs through them.
        let (lo, hi) = sp.domain();
        for w in want {
            let q = cadcraft_geom::Vec2::new(w[0], w[1]);
            let near = (0..=4000).map(|i| sp.eval(lo + (hi - lo) * f64::from(i) / 4000.0).dist(q)).fold(f64::INFINITY, f64::min);
            assert!(near < 1e-2, "{window:?}: {w:?} is {near} off the curve");
        }
    }
    // A stretch that brings an arc segment's ends together leaves no arc to keep: the bulge goes.
    let mut s = Session::new();
    let p = pline(&mut s, json!([{"p": [0, 0], "bulge": 0.5}, [10, 0], [20, 0]]), false);
    s.execute("stretch", &json!({"window": [[9, -1], [11, 1]], "delta": [-10, 0]})).unwrap();
    assert_eq!(poly(&kind(&s, &p)).vertices.iter().map(|v| v.bulge).collect::<Vec<_>>(), [0.0, 0.0, 0.0]);
}

/// A number in [0, 1) from a fixed-seed generator, for the PEDIT Join corner checks.
fn unit(seed: &mut u64) -> f64 {
    *seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
    f64::from(u32::try_from(*seed >> 32).unwrap()) / 4_294_967_296.0
}

/// How far a generated line's end sits off its corner: not at all, up to 0.45 along the line
/// either way, or up to 0.45 in any direction.
fn wobble(seed: &mut u64, along: Vec2) -> Vec2 {
    let r = unit(seed);
    if r < 0.2 {
        Vec2::ZERO
    } else if r < 0.5 {
        along * (0.9 * unit(seed) - 0.45)
    } else {
        let t = unit(seed) * std::f64::consts::TAU;
        Vec2::new(t.cos(), t.sin()) * (0.45 * unit(seed))
    }
}

/// A chain of 2 to 5 lines to join with a fuzz of 1: their ends lie near the corners of a path
/// whose steps are often shorter than the fuzz and whose turns are often none or slight, each
/// end off its corner as [`wobble`] puts it, so every gap is within the fuzz. A quarter of those
/// of three lines or more close.
fn corner_chain(seed: &mut u64) -> Chain {
    let r = unit(seed);
    let n = if r < 0.25 {
        2
    } else if r < 0.5 {
        3
    } else if r < 0.75 {
        4
    } else {
        5
    };
    let closed = n >= 3 && unit(seed) < 0.25;
    let mut heading = unit(seed) * std::f64::consts::TAU;
    let mut corners = vec![Vec2::ZERO];
    for _ in 0..n {
        let r = unit(seed);
        let step = if r < 0.35 {
            0.05 + 0.85 * unit(seed)
        } else if r < 0.6 {
            1.0 + 2.0 * unit(seed)
        } else {
            3.0 + 17.0 * unit(seed)
        };
        let (r, sign) = (unit(seed), if unit(seed) < 0.5 { -1.0 } else { 1.0 });
        heading += sign
            * if r < 0.2 {
                0.0
            } else if r < 0.45 {
                0.1 * unit(seed)
            } else if r < 0.75 {
                0.1 + 1.4 * unit(seed)
            } else {
                1.5 + 1.5 * unit(seed)
            };
        let last = corners[corners.len() - 1];
        corners.push(last + Vec2::new(heading.cos(), heading.sin()) * step);
    }
    let segs = (0..n)
        .map(|k| {
            let (p, q) = (corners[k], corners[if closed { (k + 1) % n } else { k + 1 }]);
            let along = (q - p).normalized();
            let a = p + wobble(seed, along);
            let b = q + wobble(seed, along);
            Segment::Line(Line::new(a, if a.dist(b) < 1e-3 { a + along * 0.05 } else { b }))
        })
        .collect();
    Chain { segs, closed }
}

/// Whether lines `a` and `b`, in a row, meet at a corner by the rule `meet_lines_at_corners`
/// documents: their ends within the fuzz but apart, their lines crossing where neither end moves
/// more than ten fuzz distances nor to within a billionth of its line's length of its far end, or
/// past it.
fn corner_gap(a: Line, b: Line, fuzz: f64) -> bool {
    if a.b == b.a || a.b.dist(b.a) > fuzz {
        return false;
    }
    let Some(x) = super::pedit::crossing(a, b) else { return false };
    let keeps = |far: Vec2, near: Vec2| near.dist(x) <= 10.0 * fuzz && (near - far).dot(x - far) > 1e-9 * (near - far).len2();
    keeps(a.a, a.b) && keeps(b.b, b.a)
}

/// Where each of `lines` is among the segments of `out`, the chain they were joined into: a
/// segment from one line's end to the next one's start, while there are more segments than
/// lines left, joins two lines that both keep their ends.
fn segment_of_each(lines: &[Line], out: &Chain) -> Vec<usize> {
    let (n, mut m) = (lines.len(), 0);
    let mut at = Vec::new();
    for k in 0..n {
        let bridge = |l: &Line| k > 0 && l.a == lines[k - 1].b && l.b == lines[k].a;
        if out.segs.len() - m > n - k && matches!(out.segs.get(m), Some(Segment::Line(l)) if bridge(l)) {
            m += 1;
        }
        at.push(m);
        m += 1;
    }
    at
}

/// The span the polyline from `chain` draws for its segment `m`: from that segment's start to
/// the next one's, or to its own end at the end of an open chain.
fn drawn(chain: &Chain, m: usize) -> (Vec2, Vec2) {
    let v: Vec<Vec2> = chain.vertices().iter().map(|v| v.p).collect();
    (v[m], v[if m + 1 < v.len() { m + 1 } else { 0 }])
}

/// The rules PEDIT Join's corners keep (#3784, #4151 review), over a few thousand generated
/// chains of two to five lines with short lines and near-collinear neighbours, joined with a
/// fuzz of 1, each also the other way round: (a) no line drawn running forward before the
/// corners (the polyline from each segment's start to the next one's) is drawn running back or
/// of no length after; (b) a line with a corner that keeps both its ends has both in the
/// polyline, the end on the corner's side included; (c) the chain the other way round gives the
/// same segments the other way round. Every chain is checked before the test fails; the counts
/// are of chains.
#[test]
fn pedit_join_corners_keep_their_rules_over_generated_chains() {
    use super::pedit::{JoinType, meet_lines_at_corners};
    const CASES: usize = 4000;
    let fuzz = 1.0;
    let mut seed = 3784_u64;
    let (mut back, mut lost, mut order, mut cornered, mut kept, mut bridged) = (Vec::new(), Vec::new(), Vec::new(), 0, 0, 0);
    for case in 0..CASES {
        let input = corner_chain(&mut seed);
        let mut out = input.clone();
        meet_lines_at_corners(&mut out, fuzz, JoinType::Extend);
        let reversed = input.reversed();
        let mut out_reversed = reversed.clone();
        meet_lines_at_corners(&mut out_reversed, fuzz, JoinType::Extend);
        let again = out_reversed.reversed();
        // The same to the last bit; a closed chain may start at another of its segments.
        let turn = if input.closed { again.segs.iter().position(|s| out.segs.first() == Some(s)).unwrap_or(0) } else { 0 };
        if again.segs.iter().cycle().skip(turn).take(again.segs.len()).ne(&out.segs) {
            order.push(case);
        }
        let (mut is_back, mut is_lost, mut has_corner, mut has_kept) = (false, false, false, false);
        for (chain, joined) in [(&input, &out), (&reversed, &out_reversed)] {
            let lines: Vec<Line> = chain.segs.iter().filter_map(|s| if let Segment::Line(l) = s { Some(*l) } else { None }).collect();
            let n = lines.len();
            let at = segment_of_each(&lines, joined);
            for (k, l) in lines.iter().enumerate() {
                let dir = l.b - l.a;
                let ((p, q), (bp, bq)) = (drawn(joined, at[k]), drawn(chain, k));
                is_back |= (q - p).dot(dir) <= 0.0 && (bq - bp).dot(dir) > 0.0;
                let after = (k + 1 < n || chain.closed) && corner_gap(*l, lines[(k + 1) % n], fuzz);
                let before = (k > 0 || chain.closed) && corner_gap(lines[(k + n - 1) % n], *l, fuzz);
                let whole = matches!(joined.segs.get(at[k]), Some(Segment::Line(m)) if m == l) && (before || after);
                has_corner |= before || after;
                has_kept |= whole;
                is_lost |= whole && after && q != l.b;
            }
        }
        cornered += usize::from(has_corner);
        bridged += usize::from(out.segs.len() > input.segs.len());
        kept += usize::from(has_kept);
        if is_back {
            back.push(case);
        }
        if is_lost {
            lost.push(case);
        }
    }
    assert!(back.is_empty() && lost.is_empty() && order.is_empty(), "of {CASES} chains, (a) {back:?}\n(b) {lost:?}\n(c) {order:?}");
    // The chains reach the cases the rules are about.
    assert!(
        cornered > CASES / 2 && kept > CASES / 20 && bridged > 0,
        "{cornered} with a corner, {kept} with a line kept whole, {bridged} with a segment across a gap"
    );
}

/// #4151 review: four lines in a row, joined with a fuzz of 1 as drawn. The second, (-0.5,-0.5)
/// to (0.5,0.5), meets the first, x + y = 0.4, at (0.2,0.2) and the x axis, which the third runs
/// along, at the origin: going back along it, so it keeps its ends. The third would meet the
/// fourth (through (2.7,0.5) and (4.7,0.917)) at x = 2.7 - 0.5 / (0.417 / 2), about 0.302, but
/// would then run from the second's end (0.5,0.5) back to there, so it keeps its ends too, and a
/// segment joins the two. (PEDIT itself takes the second line the other way round, by its end
/// nearer the first, and then no line keeps its ends; this is the chain as the review gave it.)
/// Each line is drawn its own way and the two keep both ends, the chain either way round.
#[test]
fn pedit_join_corners_run_a_line_its_own_way_from_a_neighbour_that_keeps_its_ends() {
    let l = |a: [f64; 2], b: [f64; 2]| Line::new(Vec2::new(a[0], a[1]), Vec2::new(b[0], b[1]));
    let lines = [l([-0.8, 1.2], [0.2, 0.2]), l([-0.5, -0.5], [0.5, 0.5]), l([-0.2, 0.0], [3.0, 0.0]), l([2.7, 0.5], [4.7, 0.917])];
    let input = Chain { segs: lines.iter().map(|l| Segment::Line(*l)).collect(), closed: false };
    for chain in [input.clone(), input.reversed()] {
        let mut out = chain.clone();
        super::pedit::meet_lines_at_corners(&mut out, 1.0, super::pedit::JoinType::Extend);
        let lines: Vec<Line> = chain.segs.iter().filter_map(|s| if let Segment::Line(l) = s { Some(*l) } else { None }).collect();
        let at = segment_of_each(&lines, &out);
        let points: Vec<Vec2> = out.vertices().iter().map(|v| v.p).collect();
        for (k, l) in lines.iter().enumerate() {
            let (p, q) = drawn(&out, at[k]);
            assert!((q - p).dot(l.b - l.a) > 0.0, "line {k} drawn from {p:?} to {q:?}: {points:?}");
        }
        for l in &lines[1..3] {
            assert!(points.contains(&l.a) && points.contains(&l.b), "{l:?} keeps its ends: {points:?}");
        }
    }
}
