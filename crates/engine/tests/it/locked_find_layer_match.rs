//! Find and Replace, LAYMCH and LAYCUR leave objects on locked layers, and those outside the working
//! set of a reference edited in place, as they are and say so (#4642), as `properties.set` does.

use cadcraft_engine::doc::{EntityKind, Handle};
use cadcraft_engine::{Input, Session};
use serde_json::{Value, json};

/// A TEXT "old free" on layer 0, and a TEXT "old old" and a line on the locked layer HELD.
fn drawing() -> (Session, Handle, Handle, Handle) {
    let mut s = Session::new();
    s.execute("text", &json!({ "at": [0, 0], "text": "old free", "height": 1 })).unwrap();
    s.execute("layer.new", &json!({ "name": "HELD", "current": true })).unwrap();
    s.execute("text", &json!({ "at": [0, 5], "text": "old old", "height": 1 })).unwrap();
    s.execute("line", &json!({ "points": [[0, 10], [10, 10]] })).unwrap();
    s.execute("layer.current", &json!({ "name": "0" })).unwrap();
    s.execute("layer.set", &json!({ "name": "HELD", "locked": true })).unwrap();
    s.set_selection(Vec::new());
    let hs: Vec<Handle> = s.doc().unwrap().model.iter().map(|e| e.handle).collect();
    (s, hs[0], hs[1], hs[2])
}

fn text(s: &Session, h: Handle) -> String {
    match &s.doc().unwrap().entity(h).unwrap().kind {
        EntityKind::Text(t) => t.value.clone(),
        k => panic!("not a text: {k:?}"),
    }
}

fn layer(s: &Session, h: Handle) -> String {
    s.doc().unwrap().entity(h).unwrap().common.layer.clone()
}

fn message(r: &Value) -> String {
    r["message"].as_str().unwrap_or_default().to_string()
}

#[test]
fn replacing_leaves_text_on_a_locked_layer_and_counts_what_it_changed() {
    let (mut s, free, held, _) = drawing();
    let r = s.execute("find", &json!({ "find": "old" })).unwrap();
    assert_eq!(r["total"], 3, "finding lists the text on the locked layer too: {r}");
    let r = s.execute("find", &json!({ "find": "old", "replace": "new" })).unwrap();
    assert_eq!((text(&s, free).as_str(), text(&s, held).as_str()), ("new free", "old old"));
    assert_eq!((r["total"].as_u64(), r["matches"].as_array().map(Vec::len)), (Some(1), Some(1)), "{r}");
    assert!(message(&r).contains("1 object was on a locked layer."), "{r}");
    let undo = s.state().unwrap().undo.len();
    let r = s.execute("find", &json!({ "find": "old", "replace": "new" })).unwrap();
    assert_eq!(r["total"], 0, "{r}");
    assert_eq!(s.state().unwrap().undo.len(), undo, "nothing to undo");
    assert!(message(&r).contains("Nothing was changed."), "{r}");
}

#[test]
fn laymch_and_laycur_leave_objects_on_a_locked_layer() {
    for (id, extra, to) in [("laymch", json!("OTHER"), "OTHER"), ("laycur", Value::Null, "TOP")] {
        let (mut s, free, _, line) = drawing();
        s.execute("layer.new", &json!({ "name": "TOP", "current": true })).unwrap();
        let undo = s.state().unwrap().undo.len();
        let r = s.execute(id, &json!({ "handles": [line.hex()], "layer": extra })).unwrap();
        assert_eq!((r["changed"].as_u64(), layer(&s, line).as_str()), (Some(0), "HELD"), "{id}: {r}");
        assert!(message(&r).contains("Nothing was changed."), "{id}: {r}");
        assert!(s.doc().unwrap().layer("OTHER").is_none(), "{id}: nothing moved, so no layer is added");
        assert_eq!(s.state().unwrap().undo.len(), undo, "{id}: nothing to undo");
        let r = s.execute(id, &json!({ "handles": [free.hex(), line.hex()], "layer": extra })).unwrap();
        assert_eq!((layer(&s, free).as_str(), layer(&s, line).as_str()), (to, "HELD"), "{id}: {r}");
        assert_eq!(r["changed"], 1, "{id}: {r}");
        assert!(message(&r).contains("1 object was on a locked layer."), "{id}: {r}");
    }
}

#[test]
fn the_prompts_say_what_was_left() {
    let (mut s, free, held, line) = drawing();
    s.execute("layer.new", &json!({ "name": "TOP", "current": true })).unwrap();
    s.start("laycur").unwrap();
    s.input(Input::Pick(vec![line])).unwrap();
    s.input(Input::Enter).unwrap();
    assert_eq!(layer(&s, line), "HELD");
    assert!(s.log.iter().any(|l| l.contains("on a locked layer")), "{:?}", s.log);
    s.log.clear();
    s.start("laymch").unwrap();
    s.input(Input::Pick(vec![free, held])).unwrap();
    s.input(Input::Enter).unwrap();
    s.cmdline("n").unwrap();
    s.cmdline("TOP").unwrap();
    assert_eq!((layer(&s, free).as_str(), layer(&s, held).as_str()), ("TOP", "HELD"));
    for part in ["1 object(s) moved", "on a locked layer"] {
        assert!(s.log.iter().any(|l| l.contains(part)), "{part}: {:?}", s.log);
    }
}

#[test]
fn a_reference_edited_in_place_holds_what_is_outside_it() {
    let mut s = Session::new();
    s.execute("text", &json!({ "at": [0, 0], "text": "old inside", "height": 1 })).unwrap();
    let h = s.doc().unwrap().model.iter().next().unwrap().handle;
    s.execute("block", &json!({ "name": "B", "base": [0, 0], "handles": [h.hex()] })).unwrap();
    s.execute("insert", &json!({ "name": "B", "at": [50, 0] })).unwrap();
    let insert = s.doc().unwrap().model.iter().last().unwrap().handle;
    s.execute("text", &json!({ "at": [0, 20], "text": "old outside", "height": 1 })).unwrap();
    let outside = s.doc().unwrap().model.iter().last().unwrap().handle;
    s.execute("refedit", &json!({ "handle": insert.hex() })).unwrap();
    let r = s.execute("find", &json!({ "find": "old", "replace": "new" })).unwrap();
    assert_eq!(text(&s, outside), "old outside", "{r}");
    assert_eq!(r["total"], 1, "the text in the working set is replaced: {r}");
    let r = s.execute("laymch", &json!({ "handles": [outside.hex()], "layer": "OTHER" })).unwrap();
    assert_eq!(layer(&s, outside), "0", "{r}");
}
