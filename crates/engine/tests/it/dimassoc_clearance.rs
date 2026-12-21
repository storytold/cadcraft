//! Original geometry built with drawing commands. Check placement independently of the reported length.

use cadcraft_engine::Session;
use cadcraft_engine::doc::{Dimension, EntityKind, Handle};
use serde_json::{Value, json};

fn handle(v: &Value) -> Handle {
    Handle::parse_hex(v["handle"].as_str().unwrap()).unwrap()
}

fn dim(s: &Session, h: Handle) -> &Dimension {
    let EntityKind::Dimension(d) = &s.doc().unwrap().entity(h).unwrap().kind else { panic!("expected a dimension") };
    d
}

#[test]
fn scaling_only_the_rectangle_keeps_the_gap_above_its_top_edge() {
    let mut s = Session::new();
    let r = handle(&s.execute("rectang", &json!({"p1":[9,11], "p2":[57,35]})).unwrap());
    let h = handle(&s.execute("dimlinear", &json!({"p1":[9,35], "p2":[57,35], "at":[33,43]})).unwrap());
    let d = dim(&s, h);
    assert_eq!(d.assoc.len(), 2);
    assert!(d.assoc.iter().all(|a| a.handle == r));
    let gap = d.defpt.y - d.p13.y;

    s.execute("scale", &json!({"handles":[r.hex()], "base":[5,7], "factor":2})).unwrap();
    let d = dim(&s, h);
    // Both endpoints move to y = 7 + 2(35 - 7). Their horizontal displacements differ.
    let y = 7.0 + 2.0 * (35.0 - 7.0);
    assert_eq!((d.p13.y, d.p14.y), (y, y));
    assert_eq!(d.defpt.y, y + gap);
}
