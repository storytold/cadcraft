//! DIMCONTINUE / DIMBASELINE with many points: one snap index per chain (no rescan of the
//! drawing per point), the same associations as DIMREASSOCIATE, and a cap on the input size.
//! Command-local Undo also preserves the original dimension as the chain seed.

use cadcraft_engine::Session;
use cadcraft_engine::doc::{DimAssoc, Dimension, EntityKind, Handle};
use cadcraft_geom::Vec2;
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

/// Clone an asserted dimension for stable comparisons across interactive edits.
fn dimension(s: &Session, h: Handle) -> Dimension {
    match &s.doc().unwrap().entity(h).unwrap().kind {
        EntityKind::Dimension(d) => d.clone(),
        other => panic!("expected dimension, got {other:?}"),
    }
}

/// Create the original linear dimension from which a Continue or Baseline chain starts.
fn seed(s: &mut Session) -> Handle {
    s.execute("dimlinear", &json!({"p1": [0, 0], "p2": [10, 0], "at": [5, 4]})).unwrap();
    s.last_dim.unwrap()
}

/// Exercise empty and repeated local Undo, replacement previews, and session undo/redo for a chain.
fn check_undo(cmd: &str) {
    let mut s = Session::new();
    let original = seed(&mut s);
    let original_dim = dimension(&s, original);
    s.cmdline(cmd).unwrap();
    // Undo before adding anything must leave the seed alone.
    s.cmdline("u").unwrap();
    assert_eq!(s.last_dim, Some(original));
    s.cmdline("20,0").unwrap();
    let first = s.last_dim.unwrap();
    s.cmdline("30,0").unwrap();
    let second = s.last_dim.unwrap();
    // Removing a later link restores the preceding link; removing the first restores the seed.
    s.cmdline("u").unwrap();
    assert!(s.doc().unwrap().entity(second).is_none());
    assert_eq!(s.last_dim, Some(first));
    s.cmdline("u").unwrap();
    assert!(s.doc().unwrap().entity(first).is_none());
    assert_eq!(s.last_dim, Some(original), "{cmd}: Undo must retain the original dimension");
    s.cmdline("u").unwrap();
    assert_eq!(s.last_dim, Some(original));
    assert_eq!(s.doc().unwrap().model.iter().count(), 1);
    assert!(s.running.is_some());
    assert_eq!(dimension(&s, original), original_dim);
    let origin = if cmd == "dimcontinue" { Vec2::new(10.0, 0.0) } else { Vec2::ZERO };
    assert_eq!(s.current_prompt().unwrap().base, Some(origin));
    let preview = s.preview(Vec2::new(25.0, 0.0));
    let preview_dim = match &preview.first().unwrap().kind {
        EntityKind::Dimension(d) => d.clone(),
        other => panic!("expected dimension preview, got {other:?}"),
    };
    assert_eq!(preview_dim.p13.xy(), origin);
    s.cmdline("25,0").unwrap();
    let replacement = s.last_dim.unwrap();
    let replacement_dim = dimension(&s, replacement);
    assert_eq!(replacement_dim.p13, preview_dim.p13);
    assert_eq!(replacement_dim.p14, preview_dim.p14);
    assert_eq!(replacement_dim.defpt, preview_dim.defpt);
    let expected_y = if cmd == "dimcontinue" { 4.0 } else { 4.38 };
    assert!((replacement_dim.defpt.y - expected_y).abs() < 1e-9, "baseline spacing must restart from seed: {replacement_dim:?}");
    assert_eq!(dimension(&s, original), original_dim);
    s.cmdline("").unwrap();
    assert!(s.running.is_none());
    assert_eq!(s.doc().unwrap().model.iter().count(), 2);
    // Session-level undo/redo still treats the resulting chain as a single command.
    s.undo().unwrap();
    assert!(s.doc().unwrap().entity(replacement).is_none());
    assert_eq!(dimension(&s, original), original_dim);
    s.redo().unwrap();
    assert_eq!(dimension(&s, replacement), replacement_dim);
}

/// Continue restarts from the seed endpoint after all new links have been undone.
#[test]
fn dimcontinue_undo_allows_a_replacement_from_the_seed() {
    check_undo("dimcontinue");
}

/// Baseline restarts from the seed origin and spacing after all new links have been undone.
#[test]
fn dimbaseline_undo_allows_a_replacement_from_the_seed() {
    check_undo("dimbaseline");
}
