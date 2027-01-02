//! Constraint commands leave objects on locked layers where they are (#5615).

use cadcraft_doc::{EntityKind, Handle};
use cadcraft_engine::Session;
use serde_json::{Value, json};

fn line(s: &mut Session, a: [f64; 2], b: [f64; 2]) -> Handle {
    s.execute("line", &json!({"points": [a, b]})).unwrap();
    s.doc().unwrap().model.iter().last().unwrap().handle
}

fn lock(s: &mut Session, hd: Handle) {
    s.execute("layer.new", &json!({"name": "KEEP"})).unwrap();
    s.execute("properties.set", &json!({"handles": [hd.hex()], "layer": "KEEP"})).unwrap();
    s.execute("layer.set", &json!({"name": "KEEP", "locked": true})).unwrap();
}

fn kind(s: &Session, hd: Handle) -> EntityKind {
    s.doc().unwrap().entity(hd).unwrap().kind.clone()
}

fn refused(s: &mut Session, cmd: &str, p: Value) {
    let e = s.execute(cmd, &p).unwrap_err().to_string();
    assert!(e.contains("on a locked layer"), "{cmd} {p}: {e}");
}

/// A constraint that names an object on a locked layer is refused, whichever pick it is: the
/// object stays put and no constraint is added.
#[test]
fn geometric_constraints_leave_objects_on_locked_layers() {
    let mut s = Session::new();
    let a = line(&mut s, [0.0, 0.0], [10.0, 3.0]);
    let b = line(&mut s, [0.0, 5.0], [10.0, 6.0]);
    lock(&mut s, a);
    let before = kind(&s, a);
    for (h1, h2) in [(b, a), (a, b)] {
        let (h1, h2) = (h1.hex(), h2.hex());
        for cmd in ["gcparallel", "gcperpendicular"] {
            refused(&mut s, cmd, json!({"h1": h1, "h2": h2}));
        }
        refused(&mut s, "gccoincident", json!({"h1": h1, "p1": "start", "h2": h2, "p2": "start"}));
        refused(&mut s, "geomconstraint", json!({"type": "parallel", "h1": h1, "h2": h2}));
    }
    assert_eq!(kind(&s, a), before);
    assert!(s.doc().unwrap().constraints.is_empty());
}

/// C is tied to A, then A is locked; B is free.
fn tied_to_locked(s: &mut Session) -> (Handle, Handle, Handle) {
    let a = line(s, [0.0, 0.0], [10.0, 0.0]);
    let c = line(s, [10.0, 0.0], [20.0, 3.0]);
    let b = line(s, [0.0, 10.0], [10.0, 13.1]);
    s.execute("gccoincident", &json!({"h1": a.hex(), "p1": "end", "h2": c.hex(), "p2": "start"})).unwrap();
    lock(s, a);
    (a, b, c)
}

/// A constraint between unlocked objects is accepted when it can hold with the locked object,
/// tied to one of them by an existing constraint, staying where it is.
fn accepted_beside_locked(cmd: &str, p: impl Fn(String, String) -> Value) {
    let mut s = Session::new();
    let (a, b, c) = tied_to_locked(&mut s);
    let before = kind(&s, a);
    s.execute(cmd, &p(b.hex(), c.hex())).unwrap();
    assert_eq!(kind(&s, a), before, "{cmd}");
    assert_eq!(s.doc().unwrap().constraints.len(), 2, "{cmd}");
}

#[test]
fn geometric_constraint_holds_a_locked_object_tied_to_an_unlocked_one() {
    accepted_beside_locked("gcparallel", |b, c| json!({"h1": b, "h2": c}));
}

#[test]
fn autoconstrain_holds_a_locked_object_tied_to_an_unlocked_one() {
    accepted_beside_locked("autoconstrain", |b, c| json!({"handles": [b, c], "types": ["parallel"]}));
}

