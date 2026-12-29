//! A dimension edit that changes no dimension leaves the undo history as it was.
use cadcraft_engine::Session;
use serde_json::json;

fn last(s: &Session) -> String {
    s.doc().unwrap().model.last().unwrap().handle.hex()
}

/// DIMEDIT Oblique on a radius dimension, DIMBREAK Remove with no break and DIMINSPECT Remove
/// with no inspection change nothing, so U after one of them takes back the command before it,
/// not an empty step. The same edit on a dimension that takes it is still one step.
#[test]
fn a_dimension_edit_that_changes_nothing_makes_no_undo_step() {
    let mut s = Session::new();
    s.execute("circle", &json!({ "center": [0, 0], "radius": 5 })).unwrap();
    let circle = last(&s);
    s.execute("dimradius", &json!({ "handle": circle, "at": [5, 0] })).unwrap();
    let radius = last(&s);
    s.execute("dimlinear", &json!({ "p1": [0, 20], "p2": [10, 20], "at": [5, 23] })).unwrap();
    let linear = last(&s);
    let steps = |s: &Session| s.state().unwrap().undo.len();
    let cases = [
        ("dimedit", json!({ "handles": [radius], "mode": "oblique", "angle": 30 })),
        ("dimbreak", json!({ "handles": [linear], "mode": "remove" })),
        ("diminspect", json!({ "handles": [linear], "remove": true })),
    ];
    for (cmd, p) in cases {
        let before = steps(&s);
        let r = s.execute(cmd, &p).unwrap();
        assert_eq!(r["changed"], 0, "{cmd}: {r}");
        assert_eq!(steps(&s), before, "{cmd} changed nothing");
    }
    let before = steps(&s);
    let r = s.execute("dimedit", &json!({ "handles": [linear], "mode": "oblique", "angle": 30 })).unwrap();
    assert_eq!(r["changed"], 1, "{r}");
    assert_eq!(steps(&s), before + 1);
}
