//! BLOCK gives the objects of the definition new handles: associative dimensions and hatches follow
//! the definition's own objects, and let go of objects that are not in it (#4797).

use cadcraft_engine::Session;
use cadcraft_engine::doc::{Block, Dimension, EntityKind, Handle, Hatch};
use serde_json::{Value, json};

fn session() -> Session {
    let mut s = Session::new();
    s.new_drawing(true);
    s
}

fn line(s: &mut Session, a: [f64; 2], b: [f64; 2]) -> Value {
    s.execute("line", &json!({ "points": [a, b] })).unwrap()["handles"][0].clone()
}

/// An aligned dimension between the far ends of two lines, and the lines: first, dimension, second.
fn dimensioned_lines(s: &mut Session) -> [Value; 3] {
    let first = line(s, [0.0, 0.0], [0.0, 5.0]);
    let second = line(s, [10.0, 0.0], [10.0, 20.0]);
    let dim = s.execute("dimaligned", &json!({ "p1": [0, 5], "p2": [10, 20], "at": [2, 18] })).unwrap()["handle"].clone();
    [first, dim, second]
}

fn block(s: &mut Session, handles: &[Value], keep: &str) {
    s.execute("block", &json!({ "name": "PART", "handles": handles, "base": [0, 0], "keep": keep })).unwrap();
}

fn part(s: &Session) -> &Block {
    s.doc().unwrap().block("PART").unwrap()
}

fn dimension(b: &Block) -> &Dimension {
    b.entities.iter().find_map(|e| if let EntityKind::Dimension(dm) = &e.kind { Some(dm) } else { None }).unwrap()
}

fn hatch(b: &Block) -> &Hatch {
    b.entities.iter().find_map(|e| if let EntityKind::Hatch(h) = &e.kind { Some(h) } else { None }).unwrap()
}

#[test]
fn a_dimension_follows_its_line_in_the_block_editor() {
    for keep in ["convert", "retain", "delete"] {
        let mut s = session();
        let objects = dimensioned_lines(&mut s);
        block(&mut s, &objects, keep);
        assert_eq!(dimension(part(&s)).assoc.len(), 2, "{keep}: both ends stay attached");

        s.execute("bedit", &json!({ "name": "PART" })).unwrap();
        // The second line comes after the dimension that names it.
        let second = s.doc().unwrap().model.iter().last().unwrap().handle;
        s.execute("move", &json!({ "handles": [second.hex()], "from": [0, 0], "to": [5, 0] })).unwrap();
        s.execute("bclose", &json!({ "save": true })).unwrap();
        let p14 = dimension(part(&s)).p14;
        assert!((p14.x - 15.0).abs() < 1e-9 && (p14.y - 20.0).abs() < 1e-9, "{keep}: the dimension moved along, {p14:?}");
    }
}

#[test]
fn a_dimension_lets_go_of_a_line_that_is_not_in_the_block() {
    let mut s = session();
    let [first, dim, _] = dimensioned_lines(&mut s);
    block(&mut s, &[first, dim], "retain");
    let b = part(&s);
    let [a] = &dimension(b).assoc[..] else { panic!("one end stays attached") };
    assert_eq!(a.point, "p13");
    assert!(b.entities.get(a.handle).is_some_and(|e| matches!(e.kind, EntityKind::Line(_))), "it names the block's line");
}

#[test]
fn a_hatch_follows_its_boundary_in_the_block_or_is_unlinked() {
    for missing in [false, true] {
        let mut s = session();
        let corners = [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0], [0.0, 0.0]];
        let mut sides: Vec<Value> = corners.windows(2).map(|c| line(&mut s, c[0], c[1])).collect();
        let h = s.execute("hatch", &json!({ "points": [[5, 5]] })).unwrap()["handle"].clone();
        if missing {
            sides.pop();
        }
        // The hatch first: its boundary comes after it.
        let handles: Vec<Value> = std::iter::once(h).chain(sides).collect();
        block(&mut s, &handles, "retain");
        let b = part(&s);
        let h = hatch(b);
        let sources: Vec<Handle> = h.loops.iter().flat_map(|l| l.sources.iter().copied()).collect();
        assert_eq!(h.associative, !missing);
        assert_eq!(sources.len(), if missing { 0 } else { 4 }, "its boundary objects");
        assert!(sources.iter().all(|x| b.entities.get(*x).is_some_and(|e| matches!(e.kind, EntityKind::Line(_)))), "they are the block's lines");
    }
}
