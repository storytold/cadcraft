//! BREAK, BREAKATPOINT and TRIM keep a polyline's segment widths: at every point of a piece the
//! width is what the source polyline had there, so a taper is cut where the object is cut.

use cadcraft_engine::Session;
use cadcraft_engine::doc::{EntityKind, LwPolyline};
use cadcraft_engine::geom::{Polyline, Segment};
use serde_json::{Value, json};

/// The segments of a polyline, each with its start and end width.
fn spans(l: &LwPolyline) -> Vec<(Segment, f64, f64)> {
    let n = l.vertices.len();
    (0..if l.closed { n } else { n - 1 })
        .flat_map(|i| {
            let (v, w) = (l.vertices[i], l.vertices[(i + 1) % n]);
            Polyline { vertices: vec![v, w], closed: false }.segments().into_iter().map(move |s| (s, v.start_width, v.end_width))
        })
        .collect()
}

fn polylines(s: &Session) -> Vec<LwPolyline> {
    s.doc()
        .unwrap()
        .model
        .iter()
        .filter_map(|e| match &e.kind {
            EntityKind::LwPolyline(l) => Some(l.clone()),
            _ => None,
        })
        .collect()
}

/// Draws the polyline (object 100), runs `steps` on it and compares every piece with it.
fn assert_widths_kept(vertices: Value, closed: bool, steps: &[(&str, Value)]) {
    let mut s = Session::new();
    s.execute("pline", &json!({ "vertices": vertices, "closed": closed })).unwrap();
    let source = spans(&polylines(&s)[0]);
    for (command, params) in steps {
        s.execute(command, params).unwrap();
    }
    let pieces = polylines(&s);
    assert!(!pieces.is_empty());
    for piece in &pieces {
        for (seg, w0, w1) in spans(piece) {
            for u in [0.01, 0.5, 0.99] {
                let p = seg.at(u);
                let (of, a, b) = source.iter().find(|(o, ..)| o.closest(p).dist(p) < 1e-7).expect("a piece lies on the source");
                let c = of.closest(p);
                let t = of.at(0.0).dist(c);
                // The fraction of the source segment at `p`: by chord on a line, by angle on an arc.
                let t = match of {
                    Segment::Line(_) => t / of.len(),
                    Segment::Arc { arc, .. } => (t / (2.0 * arc.radius)).min(1.0).asin() * 2.0 * arc.radius / of.len(),
                };
                let (want, got) = (a + (b - a) * t, w0 + (w1 - w0) * u);
                assert!((want - got).abs() < 1e-6, "width {got} at {p:?}, the source has {want}; piece {piece:?}");
            }
        }
    }
}

/// A taper from 0 to 4, then a band 4 wide, then a taper back to 1.
fn open() -> Value {
    json!([
        { "p": [0, 0], "startWidth": 0, "endWidth": 4 },
        { "p": [20, 0], "startWidth": 4, "endWidth": 4 },
        { "p": [20, 20], "startWidth": 4, "endWidth": 1 },
        [0, 20]
    ])
}

/// A square with a different taper on each side, the closing side included.
fn square() -> Value {
    json!([
        { "p": [0, 0], "startWidth": 1, "endWidth": 2 },
        { "p": [20, 0], "startWidth": 2, "endWidth": 5 },
        { "p": [20, 20], "startWidth": 3, "endWidth": 1 },
        { "p": [0, 20], "startWidth": 6, "endWidth": 2 }
    ])
}

fn line(a: [f64; 2], b: [f64; 2]) -> (&'static str, Value) {
    ("line", json!({ "points": [a, b] }))
}

#[test]
fn break_keeps_the_widths_of_an_open_polyline() {
    assert_widths_kept(open(), false, &[("break", json!({ "handle": "100", "p1": [5, 0], "p2": [20, 10] }))]);
}

#[test]
fn breakatpoint_keeps_the_widths() {
    assert_widths_kept(open(), false, &[("breakatpoint", json!({ "handle": "100", "at": [20, 15] }))]);
}

#[test]
fn a_cut_arc_takes_the_width_at_the_same_angle() {
    let arc = json!([{ "p": [0, 0], "bulge": 1, "startWidth": 1, "endWidth": 5 }, [20, 0]]);
    assert_widths_kept(arc, false, &[("breakatpoint", json!({ "handle": "100", "at": [5, -8.660254037844386] }))]);
}

#[test]
fn break_keeps_the_widths_round_a_closed_polylines_start() {
    assert_widths_kept(square(), true, &[("break", json!({ "handle": "100", "p1": [5, 0], "p2": [20, 10] }))]);
    assert_widths_kept(square(), true, &[("breakatpoint", json!({ "handle": "100", "at": [20, 10] }))]);
}

#[test]
fn trim_keeps_the_widths() {
    let pick = |at: [f64; 2]| ("trim", json!({ "handle": "100", "pick": at, "edges": ["101"] }));
    assert_widths_kept(open(), false, &[line([10.0, -5.0], [10.0, 5.0]), pick([3.0, 0.0])]);
    assert_widths_kept(open(), false, &[line([10.0, -5.0], [10.0, 25.0]), pick([20.0, 10.0])]);
    assert_widths_kept(square(), true, &[line([10.0, -5.0], [10.0, 25.0]), pick([20.0, 10.0])]);
}

#[test]
fn a_repeated_vertex_does_not_shift_the_widths_to_another_segment() {
    let doubled = json!([
        { "p": [0, 0], "startWidth": 1, "endWidth": 2 },
        { "p": [10, 0], "startWidth": 9, "endWidth": 9 },
        { "p": [10, 0], "startWidth": 3, "endWidth": 5 },
        [30, 0]
    ]);
    assert_widths_kept(doubled, false, &[("breakatpoint", json!({ "handle": "100", "at": [20, 0] }))]);
}