/// A constraint between unlocked objects is refused when it can only hold by moving a locked
/// object that an existing constraint ties to one of them.
#[test]
fn constraints_do_not_drag_a_locked_object_through_an_existing_one() {
    let mut s = Session::new();
    let (a, b, c) = tied_to_locked(&mut s);
    s.execute("gcfix", &json!({"h1": b.hex(), "p1": "start"})).unwrap();
    let before = kind(&s, a);
    refused(&mut s, "gccoincident", json!({"h1": b.hex(), "p1": "start", "h2": c.hex(), "p2": "start"}));
    assert_eq!(kind(&s, a), before);
    assert_eq!(s.doc().unwrap().constraints.len(), 2);
}

/// Setting a dimensional constraint's parameter does not resize a locked object.
#[test]
fn parameters_leave_objects_on_locked_layers() {
    let mut s = Session::new();
    let a = line(&mut s, [0.0, 0.0], [10.0, 0.0]);
    s.execute("dcaligned", &json!({"h1": a.hex(), "name": "d1"})).unwrap();
    lock(&mut s, a);
    let before = kind(&s, a);
    refused(&mut s, "parameters", json!({"name": "d1", "expr": "20"}));
    assert_eq!(kind(&s, a), before);
}

/// AUTOCONSTRAIN passes over an object on a locked layer and says how many it left out.
#[test]
fn autoconstrain_leaves_objects_on_locked_layers() {
    let mut s = Session::new();
    let a = line(&mut s, [0.0, 0.0], [10.0, 0.0]);
    let b = line(&mut s, [10.0, 0.0], [10.0, 5.0]);
    lock(&mut s, a);
    let before = kind(&s, a);
    let r = s.execute("autoconstrain", &json!({"handles": [a.hex(), b.hex()]})).unwrap();
    assert_eq!(r["locked"], 1, "{r}");
    assert_eq!(kind(&s, a), before);
    assert!(s.doc().unwrap().constraints.iter().all(|c| c.refs.iter().all(|x| x.handle != a)), "{r}");
}

/// B's start is tied to locked A's end; fixing B's start moves nothing, so it is accepted, not
/// refused as locked or as redundant because A is held.
#[test]
fn fix_beside_a_locked_object_is_accepted() {
    let mut s = Session::new();
    let a = line(&mut s, [0.0, 0.0], [10.0, 0.0]);
    let b = line(&mut s, [10.0, 0.0], [20.0, 3.0]);
    s.execute("gccoincident", &json!({"h1": a.hex(), "p1": "end", "h2": b.hex(), "p2": "start"})).unwrap();
    lock(&mut s, a);
    let before = kind(&s, a);
    s.execute("gcfix", &json!({"h1": b.hex(), "p1": "start"})).unwrap();
    assert_eq!(kind(&s, a), before);
    assert_eq!(s.doc().unwrap().constraints.len(), 2);
}

/// B is tied to locked A at both ends; making B horizontal needs only A's ends on one level, so it
/// is accepted with A where it is.
#[test]
fn constraint_on_an_object_tied_to_a_locked_one_at_both_ends_is_accepted() {
    let mut s = Session::new();
    let a = line(&mut s, [0.0, 0.0], [10.0, 0.0]);
    let b = line(&mut s, [0.0, 0.0], [10.0, 0.0]);
    for p in ["start", "end"] {
        s.execute("gccoincident", &json!({"h1": a.hex(), "p1": p, "h2": b.hex(), "p2": p})).unwrap();
    }
    lock(&mut s, a);
    let before = kind(&s, a);
    s.execute("gchorizontal", &json!({"h1": b.hex()})).unwrap();
    assert_eq!(kind(&s, a), before);
    assert_eq!(s.doc().unwrap().constraints.len(), 3);
}

/// Fixing a whole large object is not refused for size on account of the Fix's own equations.
#[test]
fn fix_of_a_large_polyline_is_accepted() {
    let mut s = Session::new();
    let points: Vec<[f64; 2]> = (0..400).map(|i| [f64::from(i), f64::from(i % 2)]).collect();
    s.execute("pline", &json!({"points": points})).unwrap();
    let a = s.doc().unwrap().model.iter().last().unwrap().handle;
    s.execute("gcfix", &json!({"h1": a.hex(), "p1": "object"})).unwrap();
    assert_eq!(s.doc().unwrap().constraints.len(), 1);
}
