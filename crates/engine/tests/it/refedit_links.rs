//! REFEDIT: associative dimensions and hatches of the block follow the objects edited in place,
//! and still do after REFCLOSE Save (#4658).

use cadcraft_engine::Session;
use cadcraft_engine::doc::{AssocSnap, Block, Common, Dimension, EntityKind, Handle, Hatch, Insert, Space};
use cadcraft_engine::geom::{Vec2, Vec3};
use serde_json::{Value, json};

fn session() -> Session {
    let mut s = Session::new();
    s.execute("setvar", &json!({ "name": "DIMASSOC", "value": 2 })).unwrap();
    s
}

fn made(v: &Value) -> Value {
    v.get("handle").unwrap_or(&v["handles"][0]).clone()
}

/// A block "B" of `objects`, and a reference to it at (100,0) with the given X scale and rotation.
fn block(s: &mut Session, objects: &[Value], xscale: f64, degrees: f64) -> String {
    s.execute("block", &json!({ "name": "B", "base": [0, 0], "handles": objects, "keep": "delete" })).unwrap();
    let kind = EntityKind::Insert(Insert {
        block: "B".into(),
        insert: Vec3::new(100.0, 0.0, 0.0),
        scale: Vec3::new(xscale, 1.0, 1.0),
        rotation: degrees.to_radians(),
        attribs: Vec::new(),
        cols: 1,
        rows: 1,
        col_spacing: 0.0,
        row_spacing: 0.0,
        clip: None,
    });
    s.doc_mut().unwrap().add(&Space::Model, Common::default(), kind).unwrap().hex()
}

/// A line from (0,0) to (20,0) and its aligned dimension.
fn dimensioned_line(s: &mut Session) -> [Value; 2] {
    let line = made(&s.execute("line", &json!({ "points": [[0, 0], [20, 0]] })).unwrap());
    let dim = made(&s.execute("dimaligned", &json!({ "p1": [0, 0], "p2": [20, 0], "at": [10, 5] })).unwrap());
    [line, dim]
}

fn refedit(s: &mut Session, reference: &str) -> Vec<Handle> {
    let r = s.execute("refedit", &json!({ "handle": reference })).unwrap();
    r["working"].as_array().unwrap().iter().map(|h| Handle::parse_hex(h.as_str().unwrap()).unwrap()).collect()
}

fn shift(s: &mut Session, h: Handle, delta: [f64; 2]) {
    s.execute("move", &json!({ "handles": [h.hex()], "delta": delta })).unwrap();
}

fn save(s: &mut Session) {
    s.execute("refclose", &json!({})).unwrap();
}

fn part(s: &Session) -> &Block {
    s.doc().unwrap().block("B").unwrap()
}

fn block_dim(s: &Session) -> &Dimension {
    let found = part(s).entities.iter().find_map(|e| if let EntityKind::Dimension(d) = &e.kind { Some(d) } else { None });
    found.unwrap()
}

fn dim(s: &Session, h: Handle) -> &Dimension {
    match &s.doc().unwrap().entity(h).unwrap().kind {
        EntityKind::Dimension(d) => d,
        other => panic!("not a dimension: {other:?}"),
    }
}

fn at(p: Vec3, x: f64, y: f64) -> bool {
    p.xy().dist(Vec2::new(x, y)) < 1e-6
}

/// Every link of the block's dimension names an object of the block.
fn linked_in_block(s: &Session, links: usize) {
    let assoc = &block_dim(s).assoc;
    assert_eq!(assoc.len(), links, "{assoc:?}");
    assert!(assoc.iter().all(|a| part(s).entities.get(a.handle).is_some()), "{assoc:?}");
}

