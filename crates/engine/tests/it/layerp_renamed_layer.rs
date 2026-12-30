//! LAYERP and LAYUNISO bring back the layers' settings, not the layer table: a layer renamed since
//! keeps its new name, so its objects and the saved layer states still find it (#4632).

use cadcraft_engine::Session;
use serde_json::json;

/// Layer A with a line on it, a second layer B, and the layer state "S" with A on.
fn drawing() -> (Session, String) {
    let mut s = Session::new();
    s.execute("layer.new", &json!({ "name": "B" })).unwrap();
    s.execute("layer.new", &json!({ "name": "A", "current": true })).unwrap();
    s.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).unwrap();
    s.execute("layer.current", &json!({ "name": "B" })).unwrap();
    s.execute("layerstate.save", &json!({ "name": "S" })).unwrap();
    let line = s.doc().unwrap().model.iter().next().unwrap().handle.hex();
    (s, line)
}

fn is_on(s: &Session, name: &str) -> Option<bool> {
    s.doc().unwrap().layer(name).map(|l| l.on)
}

fn rename(s: &mut Session, from: &str, to: &str) {
    s.execute("layer.set", &json!({ "name": from, "newName": to })).unwrap();
}

#[test]
fn a_renamed_layer_keeps_its_name_and_its_saved_state() {
    // LAYOFF turns A off and LAYERP turns it on again; LAYISO of B turns A off and LAYUNISO on.
    for (off, back) in [("layoff", "layerp"), ("layiso", "layuniso"), ("layiso", "layerp")] {
        let (mut s, line) = drawing();
        if off == "layiso" {
            s.execute("point", &json!({ "at": [5, 5] })).unwrap();
            let point = s.doc().unwrap().model.iter().last().unwrap().handle.hex();
            s.execute(off, &json!({ "handles": [point] })).unwrap();
        } else {
            s.execute(off, &json!({ "handles": [line] })).unwrap();
        }
        assert_eq!(is_on(&s, "A"), Some(false), "{off}");
        rename(&mut s, "A", "A2");
        s.execute(back, &json!({})).unwrap();
        assert_eq!((is_on(&s, "A2"), is_on(&s, "A")), (Some(true), None), "{off}, {back}");
        let d = s.doc().unwrap();
        let on = &d.model.iter().next().unwrap().common.layer;
        assert!(d.layer(on).is_some(), "{back}: the line's layer {on} is in the table");
        // The saved state finds the layer.
        s.execute("layer.set", &json!({ "name": "A2", "on": false })).unwrap();
        s.execute("layerstate.restore", &json!({ "name": "S" })).unwrap();
        assert_eq!(is_on(&s, "A2"), Some(true), "{off}, {back}: the state sets the renamed layer");
    }
}

#[test]
fn a_layer_added_since_stays_and_a_deleted_one_does_not_come_back() {
    let (mut s, line) = drawing();
    s.execute("layer.new", &json!({ "name": "GONE" })).unwrap();
    s.execute("layoff", &json!({ "handles": [line] })).unwrap();
    s.execute("layer.delete", &json!({ "name": "GONE" })).unwrap();
    s.execute("layer.new", &json!({ "name": "NEW", "current": true })).unwrap();
    s.execute("point", &json!({ "at": [5, 5] })).unwrap();
    s.execute("layerp", &json!({})).unwrap();
    assert_eq!(is_on(&s, "A"), Some(true));
    assert_eq!(is_on(&s, "NEW"), Some(true), "its point and the current layer need it");
    assert_eq!(is_on(&s, "GONE"), None);
}

#[test]
fn a_new_layer_with_the_old_name_is_left_as_it_is() {
    let (mut s, line) = drawing();
    s.execute("layoff", &json!({ "handles": [line] })).unwrap();
    rename(&mut s, "A", "A2");
    // Off from the start: turning it off afterwards would be the change LAYERP undoes.
    s.execute("layer.new", &json!({ "name": "A", "on": false })).unwrap();
    s.execute("layerp", &json!({})).unwrap();
    assert_eq!((is_on(&s, "A2"), is_on(&s, "A")), (Some(true), Some(false)));
}
