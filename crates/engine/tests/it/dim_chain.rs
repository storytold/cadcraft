//! DIMCONTINUE / DIMBASELINE with many points: one snap index per chain (no rescan of the
//! drawing per point), the same associations as DIMREASSOCIATE, and a cap on the input size.

use cadcraft_engine::Session;
use cadcraft_engine::doc::{DimAssoc, DimKind, EntityKind, Handle};
use serde_json::{Value, json};

fn assoc_of(s: &Session, handles: &[Value]) -> Vec<Vec<DimAssoc>> {
    let d = s.doc().unwrap();
    handles
        .iter()
        .map(|h| match &d.entity(Handle::parse_hex(h.as_str().unwrap()).unwrap()).unwrap().kind {
            EntityKind::Dimension(dm) => dm.assoc.clone(),
            k => panic!("not a dimension: {k:?}"),
        })
        .collect()
}

#[test]
fn chains_attach_like_dimreassociate_and_long_chains_are_capped() {
    // Lines end to end, a point on every joint (ties with the line start) and a circle on every
    // midpoint (a centre outranks a line midpoint).
    let mut s = Session::new();
    for i in 0..40 {
        let x = f64::from(i);
        s.execute("line", &json!({"points": [[x, 0], [x + 1.0, 0]]})).unwrap();
        s.execute("point", &json!({"at": [x, 0]})).unwrap();
        s.execute("circle", &json!({"center": [x + 0.5, 0], "radius": 0.1})).unwrap();
    }
    for (cmd, at) in [("dimcontinue", 2), ("dimbaseline", 5)] {
        s.execute("dimlinear", &json!({"p1": [0, 0], "p2": [1, 0], "at": [0, at]})).unwrap();
        let pts: Vec<[f64; 2]> = (3..80).map(|i| [f64::from(i) * 0.5, 0.0]).collect();
        let r = s.execute(cmd, &json!({"points": pts})).unwrap();
        let hs = r["handles"].as_array().unwrap().clone();
        assert_eq!(hs.len(), pts.len());
        let chained = assoc_of(&s, &hs);
        assert!(chained.iter().all(|a| a.len() == 2), "{cmd}: every point is on an object");
        // DIMREASSOCIATE scans the drawing per point; the indexed chain must agree with it.
        s.execute("dimreassociate", &json!({"handles": hs})).unwrap();
        assert_eq!(assoc_of(&s, &hs), chained, "{cmd}");
    }

    // A long chain finishes (this was quadratic in the number of points); more than the cap is
    // refused with nothing created.
    let mut s = Session::new();
    s.execute("dimlinear", &json!({"p1": [0, 0], "p2": [1, 0], "at": [0, 2]})).unwrap();
    let pts: Vec<[f64; 2]> = (2..20_002).map(|i| [f64::from(i), 0.0]).collect();
    assert_eq!(s.execute("dimcontinue", &json!({"points": pts})).unwrap()["handles"].as_array().unwrap().len(), 20_000);
    let n = s.doc().unwrap().model.iter().count();
    let too_many: Vec<[f64; 2]> = (0..100_001).map(|i| [f64::from(i), 1.0]).collect();
    let e = s.execute("dimbaseline", &json!({"points": too_many})).unwrap_err();
    assert!(e.to_string().contains("100000"), "{e}");
    assert_eq!(s.doc().unwrap().model.iter().count(), n);
}

/// Each dimension DIMCONTINUE, DIMBASELINE and QDIM add reports its own measurement at once, the
/// one it has after save and reopen, and its number sits on its own span (#4705).
#[test]
fn added_dimensions_report_the_measurement_they_have_once_reopened() {
    for (command, params) in [
        ("dimcontinue", json!({"points": [[150, 0], [170, 0]]})),
        ("dimbaseline", json!({"points": [[150, 0], [170, 0]]})),
        ("qdim", json!({"at": [50, 40]})),
        ("qdim", json!({"at": [50, 40], "mode": "ordinate"})),
        ("qdim", json!({"at": [50, 40], "mode": "radius"})),
    ] {
        let mut s = Session::new();
        let mut objs = s.execute("line", &json!({"points": [[0, 0], [100, 0], [130, 0]]})).unwrap()["handles"].as_array().unwrap().clone();
        s.execute("circle", &json!({"center": [200, 0], "radius": 7})).unwrap();
        objs.extend(s.doc().unwrap().model.iter().filter(|e| matches!(e.kind, EntityKind::Circle(_))).map(|e| json!(e.handle.hex())));
        s.execute("dimlinear", &json!({"p1": [0, 0], "p2": [100, 0], "at": [50, 15]})).unwrap();
        let mut params = params;
        if command == "qdim" {
            params["handles"] = json!(objs);
        }
        let what = format!("{command} {params}");
        let added = s.execute(command, &params).unwrap()["handles"].as_array().unwrap().clone();
        assert!(!added.is_empty(), "{what}");

        let d = s.doc().unwrap();
        let reopened = cadcraft_io::read_dxf(cadcraft_io::write_dxf(d).as_bytes()).unwrap();
        for h in added {
            let h = Handle::parse_hex(h.as_str().unwrap()).unwrap();
            let (EntityKind::Dimension(now), EntityKind::Dimension(saved)) = (&d.entity(h).unwrap().kind, &reopened.entity(h).unwrap().kind) else {
                panic!("{what}: not a dimension");
            };
            let (a, b) = (now.measurement, saved.measurement);
            assert!((a - b).abs() < 1e-9, "{what}: {a}, but {b} once reopened");
            if matches!(now.kind, DimKind::Linear { .. }) {
                let (from, to) = (now.p13.x.min(now.p14.x), now.p13.x.max(now.p14.x));
                assert!((a - (to - from)).abs() < 1e-9, "{what}: {a} for a span from {from} to {to}");
                assert!(from < now.text_mid.x && now.text_mid.x < to, "{what}: number at {:?}", now.text_mid);
            }
        }
    }
}