#[test]
fn a_dimension_follows_its_line_in_every_edit() {
    for (xscale, degrees) in [(1.0, 0.0), (1.0, 30.0), (-1.0, 0.0)] {
        let mut s = session();
        let objects = dimensioned_line(&mut s);
        let reference = block(&mut s, &objects, xscale, degrees);
        for edit in 1..=2 {
            let work = refedit(&mut s, &reference);
            let before = dim(&s, work[1]).p13;
            shift(&mut s, work[0], [0.0, 3.0]);
            let after = dim(&s, work[1]).p13;
            assert!(at(after, before.x, before.y + 3.0), "edit {edit} at {xscale}, {degrees}: {before:?} to {after:?}");
            save(&mut s);
            linked_in_block(&s, 2);
        }
        let line = part(&s).entities.iter().find_map(|e| if let EntityKind::Line(l) = &e.kind { Some((l.a, l.b)) } else { None }).unwrap();
        let d = block_dim(&s);
        assert!(at(d.p13, line.0.x, line.0.y) && at(d.p14, line.1.x, line.1.y), "{d:?}");
    }
}

/// Opening and saving an edit moves nothing, also through a mirrored reference, where an arc
/// starts at its other end.
#[test]
fn an_edit_that_changes_nothing_leaves_the_dimension_alone() {
    for (xscale, degrees) in [(1.0, 0.0), (1.0, 30.0), (-1.0, 0.0)] {
        let mut s = session();
        let arc = made(&s.execute("arc", &json!({ "center": [0, 0], "radius": 10, "start": 0, "end": 90 })).unwrap());
        let d = made(&s.execute("dimaligned", &json!({ "p1": [10, 0], "p2": [0, 10], "at": [12, 12] })).unwrap());
        let reference = block(&mut s, &[arc, d], xscale, degrees);
        linked_in_block(&s, 2);
        refedit(&mut s, &reference);
        save(&mut s);
        let d = block_dim(&s);
        assert!(at(d.p13, 10.0, 0.0) && at(d.p14, 0.0, 10.0), "{xscale}, {degrees}: {d:?}");
        linked_in_block(&s, 2);
    }
}

#[test]
fn a_dimension_drawn_during_the_edit_stays_linked_after_saving() {
    let mut s = session();
    let circle = made(&s.execute("circle", &json!({ "center": [0, 50], "radius": 1 })).unwrap());
    let reference = block(&mut s, &[circle], 1.0, 0.0);
    refedit(&mut s, &reference);
    s.execute("line", &json!({ "points": [[100, 0], [120, 0]] })).unwrap();
    s.execute("dimaligned", &json!({ "p1": [100, 0], "p2": [120, 0], "at": [110, 5] })).unwrap();
    save(&mut s);
    linked_in_block(&s, 2);
    let work = refedit(&mut s, &reference);
    shift(&mut s, work[1], [0.0, 3.0]);
    save(&mut s);
    assert!(at(block_dim(&s).p13, 0.0, 3.0) && at(block_dim(&s).p14, 20.0, 3.0));
}

#[test]
fn a_dimension_lets_go_of_what_is_not_in_the_block() {
    // Its line is erased during the edit.
    let mut s = session();
    let objects = dimensioned_line(&mut s);
    let reference = block(&mut s, &objects, 1.0, 0.0);
    let work = refedit(&mut s, &reference);
    s.execute("erase", &json!({ "handles": [work[0].hex()] })).unwrap();
    save(&mut s);
    linked_in_block(&s, 0);
    // It is drawn during the edit on a line of the drawing.
    let mut s = session();
    let circle = made(&s.execute("circle", &json!({ "center": [0, 50], "radius": 1 })).unwrap());
    let reference = block(&mut s, &[circle], 1.0, 0.0);
    s.execute("line", &json!({ "points": [[100, 0], [120, 0]] })).unwrap();
    refedit(&mut s, &reference);
    s.execute("dimaligned", &json!({ "p1": [100, 0], "p2": [120, 0], "at": [110, 5] })).unwrap();
    save(&mut s);
    linked_in_block(&s, 0);
}

