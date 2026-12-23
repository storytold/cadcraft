//! What a file keeps about a hatch path that isn't closed (`HatchLoop::open`, `Hatch::open_loops`)
//! stays true when commands change the hatch or the objects its paths came from.

use cadcraft_engine::Session;
use cadcraft_engine::doc::{EntityKind, Handle, Hatch, HatchOpenLoop};
use cadcraft_engine::geom::{PolyVertex, Vec2};
use serde_json::{Value, json};

fn handle(v: &Value) -> Handle {
    Handle::parse_hex(v.as_str().unwrap()).unwrap()
}

fn hatch(s: &Session, h: Handle) -> Hatch {
    match &s.doc().unwrap().entity(h).unwrap().kind {
        EntityKind::Hatch(x) => x.clone(),
        k => panic!("not a hatch: {k:?}"),
    }
}

fn change(s: &mut Session, h: Handle, edit: impl Fn(&mut Hatch)) {
    s.doc_mut()
        .unwrap()
        .modify_entity(h, |e| {
            if let EntityKind::Hatch(x) = &mut e.kind {
                edit(x);
            }
        })
        .unwrap();
}

/// A hatched 10 x 10 square and a break line beside it that gave the hatch a path not closed:
/// square, break line, hatch.
fn drawing() -> (Session, [Handle; 3]) {
    let mut s = Session::new();
    let square = s.execute("rectang", &json!({ "p1": [0, 0], "p2": [10, 10] })).unwrap();
    let square = handle(&square["handle"]);
    let line = s.execute("line", &json!({ "points": [[20, 0], [20, 10]] })).unwrap();
    let line = handle(&line["handles"][0]);
    let h = handle(&s.execute("hatch", &json!({ "handles": [square.hex()] })).unwrap()["handle"]);
    change(&mut s, h, |x| {
        assert!(x.associative && !x.loops[0].sources.is_empty());
        x.open_loops.push(HatchOpenLoop {
            edges: vec![vec![PolyVertex::new(Vec2::new(20.0, 0.0)), PolyVertex::new(Vec2::new(20.0, 10.0))]],
            polyline: None,
            boundary_flags: 33,
            sources: vec![line],
        });
    });
    (s, [square, line, h])
}

/// A path read as stored open, with its last side drawn by its repeated point, is traced again from
/// its closed boundary object: the last side must not go.
#[test]
fn a_path_filled_again_from_its_object_keeps_its_last_side() {
    let (mut s, [square, _, h]) = drawing();
    change(&mut s, h, |x| {
        let first = x.loops[0].vertices[0];
        x.loops[0].vertices.push(first);
        x.loops[0].open = true;
    });
    s.execute("move", &json!({ "handles": [square.hex()], "from": [0, 0], "to": [3, 0] })).unwrap();
    let l = &hatch(&s, h).loops[0];
    assert!(l.vertices.iter().all(|v| v.p.x >= 2.9), "the hatch followed its boundary");
    let (first, last) = (l.vertices[0].p, l.vertices[l.vertices.len() - 1].p);
    assert!(!l.open || first.near(last, 1e-9), "stored open with {} points and no last side", l.vertices.len());
}
