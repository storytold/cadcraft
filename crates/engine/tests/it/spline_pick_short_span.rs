//! TRIM and MEASURE find the point picked on a spline through the search BREAK uses. A knot span
//! can be very short in parameter and long on the drawing; a pick on such a span is found there,
//! not on a longer span that passes nearer to it than any evenly spread sample of its own.

use cadcraft_engine::Session;
use cadcraft_engine::doc::{EntityKind, Handle};
use cadcraft_engine::geom::{Spline, Vec2};
use serde_json::{Value, json};

const START: Vec2 = Vec2 { x: 0.0, y: 0.0 };
const PICK: Vec2 = Vec2 { x: 100.0, y: 10.0 };
const END: Vec2 = Vec2 { x: 200.0, y: 20.0 };

/// A polyline-like spline from `START` out to `PICK`, back to (0, 20) and on to `END`. The two
/// legs that meet at `PICK` take a five-thousandth of the parameter range; the last leg takes
/// the rest and passes 10 units from `PICK`, halfway along the range.
fn folded(s: &mut Session) -> Handle {
    let sp = Spline {
        degree: 1,
        knots: vec![0.0, 0.0, 0.0001, 0.0002, 1.0, 1.0],
        control: vec![START, PICK, Vec2::new(0.0, 20.0), END],
        ..Spline::default()
    };
    s.add_entity(EntityKind::Spline(sp)).unwrap()
}

fn handle(v: &Value) -> Handle {
    Handle::parse_hex(v["handles"][0].as_str().unwrap()).unwrap()
}

/// The last leg is cut at a quarter of the range, and the pick is on the legs before the cut:
/// that side goes, and what is left starts at the cut and no longer comes near the pick.
#[test]
fn trim_removes_the_side_picked_on_a_knot_span_that_is_short_in_parameter() {
    let mut s = Session::new();
    let h = folded(&mut s);
    let edge = handle(&s.execute("line", &json!({ "points": [[50, 17], [50, 25]] })).unwrap());
    s.execute("trim", &json!({ "handle": h.hex(), "pick": [PICK.x, PICK.y], "edges": [edge.hex()] })).unwrap();
    let left: Vec<Spline> = s
        .doc()
        .unwrap()
        .model
        .iter()
        .filter_map(|e| match &e.kind {
            EntityKind::Spline(sp) => Some(sp.clone()),
            _ => None,
        })
        .collect();
    let [piece] = left.as_slice() else { panic!("expected one spline, got {}", left.len()) };
    let (lo, hi) = piece.domain();
    assert!(piece.eval(hi).near(END, 1e-6), "what is left ends at {:?}", piece.eval(hi));
    assert!(piece.eval(lo).near(Vec2::new(50.0, 20.0), 1e-3), "what is left starts at {:?}", piece.eval(lo));
    assert!(piece.control.iter().all(|c| c.dist(PICK) > 5.0), "the side that was picked is still there: {:?}", piece.control);
}

/// The pick is near the start of the parameter range, so MEASURE counts from the start: its
/// first mark is nearer the start of the curve than its end.
#[test]
fn measure_counts_from_the_end_a_pick_on_a_short_knot_span_is_nearer_to() {
    let mut s = Session::new();
    let h = folded(&mut s);
    let r = s.execute("measure", &json!({ "handle": h.hex(), "length": 40, "from": [PICK.x, PICK.y] })).unwrap();
    let first = handle(&r);
    let Some(EntityKind::Point(mark)) = s.doc().unwrap().entity(first).map(|e| e.kind.clone()) else { panic!("no first mark: {r}") };
    let mark = mark.p.xy();
    assert!(mark.dist(START) < mark.dist(END), "the first mark is at {mark:?}");
}