/// A faded dimension is not edited: it stays where the block has it. The working one follows its
/// line in and out of the working set.
#[test]
fn refset_keeps_the_links() {
    let mut s = session();
    let objects = dimensioned_line(&mut s);
    let reference = block(&mut s, &objects, 1.0, 0.0);
    let work = refedit(&mut s, &reference);
    let faded = |s: &Session| Handle(s.doc().unwrap().refedit.as_ref().unwrap().ghosts[0].0.0);
    // The line out and in again: the dimension is still linked to it.
    s.execute("refset", &json!({ "remove": [work[0].hex()] })).unwrap();
    let line = faded(&s);
    s.execute("refset", &json!({ "add": [line.hex()] })).unwrap();
    let line = s.doc().unwrap().refedit.as_ref().unwrap().items[1].copy;
    shift(&mut s, line, [0.0, 3.0]);
    assert!(at(dim(&s, work[1]).p13, 100.0, 3.0));
    // The dimension out and in again.
    s.execute("refset", &json!({ "remove": [work[1].hex()] })).unwrap();
    let d = faded(&s);
    s.execute("refset", &json!({ "add": [d.hex()] })).unwrap();
    let d = s.doc().unwrap().refedit.as_ref().unwrap().items[1].copy;
    shift(&mut s, line, [0.0, 3.0]);
    assert!(at(dim(&s, d).p13, 100.0, 6.0));
    // Out for good: it stays, and is let go when its line moved away.
    s.execute("refset", &json!({ "remove": [d.hex()] })).unwrap();
    shift(&mut s, line, [0.0, 3.0]);
    assert!(at(dim(&s, faded(&s)).p13, 100.0, 6.0));
    save(&mut s);
    assert!(at(block_dim(&s).p13, 0.0, 6.0));
    linked_in_block(&s, 0);
}

#[test]
fn a_hatch_follows_its_boundary() {
    let mut s = session();
    let outline = made(&s.execute("rectang", &json!({ "p1": [0, 0], "p2": [10, 10] })).unwrap());
    let hatch = made(&s.execute("hatch", &json!({ "handles": [outline], "pattern": "SOLID", "associative": true })).unwrap());
    let reference = block(&mut s, &[outline, hatch], 1.0, 0.0);
    let hatch = |s: &Session| -> Hatch {
        part(s).entities.iter().find_map(|e| if let EntityKind::Hatch(h) = &e.kind { Some(h.clone()) } else { None }).unwrap()
    };
    assert!(hatch(&s).associative);
    for edit in 1..=2 {
        let work = refedit(&mut s, &reference);
        let line = work.iter().copied().find(|h| matches!(s.doc().unwrap().entity(*h).unwrap().kind, EntityKind::LwPolyline(_))).unwrap();
        shift(&mut s, line, [0.0, 5.0]);
        save(&mut s);
        let h = hatch(&s);
        assert!(h.associative && h.loops.iter().flat_map(|l| &l.sources).all(|src| part(&s).entities.get(*src).is_some()), "edit {edit}: {h:?}");
        let b = part(&s).entities.iter().find(|e| matches!(e.kind, EntityKind::Hatch(_))).unwrap();
        let low = cadcraft_engine::doc::extent_bounds(s.doc().unwrap(), b).min.y;
        assert!((low - 5.0 * f64::from(edit)).abs() < 1e-6, "edit {edit}: {low}");
    }
}

/// A radius and a diameter dimension on the arc segment of a polyline, whose links hold the
/// point's angle on the arc: it is another one in a turned or mirrored reference.
#[test]
fn a_dimension_on_a_polyline_arc_keeps_its_links() {
    for (command, links) in [("dimradius", 2), ("dimdiameter", 2)] {
        for (xscale, degrees) in [(1.0, 0.0), (1.0, 30.0), (-1.0, 0.0), (-1.0, 30.0)] {
            let case = format!("{command} at {xscale}, {degrees}");
            let mut s = session();
            // A half circle of radius 10 around (0,0), closed by its diameter.
            let vertices = json!([{ "p": [10, 0], "bulge": 1.0 }, [-10, 0]]);
            let arc = made(&s.execute("pline", &json!({ "vertices": vertices, "closed": true })).unwrap());
            let d = made(&s.execute(command, &json!({ "handle": arc, "point": [6, 8], "at": [6, 8] })).unwrap());
            let reference = block(&mut s, &[arc, d], xscale, degrees);
            let before = block_dim(&s).clone();
            linked_in_block(&s, links);
            refedit(&mut s, &reference);
            save(&mut s);
            linked_in_block(&s, links);
            let after = block_dim(&s);
            for (a, b) in before.assoc.iter().zip(&after.assoc) {
                match (&a.snap, &b.snap) {
                    (AssocSnap::OnSegment { segment: i, angle: a }, AssocSnap::OnSegment { segment: j, angle: b }) => {
                        assert!(i == j && Vec2::from_angle(*a).dist(Vec2::from_angle(*b)) < 1e-9, "{case}: {a} to {b}");
                    }
                    (a, b) => assert_eq!(a, b, "{case}"),
                }
            }
            let work = refedit(&mut s, &reference);
            let was = dim(&s, work[1]).p15;
            shift(&mut s, work[0], [0.0, 3.0]);
            let now = dim(&s, work[1]).p15;
            assert!(at(now, was.x, was.y + 3.0), "{case}: {was:?} to {now:?}");
        }
    }
}

