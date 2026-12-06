//! A handle given more than once in `handles` names one object: the edit is applied to it once,
//! and a copy is made of it once, as the selection set it stands for holds each object once.

use cadcraft_doc::{EntityKind, Handle};
use cadcraft_engine::Session;
use serde_json::{Value, json};

/// A drawing with the line 0,0 – 10,0; its handle.
fn line() -> (Session, Handle) {
    let mut s = Session::new();
    s.execute("line", &json!({"points": [[0, 0], [10, 0]]})).unwrap();
    let h = s.doc().unwrap().model.iter().last().unwrap().handle;
    (s, h)
}

/// The ends of line `h`, as [x, y] pairs rounded to 1e-9.
fn ends(s: &Session, h: Handle) -> [[f64; 2]; 2] {
    let EntityKind::Line(l) = &s.doc().unwrap().entity(h).unwrap().kind else { panic!("not a line") };
    let r = |v: f64| (v * 1e9).round() / 1e9;
    [[r(l.a.x), r(l.a.y)], [r(l.b.x), r(l.b.y)]]
}

fn count(s: &Session) -> usize {
    s.doc().unwrap().model.iter().count()
}

/// `p` with `handles` set to `h` twice.
fn twice(h: Handle, p: Value) -> Value {
    let mut p = p;
    p["handles"] = json!([h.hex(), h.hex()]);
    p
}

#[test]
fn move_takes_a_repeated_handle_once() {
    let (mut s, h) = line();
    let r = s.execute("move", &twice(h, json!({"delta": [5, 0]}))).unwrap();
    assert_eq!(ends(&s, h), [[5.0, 0.0], [15.0, 0.0]]);
    assert_eq!(r["moved"], 1, "{r}");
}

/// A handle written once as hex and once as a number is still one object.
#[test]
fn move_takes_a_handle_given_as_hex_and_as_a_number_once() {
    let (mut s, h) = line();
    s.execute("move", &json!({"handles": [h.hex(), h.0], "delta": [5, 0]})).unwrap();
    assert_eq!(ends(&s, h), [[5.0, 0.0], [15.0, 0.0]]);
}

#[test]
fn copy_makes_one_copy_of_a_repeated_handle() {
    let (mut s, h) = line();
    let r = s.execute("copy", &twice(h, json!({"delta": [0, 5]}))).unwrap();
    assert_eq!(r["handles"].as_array().map(Vec::len), Some(1), "{r}");
    assert_eq!(count(&s), 2);
}

#[test]
fn rotate_takes_a_repeated_handle_once() {
    let (mut s, h) = line();
    s.execute("rotate", &twice(h, json!({"base": [0, 0], "angle": 90}))).unwrap();
    assert_eq!(ends(&s, h), [[0.0, 0.0], [0.0, 10.0]]);
}

#[test]
fn scale_takes_a_repeated_handle_once() {
    let (mut s, h) = line();
    s.execute("scale", &twice(h, json!({"base": [0, 0], "factor": 2}))).unwrap();
    assert_eq!(ends(&s, h), [[0.0, 0.0], [20.0, 0.0]]);
}

#[test]
fn mirror_with_erase_takes_a_repeated_handle_once() {
    let (mut s, h) = line();
    // Reflected twice, the line would be back where it was.
    s.execute("mirror", &twice(h, json!({"p1": [0, 5], "p2": [1, 5], "erase": true}))).unwrap();
    assert_eq!(ends(&s, h), [[0.0, 10.0], [10.0, 10.0]]);
}

#[test]
fn mirror_makes_one_copy_of_a_repeated_handle() {
    let (mut s, h) = line();
    let r = s.execute("mirror", &twice(h, json!({"p1": [0, 5], "p2": [1, 5]}))).unwrap();
    assert_eq!(r["handles"].as_array().map(Vec::len), Some(1), "{r}");
    assert_eq!(count(&s), 2);
}

#[test]
fn align_takes_a_repeated_handle_once() {
    let (mut s, h) = line();
    s.execute("align", &twice(h, json!({"s1": [0, 0], "d1": [3, 0]}))).unwrap();
    assert_eq!(ends(&s, h), [[3.0, 0.0], [13.0, 0.0]]);
}

#[test]
fn mocoro_takes_a_repeated_handle_once() {
    let (mut s, h) = line();
    s.execute("mocoro", &twice(h, json!({"base": [0, 0], "ops": [{"move": [4, 0]}]}))).unwrap();
    assert_eq!(ends(&s, h), [[4.0, 0.0], [14.0, 0.0]]);

    let (mut s, h) = line();
    s.execute("mocoro", &twice(h, json!({"base": [0, 0], "ops": [{"copy": [0, 4]}]}))).unwrap();
    assert_eq!(count(&s), 2, "one copy of the line");
}

#[test]
fn mocoro_counts_a_repeated_locked_handle_once() {
    let (mut s, h) = line();
    s.doc_mut().unwrap().ensure_layer("L");
    s.doc_mut().unwrap().modify_entity(h, |e| e.common.layer = "L".into()).unwrap();
    s.execute("layer.set", &json!({"name": "L", "locked": true})).unwrap();
    s.log.clear();
    s.execute("mocoro", &twice(h, json!({"base": [0, 0], "ops": [{"move": [4, 0]}]}))).unwrap();
    assert!(s.log.iter().any(|l| l.contains("1 object was on a locked layer.")), "{:?}", s.log);
}

