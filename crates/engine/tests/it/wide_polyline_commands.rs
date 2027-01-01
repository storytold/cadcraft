//! A wide polyline is picked on the edges of its band (#1176), and the commands that trace or cut
//! along it still follow its centre line: OFFSET Through, HATCH and TRIM.

use cadcraft_engine::Session;
use cadcraft_engine::doc::{Common, Entity, EntityKind, Handle, LwPolyline};
use cadcraft_engine::geom::{Bounds2, PolyVertex, Vec2};
use serde_json::json;

fn wide_polyline(s: &mut Session, points: &[[f64; 2]], closed: bool, width: f64) -> Handle {
    let vertices = points.iter().map(|p| PolyVertex::new(Vec2::new(p[0], p[1]))).collect();
    let kind = EntityKind::LwPolyline(LwPolyline { vertices, closed, const_width: width, elevation: 0.0, plinegen: false });
    let space = s.space();
    let d = s.doc_mut().unwrap();
    let handle = d.new_handle();
    d.space_mut(&space).unwrap().push(Entity { handle, common: Common::default(), kind });
    handle
}

/// The vertices of every lightweight polyline in model space but `except`.
fn polylines(s: &Session, except: Option<Handle>) -> Vec<Vec<Vec2>> {
    let model = &s.doc().unwrap().model;
    model
        .iter()
        .filter(|e| Some(e.handle) != except)
        .filter_map(|e| match &e.kind {
            EntityKind::LwPolyline(p) => Some(p.vertices.iter().map(|v| v.p).collect()),
            _ => None,
        })
        .collect()
}

#[test]
fn offset_through_a_point_passes_through_it() {
    let mut s = Session::new();
    let source = wide_polyline(&mut s, &[[0.0, 0.0], [100.0, 0.0]], false, 10.0);
    for input in ["OFFSET", "T", "50,0", "50,20", ""] {
        s.cmdline(input).unwrap();
    }
    let made = polylines(&s, Some(source));
    assert_eq!(made.len(), 1, "{made:?}");
    assert!(made[0].iter().all(|p| (p.y - 20.0).abs() < 1e-6), "the copy misses the through point: {made:?}");
}

#[test]
fn hatch_inside_a_wide_polyline_fills_to_its_centre_line() {
    let mut s = Session::new();
    wide_polyline(&mut s, &[[0.0, 0.0], [100.0, 0.0], [100.0, 60.0], [0.0, 60.0]], true, 4.0);
    let r = s.execute("hatch", &json!({ "points": [[50, 30]] })).unwrap();
    let h = r["handle"].as_str().and_then(Handle::parse_hex).unwrap();
    let EntityKind::Hatch(hatch) = &s.doc().unwrap().entity(h).unwrap().kind else { panic!("not a hatch") };
    let filled = Bounds2::from_points(hatch.loops.iter().flat_map(|l| l.vertices.iter().map(|v| v.p)));
    assert!(filled.min.near(Vec2::new(0.0, 0.0), 1e-6) && filled.max.near(Vec2::new(100.0, 60.0), 1e-6), "{filled:?}");
    assert!(hatch.associative);
}

#[test]
fn quick_trim_of_a_wide_polyline_leaves_the_other_leg() {
    let mut s = Session::new();
    wide_polyline(&mut s, &[[0.0, 0.0], [50.0, 0.0], [50.0, 50.0]], false, 10.0);
    // The fence crosses the bottom leg, and runs along inside the band of the other one.
    s.execute("trim", &json!({ "mode": "quick", "fence": [[47, -10], [47, 30]] })).unwrap();
    let left = polylines(&s, None);
    assert!(left.iter().flatten().any(|p| p.near(Vec2::new(50.0, 50.0), 1e-6)), "the whole polyline is gone: {left:?}");
}
