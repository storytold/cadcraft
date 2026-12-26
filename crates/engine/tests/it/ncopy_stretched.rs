//! NCOPY from a block reference whose X and Y scales differ copies circles and arcs as the reference
//! draws them, not as circles of the mean scale.

use cadcraft_engine::Session;
use cadcraft_engine::doc::{EntityKind, Space};
use cadcraft_geom::Bounds2;
use serde_json::{Value, json};

/// What the drawing shows. The bounds of a turned, stretched reference itself are only an outer box.
fn shown(s: &Session) -> Bounds2 {
    let list = cadcraft_render::build(s.doc().unwrap(), &Space::Model, &cadcraft_render::Options::default());
    Bounds2::from_points(list.prims.iter().flat_map(|p| list.points(p)).copied())
}

/// A block of one object, in a block turned by 30 degrees, inserted at 2 x 0.5.
fn reference(command: &str, params: &Value) -> Session {
    let mut s = Session::new();
    s.execute(command, params).unwrap();
    for (name, insert) in [("A", json!({"name": "A", "at": [3, 1], "rotation": 30})), ("B", json!({"name": "B", "at": [40, 0], "scale": [2, 0.5]}))] {
        let h = s.doc().unwrap().model.iter().last().unwrap().handle.hex();
        s.execute("block", &json!({"name": name, "base": [0, 0], "handles": [h], "keep": "delete"})).unwrap();
        s.execute("insert", &insert).unwrap();
    }
    s
}

#[test]
fn copies_from_a_stretched_reference_cover_what_it_draws() {
    let slot = json!({"vertices": [[0, 0], {"p": [10, 0], "bulge": 1}, [10, 4], {"p": [0, 4], "bulge": 1}], "closed": true});
    for (command, params) in [
        ("circle", json!({"center": [1, 2], "radius": 5})),
        ("arc", json!({"center": [1, 2], "radius": 5, "start": 20, "end": 250})),
        ("pline", slot),
    ] {
        for pick in [false, true] {
            let mut s = reference(command, &params);
            let h = s.doc().unwrap().model.iter().last().unwrap().handle.hex();
            let drawn = shown(&s);
            let mut p = json!({"handle": h});
            if pick {
                p["pick"] = json!([drawn.max.x, drawn.center().y]);
            }
            s.execute("ncopy", &p).unwrap();
            s.execute("erase", &json!({"handles": [h]})).unwrap();
            let copied = shown(&s);
            assert!(drawn.min.near(copied.min, 0.05) && drawn.max.near(copied.max, 0.05), "{command}, pick {pick}: {copied:?} is not {drawn:?}");
            assert!(!s.doc().unwrap().model.iter().any(|e| matches!(e.kind, EntityKind::Circle(_) | EntityKind::Arc(_))), "{command}");
        }
    }
}