/// A hatch out of the working set doesn't follow its boundary: saved where the boundary no longer
/// is, it is not associative. One that followed the boundary before it was taken out still fits it.
#[test]
fn a_faded_hatch_is_let_go_only_when_its_boundary_left_it() {
    for (before, after, linked) in [(0.0, 0.0, true), (5.0, 0.0, true), (0.0, 5.0, false), (5.0, 5.0, false)] {
        for degrees in [0.0, 30.0] {
            let mut s = session();
            let outline = made(&s.execute("rectang", &json!({ "p1": [0, 0], "p2": [10, 10] })).unwrap());
            let hatch = made(&s.execute("hatch", &json!({ "handles": [outline], "pattern": "SOLID", "associative": true })).unwrap());
            let reference = block(&mut s, &[outline, hatch], 1.0, degrees);
            let work = refedit(&mut s, &reference);
            let is_hatch = |s: &Session, h: Handle| matches!(s.doc().unwrap().entity(h).unwrap().kind, EntityKind::Hatch(_));
            let (hatch, line) = if is_hatch(&s, work[0]) { (work[0], work[1]) } else { (work[1], work[0]) };
            if before != 0.0 {
                shift(&mut s, line, [0.0, before]);
            }
            s.execute("refset", &json!({ "remove": [hatch.hex()] })).unwrap();
            if after != 0.0 {
                shift(&mut s, line, [0.0, after]);
            }
            save(&mut s);
            let h = part(&s).entities.iter().find_map(|e| if let EntityKind::Hatch(h) = &e.kind { Some(h) } else { None }).unwrap();
            assert_eq!(h.associative, linked, "moved {before}, then {after}, at {degrees}: {h:?}");
            assert_eq!(h.loops.iter().all(|l| !l.sources.is_empty()), linked);
        }
    }
}

/// Recoloring a boundary doesn't part it from a hatch out of the working set: a hatch that was
/// already away from its boundary keeps its link, though the turn rounds the boundary's points.
#[test]
fn a_recolored_boundary_does_not_let_its_faded_hatch_go() {
    for degrees in [0.0, 30.0] {
        let mut s = session();
        let outline = made(&s.execute("rectang", &json!({ "p1": [0.1, 0.2], "p2": [10.3, 10.7] })).unwrap());
        let hatch = made(&s.execute("hatch", &json!({ "handles": [outline], "pattern": "SOLID", "associative": true })).unwrap());
        let away = Handle::parse_hex(outline.as_str().unwrap()).unwrap();
        s.doc_mut().unwrap().modify_entity(away, |e| e.kind.transform(&cadcraft_engine::geom::Mat3::translate(Vec2::new(0.0, 5.0)))).unwrap();
        let reference = block(&mut s, &[outline, hatch], 1.0, degrees);
        let linked = |s: &Session| part(s).entities.iter().any(|e| matches!(&e.kind, EntityKind::Hatch(h) if h.associative));
        assert!(linked(&s));
        let work = refedit(&mut s, &reference);
        let is_hatch = |h: &Handle| matches!(s.doc().unwrap().entity(*h).unwrap().kind, EntityKind::Hatch(_));
        let (hatch, line) = if is_hatch(&work[0]) { (work[0], work[1]) } else { (work[1], work[0]) };
        s.execute("refset", &json!({ "remove": [hatch.hex()] })).unwrap();
        s.execute("properties.set", &json!({ "handles": [line.hex()], "color": "red" })).unwrap();
        save(&mut s);
        assert!(linked(&s), "at {degrees}");
    }
}
