//! OFFSET of a polyline or a spline goes to the side of the picked point, judged where the curve
//! is nearest the pick. The side was judged at the middle of the nearest polyline segment, or at
//! the middle of the whole spline, so an arc sweeping more than 180 degrees, a curving spline or
//! a sharp corner could send the copy to the other side.

use cadcraft_engine::Session;
use cadcraft_engine::doc::{EntityKind, Handle};
use cadcraft_engine::geom::{Spline, Vec2};
use serde_json::{Value, json};

fn handle(r: &Value) -> Handle {
    r["handle"].as_str().or_else(|| r["handles"][0].as_str()).and_then(Handle::parse_hex).unwrap()
}

/// Offset entity `h` by 0.5 towards `side`; the copy's vertices.
fn offset_poly(s: &mut Session, h: Handle, side: Vec2) -> Vec<Vec2> {
    let r = s.execute("offset", &json!({"handle": h.hex(), "distance": 0.5, "side": [side.x, side.y]})).unwrap();
    let d = s.doc().unwrap();
    let EntityKind::LwPolyline(o) = &d.entity(handle(&r)).unwrap().kind else { panic!("not a polyline") };
    o.vertices.iter().map(|v| v.p).collect()
}

fn offset_spline(s: &mut Session, h: Handle, side: Vec2) -> Spline {
    let r = s.execute("offset", &json!({"handle": h.hex(), "distance": 0.5, "side": [side.x, side.y]})).unwrap();
    let d = s.doc().unwrap();
    let EntityKind::Spline(o) = &d.entity(handle(&r)).unwrap().kind else { panic!("not a spline") };
    o.clone()
}

/// (0,0) to (10,0) with bulge `bulge` (±2): an arc of radius 6.25 sweeping about 254 degrees.
/// Picks 1 unit outside and inside the arc near its start; the copy's radius follows the pick.
fn big_arc_follows_pick(bulge: f64, center: Vec2, angle_deg: f64) {
    let radius = 6.25;
    for (dr, want) in [(1.0, radius + 0.5), (-1.0, radius - 0.5)] {
        let mut s = Session::new();
        let p = handle(&s.execute("pline", &json!({"vertices": [{"p": [0, 0], "bulge": bulge}, [10, 0]]})).unwrap());
        let side = center + Vec2::from_angle(angle_deg.to_radians()) * (radius + dr);
        let o = offset_poly(&mut s, p, side);
        let got = o[0].dist(center);
        assert!((got - want).abs() < 1e-6, "bulge {bulge}, pick {dr:+} from the arc: copy radius {got}, expected {want}");
    }
}

#[test]
fn offset_of_a_polyline_arc_goes_to_the_picked_side() {
    // Counter-clockwise, centre below the chord.
    big_arc_follows_pick(2.0, Vec2::new(5.0, -3.75), 160.0);
}

#[test]
fn offset_of_a_clockwise_polyline_arc_goes_to_the_picked_side() {
    // The mirror image: clockwise, centre above the chord.
    big_arc_follows_pick(-2.0, Vec2::new(5.0, 3.75), 200.0);
}

/// A sharp corner at (10,0) turning left. A pick beyond the tip is equally near both segments
/// (their nearest point is the corner); it is outside the corner, so on the right.
#[test]
fn offset_picked_beyond_a_sharp_corner_goes_outside() {
    for side in [Vec2::new(12.0, 0.5), Vec2::new(10.3, -2.0), Vec2::new(11.0, 1.5)] {
        let mut s = Session::new();
        let p = handle(&s.execute("pline", &json!({"vertices": [[0, 0], [10, 0], [0, 10]]})).unwrap());
        let o = offset_poly(&mut s, p, side);
        assert!((o[0].y + 0.5).abs() < 1e-9, "pick {side:?}: copy starts at {:?}, inside the corner", o[0]);
    }
}

/// A closed counter-clockwise triangle whose sharp corner is its first vertex, so the two equally
/// near segments are the closing segment and the first one.
#[test]
fn offset_of_a_closed_polyline_picked_beyond_its_first_corner_goes_outside() {
    for (side, outside) in [(Vec2::new(10.3, -2.0), true), (Vec2::new(12.0, 0.5), true), (Vec2::new(3.0, 3.0), false)] {
        let mut s = Session::new();
        let p = handle(&s.execute("pline", &json!({"vertices": [[10, 0], [0, 10], [0, 0]], "closed": true})).unwrap());
        let o = offset_poly(&mut s, p, side);
        let max_x = o.iter().fold(f64::MIN, |m, v| m.max(v.x));
        let moved = if outside { max_x > 10.0 } else { max_x < 10.0 };
        assert!(moved, "pick {side:?}: copy reaches x = {max_x}");
    }
}

