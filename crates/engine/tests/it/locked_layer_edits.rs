//! Annotation scale, block, array and hatch commands leave objects on locked layers as they are
//! (#5615).

use crate::temp_dir::TempDir;
use cadcraft_engine::Session;
use cadcraft_engine::doc::{Entity, Handle};
use serde_json::{Value, json};

fn handle(v: &Value) -> Handle {
    let v = if v["handle"].is_string() { &v["handle"] } else { &v["handles"][0] };
    Handle::parse_hex(v.as_str().unwrap()).unwrap()
}

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"))
}

fn refused(s: &mut Session, id: &str, p: Value) {
    let e = s.execute(id, &p).map(|r| r.to_string()).expect_err(id).to_string();
    assert!(e.contains("locked layer"), "{id}: {e}");
}

fn entity(s: &Session, h: Handle) -> Entity {
    (**s.doc().unwrap().entity(h).unwrap()).clone()
}

fn lock(s: &mut Session, h: Handle) {
    run(s, "layer.new", json!({"name": "KEEP"}));
    run(s, "properties.set", json!({"handles": [h.hex()], "layer": "KEEP"}));
    run(s, "layer.set", json!({"name": "KEEP", "locked": true}));
}

#[test]
fn object_scale_commands_leave_locked_objects() {
    let mut s = Session::new();
    run(&mut s, "style", json!({"name": "Notes", "annotative": true, "current": true}));
    let locked = handle(&run(&mut s, "text", json!({"at": [0, 0], "text": "a", "height": 1})));
    let free = handle(&run(&mut s, "text", json!({"at": [0, 5], "text": "b", "height": 1})));
    lock(&mut s, locked);
    run(&mut s, "setvar", json!({"name": "CANNOSCALE", "value": "1:4"}));
    let both = json!({"handles": [locked.hex(), free.hex()]});
    for id in ["aiobjectscaleadd", "aiobjectscaleremove"] {
        let (before, other) = (entity(&s, locked), entity(&s, free));
        let r = run(&mut s, id, both.clone());
        assert_eq!(entity(&s, locked), before, "{id}");
        assert_ne!(entity(&s, free), other, "{id}");
        assert_eq!(r["locked"], 1, "{id}: {r}");
    }
}

#[test]
fn annoupdate_leaves_locked_objects() {
    let mut s = Session::new();
    let locked = handle(&run(&mut s, "text", json!({"at": [0, 0], "text": "a", "height": 1})));
    let free = handle(&run(&mut s, "text", json!({"at": [0, 5], "text": "b", "height": 1})));
    // Annotative objects of a style that isn't.
    run(&mut s, "properties.set", json!({"handles": [locked.hex(), free.hex()], "annotative": true}));
    lock(&mut s, locked);
    let (before, other) = (entity(&s, locked), entity(&s, free));
    let r = run(&mut s, "annoupdate", json!({"handles": [locked.hex(), free.hex()]}));
    assert_eq!(entity(&s, locked), before);
    assert_ne!(entity(&s, free), other);
    assert_eq!(r["locked"], 1, "{r}");
}

/// Block B with attribute T, block C with the same tag, and two references of B, the first on a
/// locked layer.
fn references() -> (Session, Handle, Handle) {
    let mut s = Session::new();
    for name in ["B", "C"] {
        let a = handle(&run(&mut s, "attdef", json!({"tag": "T", "default": "d", "at": [0, 0], "height": 1})));
        run(&mut s, "block", json!({"name": name, "base": [0, 0], "handles": [a.hex()], "keep": "delete"}));
    }
    let locked = handle(&run(&mut s, "insert", json!({"name": "B", "at": [0, 0]})));
    let free = handle(&run(&mut s, "insert", json!({"name": "B", "at": [10, 0]})));
    lock(&mut s, locked);
    (s, locked, free)
}

#[test]
fn reference_updates_leave_locked_references() {
    for (id, p) in [("attsync", json!({"name": "B"})), ("blockreplace", json!({"block": "B", "with": "C"}))] {
        let (mut s, locked, free) = references();
        // A definition the references don't follow yet.
        run(&mut s, "battman", json!({"name": "B", "action": "edit", "tag": "T", "height": 2, "sync": false}));
        let (before, other) = (entity(&s, locked), entity(&s, free));
        let r = run(&mut s, id, p);
        assert_eq!(entity(&s, locked), before, "{id}");
        assert_ne!(entity(&s, free), other, "{id}");
        assert_eq!(r["locked"], 1, "{id}: {r}");
    }
}

