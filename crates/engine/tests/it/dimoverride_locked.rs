//! DIMOVERRIDE leaves a dimension on a locked layer as it is and says how many it left, as
//! `properties.set` and -ATTEDIT do.
use cadcraft_engine::Session;
use cadcraft_engine::doc::{Dimension, EntityKind, Handle};
use serde_json::json;

fn dim(s: &Session, h: &str) -> Dimension {
    match &s.doc().unwrap().entity(Handle::parse_hex(h).unwrap()).unwrap().kind {
        EntityKind::Dimension(d) => d.clone(),
        other => panic!("not a dimension: {other:?}"),
    }
}

fn last(s: &Session) -> String {
    s.doc().unwrap().model.last().unwrap().handle.hex()
}

#[test]
fn dimoverride_leaves_a_dimension_on_a_locked_layer_as_it_is() {
    for params in [json!({ "DIMDEC": 1 }), json!({ "text": "about 10" }), json!({ "text": "ten", "DIMDEC": 1 }), json!({ "clear": true })] {
        let mut s = Session::new();
        let mut dims = Vec::new();
        for y in [0, 20] {
            s.execute("dimlinear", &json!({ "p1": [0, y], "p2": [10, y], "at": [5, y + 3] })).unwrap();
            dims.push(last(&s));
        }
        s.execute("line", &json!({ "points": [[0, 40], [10, 40]] })).unwrap();
        let line = last(&s);
        // Both dimensions carry an override, so `clear` has something to take away.
        s.execute("dimoverride", &json!({ "handles": dims, "DIMTXT": 0.4 })).unwrap();
        s.execute("properties.set", &json!({ "handles": [dims[1], line], "layer": "HELD" })).unwrap();
        s.execute("layer.set", &json!({ "name": "HELD", "locked": true })).unwrap();
        let before = [dim(&s, &dims[0]), dim(&s, &dims[1])];

        let mut p = params.clone();
        p["handles"] = json!([dims[0], dims[1], line]);
        let r = s.execute("dimoverride", &p).unwrap();
        assert_eq!(r["changed"], 1, "{params}: {r}");
        // The line is on the locked layer too, but DIMOVERRIDE would not have changed it.
        assert_eq!(r["locked"], 1, "{params}: {r}");
        assert!(r["message"].as_str().is_some_and(|m| m.contains("locked layer")), "{params}: {r}");
        assert_ne!(dim(&s, &dims[0]), before[0], "{params}: the free dimension");
        assert_eq!(dim(&s, &dims[1]), before[1], "{params}: the dimension on the locked layer");

        // With nothing it may change, it changes nothing and says so.
        p["handles"] = json!([dims[1]]);
        let r = s.execute("dimoverride", &p).unwrap();
        assert_eq!((&r["changed"], &r["locked"]), (&json!(0), &json!(1)), "{params}: {r}");
        assert_eq!(dim(&s, &dims[1]), before[1], "{params}");

        // Unlocked, it takes the change.
        s.execute("layer.set", &json!({ "name": "HELD", "locked": false })).unwrap();
        let r = s.execute("dimoverride", &p).unwrap();
        assert_eq!(r["changed"], 1, "{params}: {r}");
        assert_ne!(dim(&s, &dims[1]), before[1], "{params}");
    }
}