/// A U-shaped spline picked beside its left arm, outside and inside the U.
#[test]
fn offset_of_a_spline_goes_to_the_picked_side() {
    for (side, outside) in [(Vec2::new(-1.0, 8.0), true), (Vec2::new(1.0, 8.0), false)] {
        let mut s = Session::new();
        let sp = handle(&s.execute("spline", &json!({"fit": [[0, 10], [0, 0], [10, 0], [10, 10]]})).unwrap());
        let o = offset_spline(&mut s, sp, side);
        let start = o.fit.first().copied().unwrap_or(o.control[0]);
        let moved = if outside { start.x < 0.0 } else { start.x > 0.0 };
        assert!(moved, "pick {side:?}: copy starts at {start:?}");
    }
}

/// A closed spline picked near its start point, outside and inside.
#[test]
fn offset_of_a_closed_spline_goes_to_the_picked_side() {
    for (side, outside) in [(Vec2::new(-1.0, -1.0), true), (Vec2::new(1.0, 1.0), false)] {
        let mut s = Session::new();
        s.cmdline("spline 0,0 10,0 10,10 0,10 c").unwrap();
        let sp = s.doc().unwrap().model.iter().last().unwrap().handle;
        let src = match &s.doc().unwrap().entity(sp).unwrap().kind {
            EntityKind::Spline(x) => x.bounds(),
            _ => panic!("not a spline"),
        };
        let o = offset_spline(&mut s, sp, side);
        let grow = src.min.x - o.bounds().min.x;
        let want = if outside { 0.5 } else { -0.5 };
        assert!((grow - want).abs() < 0.1, "pick {side:?}: the copy's left edge moved by {grow}, expected {want}");
    }
}

/// A line whose end an arc leaves straight back, below it: the two directions cancel at (10,0), so
/// the side is the one the pick is on of the narrow gap between them.
#[test]
fn offset_picked_beyond_a_vertex_the_path_turns_back_at_goes_to_the_picked_side() {
    // Above the line and beyond the tip, all outside the gap.
    for side in [Vec2::new(11.0, 1.0), Vec2::new(10.0, 1.0), Vec2::new(11.0, -1.0)] {
        let mut s = Session::new();
        let p = handle(&s.execute("pline", &json!({"vertices": [[0, 0], {"p": [10, 0], "bulge": 1}, [10, -6]]})).unwrap());
        let o = offset_poly(&mut s, p, side);
        assert!((o[0].y - 0.5).abs() < 1e-9, "pick {side:?}: copy starts at {:?}, in the gap", o[0]);
    }
}

/// A path that comes back over itself has no gap: the nearest segment's own direction counts.
#[test]
fn offset_picked_above_a_folded_line_goes_above() {
    let mut s = Session::new();
    let p = handle(&s.execute("pline", &json!({"vertices": [[0, 0], [10, 0], [4, 0]]})).unwrap());
    let o = offset_poly(&mut s, p, Vec2::new(11.0, 1.0));
    assert!((o[0].y - 0.5).abs() < 1e-9, "copy starts at {:?}", o[0]);
}

/// The closed triangle drawn as an open polyline that ends where it starts.
#[test]
fn offset_of_an_open_polyline_whose_ends_meet_goes_to_the_picked_side() {
    for (side, outside) in [(Vec2::new(10.3, -2.0), true), (Vec2::new(12.0, 0.5), true), (Vec2::new(3.0, 3.0), false)] {
        let mut s = Session::new();
        let p = handle(&s.execute("pline", &json!({"vertices": [[10, 0], [0, 10], [0, 0], [10, 0]]})).unwrap());
        let o = offset_poly(&mut s, p, side);
        // The side along x = 0, moved out or in.
        let min_x = o.iter().fold(f64::MAX, |m, v| m.min(v.x));
        let moved = if outside { min_x < 0.0 } else { min_x > 0.0 };
        assert!(moved, "pick {side:?}: copy reaches x = {min_x}");
    }
}
