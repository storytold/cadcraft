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
        // It makes no undo step either: one would drop what can be redone.
        s.execute("circle", &json!({ "center": [50, 50], "radius": 1 })).unwrap();
        s.undo().unwrap();
        let steps = |s: &Session| (s.state().unwrap().undo.len(), s.state().unwrap().redo.len());
        let history = steps(&s);
        assert!(history.1 > 0, "the undone circle can be redone");
        for only in [json!([dims[1]]), json!([dims[1], line])] {
            p["handles"] = only;
            let r = s.execute("dimoverride", &p).unwrap();
            assert_eq!((&r["changed"], &r["locked"]), (&json!(0), &json!(1)), "{params}: {r}");
            assert_eq!(dim(&s, &dims[1]), before[1], "{params}");
            assert_eq!(steps(&s), history, "{params}: undo and redo steps after changing nothing");
        }
        p["handles"] = json!([dims[1]]);

        // Unlocked, it takes the change.
        s.execute("layer.set", &json!({ "name": "HELD", "locked": false })).unwrap();
        let r = s.execute("dimoverride", &p).unwrap();
        assert_eq!(r["changed"], 1, "{params}: {r}");
        assert_ne!(dim(&s, &dims[1]), before[1], "{params}");
    }
}

/// Leaving locked dimensions out must not make DIMOVERRIDE pass over a handle that names no
/// object: with variables that is an error, and nothing changes.
#[test]
fn dimoverride_variables_refuse_a_handle_that_names_no_object() {
    for params in [json!({ "DIMDEC": 1 }), json!({ "text": "ten", "DIMDEC": 1 }), json!({ "clear": true })] {
        let mut s = Session::new();
        s.execute("dimlinear", &json!({ "p1": [0, 0], "p2": [10, 0], "at": [5, 3] })).unwrap();
        let d = last(&s);
        s.execute("dimoverride", &json!({ "handles": [d], "DIMTXT": 0.4 })).unwrap();
        let before = dim(&s, &d);
        let mut p = params.clone();
        p["handles"] = json!([d, "FFFFFF"]);
        assert!(s.execute("dimoverride", &p).is_err(), "{params}");
        assert_eq!(dim(&s, &d), before, "{params}");
    }
}