/// One item past the first: one copy of the line, associative or not.
fn one_copy_array(cmd: &str, p: Value) {
    let made = [true, false].map(|associative| {
        let (mut s, h) = line();
        let mut p = twice(h, p.clone());
        p["associative"] = json!(associative);
        let r = s.execute(cmd, &p).unwrap();
        (r["created"].as_u64(), count(&s))
    });
    // The associative array is one object in the drawing; the other leaves the line and its copy.
    assert_eq!(made, [(Some(1), 1), (Some(1), 2)], "(created, objects in the drawing) for associative, then not");
}

#[test]
fn arrayrect_copies_a_repeated_handle_once() {
    one_copy_array("arrayrect", json!({"rows": 1, "cols": 2, "colSpacing": 20}));
}

#[test]
fn arraypolar_copies_a_repeated_handle_once() {
    one_copy_array("arraypolar", json!({"center": [0, -50], "count": 2}));
}

#[test]
fn grip_rotate_takes_a_repeated_handle_once() {
    let (mut s, h) = line();
    s.execute("grip.rotate", &twice(h, json!({"base": [0, 0], "angle": 90}))).unwrap();
    assert_eq!(ends(&s, h), [[0.0, 0.0], [0.0, 10.0]]);
}

#[test]
fn grip_scale_takes_a_repeated_handle_once() {
    let (mut s, h) = line();
    s.execute("grip.scale", &twice(h, json!({"base": [0, 0], "factor": 2}))).unwrap();
    assert_eq!(ends(&s, h), [[0.0, 0.0], [20.0, 0.0]]);
}

/// CHANGE treats a circle chosen alone as "change its radius", and skips it when several objects
/// are chosen: the same circle given twice is still one object.
#[test]
fn change_point_takes_a_repeated_circle_as_one_object() {
    let mut s = Session::new();
    s.execute("circle", &json!({"center": [0, 0], "radius": 1})).unwrap();
    let h = s.doc().unwrap().model.iter().last().unwrap().handle;
    let r = s.execute("change", &twice(h, json!({"point": [5, 0]}))).unwrap();
    assert_eq!((r["changed"].as_u64(), r["ignored"].as_u64()), (Some(1), Some(0)), "{r}");
    let EntityKind::Circle(c) = &s.doc().unwrap().entity(h).unwrap().kind else { panic!("not a circle") };
    assert!((c.radius - 5.0).abs() < 1e-9, "radius {}", c.radius);
}

/// PEDIT Join with the line to join listed twice adds it once.
#[test]
fn pedit_join_takes_a_repeated_handle_once() {
    let mut s = Session::new();
    s.execute("pline", &json!({"points": [[0, 0], [10, 0]]})).unwrap();
    let pl = s.doc().unwrap().model.iter().last().unwrap().handle;
    s.execute("line", &json!({"points": [[10, 0], [20, 0]]})).unwrap();
    let l = s.doc().unwrap().model.iter().last().unwrap().handle;
    let r = s.execute("pedit", &json!({"handle": pl.hex(), "option": "join", "join": [l.hex(), l.hex()]})).unwrap();
    let EntityKind::LwPolyline(p) = &s.doc().unwrap().entity(pl).unwrap().kind else { panic!("not a polyline") };
    let xs: Vec<f64> = p.vertices.iter().map(|v| v.p.x).collect();
    assert_eq!(xs, [0.0, 10.0, 20.0], "{r}");
    assert_eq!(r["joined"], 1, "{r}");
}

/// FIND with an object listed twice reports and replaces its matches once.
#[test]
fn find_takes_a_repeated_handle_once() {
    let mut s = Session::new();
    s.execute("text", &json!({"at": [0, 0], "text": "abc", "height": 1})).unwrap();
    let h = s.doc().unwrap().model.iter().last().unwrap().handle;
    let r = s.execute("find", &twice(h, json!({"find": "b"}))).unwrap();
    assert_eq!((r["total"].as_u64(), r["matches"].as_array().map(Vec::len)), (Some(1), Some(1)), "{r}");
    let r = s.execute("find", &twice(h, json!({"find": "b", "replace": "bb"}))).unwrap();
    assert_eq!((r["total"].as_u64(), r["matches"].as_array().map(Vec::len)), (Some(1), Some(1)), "{r}");
    let EntityKind::Text(t) = &s.doc().unwrap().entity(h).unwrap().kind else { panic!("not a text") };
    assert_eq!(t.value, "abbc");
}

/// SUBTRACT with a region listed twice, in `from` or in `remove`, takes it once: the hole is cut.
#[test]
fn subtract_takes_a_repeated_region_once() {
    for (from_twice, remove_twice) in [(true, false), (false, true)] {
        let mut s = Session::new();
        let square = |s: &mut Session, a: f64, b: f64| {
            s.execute("pline", &json!({"points": [[a, a], [b, a], [b, b], [a, b]], "closed": true})).unwrap();
            s.doc().unwrap().model.iter().last().unwrap().handle
        };
        let (a, c) = (square(&mut s, 0.0, 10.0), square(&mut s, 3.0, 5.0));
        s.execute("region", &json!({"handles": [a.hex(), c.hex()]})).unwrap();
        let regions: Vec<Handle> = s.doc().unwrap().model.iter().filter(|e| matches!(e.kind, EntityKind::Region(_))).map(|e| e.handle).collect();
        let (ra, rc) = (regions[0].hex(), regions[1].hex());
        let list = |h: &str, twice: bool| if twice { json!([h, h]) } else { json!([h]) };
        let r = s.execute("subtract", &json!({"from": list(&ra, from_twice), "remove": list(&rc, remove_twice)}));
        assert!(r.is_ok(), "from twice {from_twice}, remove twice {remove_twice}: {r:?}");
        let EntityKind::Region(g) = &s.doc().unwrap().entity(regions[0]).unwrap().kind else { panic!("not a region") };
        assert_eq!(g.loops.len(), 2, "an outer loop and the hole");
    }
}
