//! `properties.set` on a 3D polyline (#4005): one vertex at a time.

use cadcraft_engine::Session;
use cadcraft_engine::doc::{EntityKind, Polyline3d};
use cadcraft_engine::geom::Vec3;
use serde_json::{Value, json};

fn poly(s: &Session) -> Polyline3d {
    s.doc().unwrap().model.iter().find_map(|e| if let EntityKind::Polyline3d(p) = &e.kind { Some(p.clone()) } else { None }).unwrap()
}

/// A coordinate the palette would show rounded.
const FINE: f64 = 1.000_000_123_456;

fn session() -> (Session, String) {
    let mut s = Session::new();
    let points = vec![Vec3::new(0.0, 0.0, 0.0), Vec3::new(FINE, FINE, FINE), Vec3::new(5.0, 5.0, 5.0)];
    let h = s.add_entity(EntityKind::Polyline3d(Polyline3d { points, closed: false })).unwrap();
    (s, h.hex())
}

fn set(s: &mut Session, handle: &str, mut p: Value) -> Value {
    p["handles"] = json!([handle]);
    s.execute("properties.set", &p).unwrap()
}

#[test]
fn a_coordinate_changes_alone() {
    let (mut s, h) = session();
    let before = poly(&s).points;
    let r = set(&mut s, &h, json!({ "vertex": 1, "vertexZ": 7.5 }));
    assert_eq!((r["changed"].as_u64(), r["ignored"].as_array().map(Vec::len)), (Some(1), Some(0)), "{r}");
    let after = poly(&s).points;
    assert_eq!(after[1], Vec3::new(FINE, FINE, 7.5), "x and y keep every digit");
    assert_eq!((after[0], after[2]), (before[0], before[2]));
    s.execute("undo", &json!({})).unwrap();
    assert_eq!(poly(&s).points, before);
}

#[test]
fn a_vertex_it_does_not_have_changes_nothing() {
    let (mut s, h) = session();
    let before = poly(&s).points;
    for p in [
        json!({ "vertex": 3, "vertexX": 9 }),
        json!({ "vertex": -1, "vertexX": 9 }),
        json!({ "vertexX": 9 }),
        json!({ "vertex": 1, "vertexX": "nine" }),
        json!({ "vertex": 1 }),
    ] {
        let r = set(&mut s, &h, p.clone());
        assert_eq!(r["changed"], 0, "{p}: {r}");
        assert_eq!(r["ignored"].as_array().map(Vec::len), p.as_object().map(|o| o.len()), "{p}: {r}");
        assert_eq!(poly(&s).points, before, "{p}");
    }
}
