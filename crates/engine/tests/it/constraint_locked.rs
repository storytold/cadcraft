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

/// A constraint between unlocked objects is refused when solving it would move a locked object
/// that an existing constraint ties to one of them.
#[test]
fn constraints_do_not_drag_a_locked_object_through_an_existing_one() {
    let mut s = Session::new();
    let a = line(&mut s, [0.0, 0.0], [10.0, 0.0]);
    let c = line(&mut s, [10.0, 0.0], [20.0, 3.0]);
    let b = line(&mut s, [12.0, 8.0], [15.0, 9.0]);
    s.execute("gccoincident", &json!({"h1": a.hex(), "p1": "end", "h2": c.hex(), "p2": "start"})).unwrap();
    lock(&mut s, a);
    let before = kind(&s, a);
    refused(&mut s, "gccoincident", json!({"h1": b.hex(), "p1": "start", "h2": c.hex(), "p2": "start"}));
    assert_eq!(kind(&s, a), before);
    assert_eq!(s.doc().unwrap().constraints.len(), 1);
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
