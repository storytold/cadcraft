//! A MOVE of objects already selected on a locked layer leaves them where they are and adds no
//! empty undo step: the preview still shows the move, but nothing changes.

use cadcraft_engine::Session;
use cadcraft_engine::doc::{EntityKind, Handle};
use cadcraft_engine::geom::Vec2;
use serde_json::json;

fn line_ends(s: &Session, h: Handle) -> ((f64, f64), (f64, f64)) {
    match &s.doc().unwrap().entity(h).unwrap().kind {
        EntityKind::Line(l) => ((l.a.x, l.a.y), (l.b.x, l.b.y)),
        k => panic!("not a line: {k:?}"),
    }
}

#[test]
fn pickfirst_move_of_a_locked_object_leaves_geometry_and_undo_unchanged() {
    let mut s = Session::new();
    let r = s.execute("line", &json!({"points": [[0, 0], [10, 0]]})).unwrap();
    let h = Handle::parse_hex(r["handle"].as_str().or_else(|| r["handles"][0].as_str()).unwrap()).unwrap();
    s.execute("layer.new", &json!({"name": "LOCKED"})).unwrap();
    s.execute("chprop", &json!({"handles": [h.hex()], "layer": "LOCKED"})).unwrap();
    s.execute("layer.set", &json!({"name": "LOCKED", "locked": true})).unwrap();
    assert_eq!(line_ends(&s, h), ((0.0, 0.0), (10.0, 0.0)));
    s.set_selection(vec![h]);
    let undo = s.state().unwrap().undo.len();

    s.cmdline("move").unwrap();
    s.cmdline("0,0").unwrap();
    // The preview still shows the locked line moving with the cursor.
    let preview = s.preview(Vec2::new(10.0, 0.0));
    assert!(
        preview.iter().any(|e| matches!(&e.kind, EntityKind::Line(l) if (l.a.x, l.a.y, l.b.x, l.b.y) == (10.0, 0.0, 20.0, 0.0))),
        "preview: {preview:?}"
    );
    s.cmdline("10,0").unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());

    assert_eq!(line_ends(&s, h), ((0.0, 0.0), (10.0, 0.0)), "the locked line stays put");
    assert_eq!(s.state().unwrap().undo.len(), undo, "nothing changed, so no undo step");
}