#[test]
fn reference_updates_leave_locked_references_behind_the_block_editor() {
    let (mut s, locked, free) = references();
    run(&mut s, "battman", json!({"name": "B", "action": "edit", "tag": "T", "height": 2, "sync": false}));
    let (before, other) = (entity(&s, locked), entity(&s, free));
    // The drawing's model space waits behind the editor, its layers still locked.
    run(&mut s, "bedit", json!({"name": "C"}));
    refused(&mut s, "battman", json!({"name": "B", "action": "edit", "tag": "T", "newTag": "U"}));
    let r = run(&mut s, "attsync", json!({"name": "B"}));
    assert_eq!(r["locked"], 1, "{r}");
    run(&mut s, "bclose", json!({"save": true}));
    assert_eq!(entity(&s, locked), before);
    assert_ne!(entity(&s, free), other);
}

#[test]
fn battman_refuses_while_a_reference_is_locked() {
    let (mut s, locked, free) = references();
    let state = |s: &Session| (s.doc().unwrap().block("B").unwrap().clone(), entity(s, locked), entity(s, free));
    let before = state(&s);
    refused(&mut s, "battman", json!({"name": "B", "action": "edit", "tag": "T", "newTag": "U"}));
    assert_eq!(state(&s), before);
    run(&mut s, "battman", json!({"name": "B", "action": "edit", "tag": "T", "newTag": "U", "sync": false}));
    assert_eq!(entity(&s, locked), before.1);
    // The command line refuses too.
    let before = state(&s);
    s.script("BATTMAN\nB\nRemove\nU\n").unwrap();
    assert_eq!(state(&s), before);
}

#[test]
fn dash_wblock_refuses_locked_objects() {
    crate::refedit_xref::hooks();
    let mut s = Session::new();
    s.new_drawing(true);
    let locked = handle(&run(&mut s, "line", json!({"points": [[0, 0], [1, 0]]})));
    let free = handle(&run(&mut s, "line", json!({"points": [[0, 1], [1, 1]]})));
    lock(&mut s, locked);
    let dir = TempDir::new("wblock-locked");
    let path = dir.join("out.dxf");
    refused(&mut s, "-wblock", json!({"path": path.to_str().unwrap(), "handles": [locked.hex(), free.hex()]}));
    assert!(!path.exists());
    assert!(s.doc().unwrap().entity(locked).is_some() && s.doc().unwrap().entity(free).is_some());
}

#[test]
fn array_edits_refuse_a_locked_array() {
    let mut s = Session::new();
    let c = handle(&run(&mut s, "circle", json!({"center": [0, 0], "radius": 0.5})));
    let a = handle(&run(&mut s, "arrayrect", json!({"handles": [c.hex()], "rows": 1, "cols": 3, "colSpacing": 2})));
    run(&mut s, "arrayedit", json!({"handle": a.hex(), "source": {}}));
    lock(&mut s, a);
    let before = entity(&s, a);
    refused(&mut s, "arrayclose", json!({"save": true}));
    assert_eq!(entity(&s, a), before);
    run(&mut s, "arrayclose", json!({"save": false}));
    refused(&mut s, "arrayedit", json!({"handle": a.hex(), "cols": 5}));
    assert_eq!(entity(&s, a), before);
}

#[test]
fn hatchedit_leaves_locked_hatches() {
    let mut s = Session::new();
    let mut hatch = |x: f64| {
        let c = handle(&run(&mut s, "circle", json!({"center": [x, 0], "radius": 2})));
        handle(&run(&mut s, "hatch", json!({"handles": [c.hex()], "pattern": "ANSI31"})))
    };
    let (locked, free) = (hatch(0.0), hatch(10.0));
    lock(&mut s, locked);
    let (before, other) = (entity(&s, locked), entity(&s, free));
    let r = run(&mut s, "hatchedit", json!({"handles": [locked.hex(), free.hex()], "angle": 30}));
    assert_eq!(entity(&s, locked), before);
    assert_ne!(entity(&s, free), other);
    assert_eq!((&r["changed"], &r["locked"]), (&json!(1), &json!(1)), "{r}");
}

#[test]
fn hatchedit_still_refuses_a_bad_loop_edit_on_locked_hatches() {
    let mut s = Session::new();
    let c = handle(&run(&mut s, "circle", json!({"center": [0, 0], "radius": 2})));
    let h = handle(&run(&mut s, "hatch", json!({"handles": [c.hex()], "pattern": "ANSI31"})));
    lock(&mut s, h);
    let before = entity(&s, h);
    // Its only loop: no hatch is left without one, locked or not.
    let e = s.execute("hatchedit", &json!({"handles": [h.hex()], "removeLoops": [0]})).expect_err("no loop left");
    assert!(e.to_string().contains("at least one boundary loop"), "{e}");
    assert_eq!(entity(&s, h), before);
}
