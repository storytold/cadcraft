//! EXPLODE of a block reference and an exploded INSERT give the pieces new handles: associative
//! dimensions and hatches follow the pieces, not the objects those were made from (#4798).

use cadcraft_engine::Session;
use cadcraft_engine::assoc::{def_point, snap_point};
use cadcraft_engine::doc::{Dimension, EntityKind, Handle, Hatch};
use serde_json::{Value, json};

use crate::temp_dir::TempDir;

fn session() -> Session {
    crate::refedit_xref::hooks();
    let mut s = Session::new();
    s.new_drawing(true);
    s
}

fn run(s: &mut Session, cmd: &str, params: Value) -> Value {
    s.execute(cmd, &params).unwrap()
}

fn line(s: &mut Session, a: [f64; 2], b: [f64; 2]) -> Value {
    run(s, "line", json!({ "points": [a, b] }))["handles"][0].clone()
}

/// The four sides of a 10 by 10 square with a corner at the origin.
fn square(s: &mut Session) -> Vec<Value> {
    let corners = [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0], [0.0, 0.0]];
    corners.windows(2).map(|c| line(s, c[0], c[1])).collect()
}

/// A hatched square with a dimension along its top: hatch and dimension, then the sides.
fn drawn(s: &mut Session) -> Vec<Value> {
    let sides = square(s);
    let hatch = run(s, "hatch", json!({ "points": [[5, 5]] }))["handle"].clone();
    let dim = run(s, "dimaligned", json!({ "p1": [0, 10], "p2": [10, 10], "at": [5, 13] }))["handle"].clone();
    [hatch, dim].into_iter().chain(sides).collect()
}

fn hatches(s: &Session) -> Vec<&Hatch> {
    s.doc().unwrap().model.iter().filter_map(|e| if let EntityKind::Hatch(h) = &e.kind { Some(h) } else { None }).collect()
}

fn dimensions(s: &Session) -> Vec<&Dimension> {
    s.doc().unwrap().model.iter().filter_map(|e| if let EntityKind::Dimension(d) = &e.kind { Some(d) } else { None }).collect()
}

fn sources(h: &Hatch) -> Vec<Handle> {
    h.loops.iter().flat_map(|l| l.sources.iter().copied()).collect()
}

fn hex(hs: impl IntoIterator<Item = Handle>) -> Vec<String> {
    hs.into_iter().map(|h| h.hex()).collect()
}

/// Lowest corner of a hatch's area.
fn corner(h: &Hatch) -> [f64; 2] {
    let low = |v: &dyn Fn(&cadcraft_engine::geom::PolyVertex) -> f64| h.loops.iter().flat_map(|l| &l.vertices).map(v).fold(f64::MAX, f64::min);
    [low(&|v| v.p.x), low(&|v| v.p.y)]
}

fn near(a: [f64; 2], b: [f64; 2]) -> bool {
    a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-6)
}

/// Every attached point of a dimension is where its object has it.
fn assert_attached(s: &Session, dm: &Dimension, points: &[&str], what: &str) {
    assert_eq!(dm.assoc.iter().map(|a| a.point.as_str()).collect::<Vec<_>>(), points, "{what}: the attached points");
    for a in &dm.assoc {
        let on = snap_point(s.doc().unwrap(), a).unwrap_or_else(|| panic!("{what}: {} names no object", a.point));
        assert!(on.dist(def_point(dm, &a.point).unwrap().xy()) < 1e-6, "{what}: {} is off its object", a.point);
    }
}

/// Block PART of `handles`, a reference to it at `at`, exploded with `cmd`.
fn exploded(s: &mut Session, handles: &[Value], at: [f64; 2], scale: Value, rotation: f64, cmd: &str) {
    run(s, "block", json!({ "name": "PART", "handles": handles, "base": [0, 0], "keep": "delete" }));
    run(s, "insert", json!({ "name": "PART", "at": at, "scale": scale, "rotation": rotation }));
    let reference = s.doc().unwrap().model.iter().last().unwrap().handle;
    run(s, cmd, json!({ "handles": [reference.hex()] }));
}

#[test]
fn an_exploded_file_stays_with_its_own_lines() {
    let dir = TempDir::new("explode-links");
    let path = dir.path_str("part.dxf");
    let mut file = session();
    drawn(&mut file);
    run(&mut file, "saveas", json!({ "path": path }));

    let mut s = session();
    // The same handles as in the file, at the same place.
    let own = square(&mut s);
    run(&mut s, "insert", json!({ "file": path, "at": [0, 0], "explode": true }));
    let inserted = hex(sources(hatches(&s)[0]));
    assert_eq!(inserted.len(), 4, "the hatch is still linked");
    assert_attached(&s, dimensions(&s)[0], &["p13", "p14"], "inserted");

    run(&mut s, "move", json!({ "handles": own, "from": [0, 0], "to": [3, 3] }));
    assert!(near(corner(hatches(&s)[0]), [0.0, 0.0]), "it doesn't follow the drawing's own square");
    run(&mut s, "move", json!({ "handles": inserted, "from": [0, 0], "to": [-5, -5] }));
    assert!(near(corner(hatches(&s)[0]), [-5.0, -5.0]), "it follows the inserted lines");
    let p13 = dimensions(&s)[0].p13;
    assert!(near([p13.x, p13.y], [-5.0, 5.0]), "and so does the dimension, {p13:?}");
}

#[test]
fn an_inserted_file_keeps_its_links_in_the_block() {
    let dir = TempDir::new("insert-links");
    let path = dir.path_str("part.dxf");
    let mut file = session();
    let objects = drawn(&mut file);
    // In the file's model space and in a block of the file.
    run(&mut file, "block", json!({ "name": "INNER", "handles": objects, "base": [0, 0], "keep": "retain" }));
    run(&mut file, "insert", json!({ "name": "INNER", "at": [50, 0] }));
    run(&mut file, "saveas", json!({ "path": path }));

    let mut s = session();
    square(&mut s);
    run(&mut s, "insert", json!({ "name": "OUTER", "file": path, "at": [0, 0] }));
    for name in ["OUTER", "INNER"] {
        let b = s.doc().unwrap().block(name).unwrap();
        let mut links = Vec::new();
        for e in b.entities.iter() {
            match &e.kind {
                EntityKind::Hatch(h) => links.extend(sources(h)),
                EntityKind::Dimension(dm) => links.extend(dm.assoc.iter().map(|a| a.handle)),
                _ => {}
            }
        }
        assert_eq!(links.len(), 6, "{name}: four sides and two ends");
        assert!(links.iter().all(|h| b.entities.get(*h).is_some_and(|e| matches!(e.kind, EntityKind::Line(_)))), "{name}: its own lines");
    }
}

#[test]
fn exploded_pieces_follow_each_other() {
    for cmd in ["explode", "burst"] {
        let mut s = session();
        let objects = drawn(&mut s);
        exploded(&mut s, &objects, [20.0, 0.0], json!(1), 0.0, cmd);
        assert_attached(&s, dimensions(&s)[0], &["p13", "p14"], cmd);
        let sides = hex(sources(hatches(&s)[0]));
        assert_eq!(sides.len(), 4, "{cmd}: the hatch is still linked");
        run(&mut s, "move", json!({ "handles": sides, "from": [0, 0], "to": [0, 7] }));
        assert!(near(corner(hatches(&s)[0]), [20.0, 7.0]), "{cmd}: the hatch moved along");
        let p14 = dimensions(&s)[0].p14;
        assert!(near([p14.x, p14.y], [30.0, 17.0]), "{cmd}: the dimension moved along, {p14:?}");
    }
}

#[test]
fn pieces_let_go_of_objects_that_are_not_in_the_block() {
    let mut s = session();
    let mut objects = drawn(&mut s);
    // Without the left side: the hatch isn't closed, and the dimension keeps the top line.
    objects.pop();
    exploded(&mut s, &objects, [20.0, 0.0], json!(1), 0.0, "explode");
    let h = hatches(&s)[0];
    assert!(!h.associative && sources(h).is_empty());
    let d = s.doc().unwrap();
    assert!(dimensions(&s)[0].assoc.iter().all(|a| d.entity(a.handle).is_some()));
}

#[test]
fn a_turned_mirrored_or_stretched_reference_keeps_the_points_on_the_pieces() {
    let near_origin = [100.0, 0.0];
    // Map coordinates: small objects, a long way from the origin.
    let far = [500_000.0, 5_500_000.0];
    for (at, scale, rotation) in [
        (far, json!(0.1), 90.0),
        (far, json!([-0.1, 0.1]), 30.0),
        (near_origin, json!(2), 0.0),
        (near_origin, json!(1), 90.0),
        (near_origin, json!([-1, 1]), 30.0),
        (near_origin, json!([2, 1]), 0.0),
        (near_origin, json!([-2, 1]), 0.0),
    ] {
        let what = format!("at {at:?}, scale {scale}, rotation {rotation}");
        let mut s = session();
        let circle = run(&mut s, "circle", json!({ "center": [0, 0], "radius": 5 }))["handle"].clone();
        let hatch = run(&mut s, "hatch", json!({ "points": [[0, 0]] }))["handle"].clone();
        let radius = run(&mut s, "dimradius", json!({ "handle": circle, "at": [8, 3] }))["handle"].clone();
        let arc = run(&mut s, "arc", json!({ "p1": [30, 0], "p2": [35, 5], "p3": [30, 10] }))["handle"].clone();
        let across = run(&mut s, "dimaligned", json!({ "p1": [30, 0], "p2": [30, 10], "at": [25, 5] }))["handle"].clone();
        exploded(&mut s, &[circle, hatch, radius, arc, across], at, scale.clone(), rotation, "explode");

        let stretched = scale == json!([2, 1]) || scale == json!([-2, 1]);
        let dims = dimensions(&s);
        // The circle of a stretched reference is an ellipse: only its centre is still a point of it.
        assert_attached(&s, dims[0], if stretched { &["defpt"] } else { &["defpt", "p15"] }, &format!("radius, {what}"));
        assert_attached(&s, dims[1], &["p13", "p14"], &format!("arc, {what}"));
        let d = s.doc().unwrap();
        let bounds = sources(hatches(&s)[0]);
        assert!(bounds.iter().all(|h| d.entity(*h).is_some()), "{what}: the hatch names nothing else");
        // A stretched circle, or a small one that is turned, doesn't pass the check of a new hatch.
        if at == near_origin && !stretched {
            assert_eq!(bounds.len(), 1, "{what}: the hatch is still linked to its circle");
        }
    }
}

#[test]
fn each_item_of_an_exploded_array_has_its_own_links() {
    let mut s = session();
    let objects = drawn(&mut s);
    // The array's source block takes the objects of PART, whose links name each other, as in a
    // file from a program that links them there.
    run(&mut s, "block", json!({ "name": "PART", "handles": objects, "base": [0, 0], "keep": "retain" }));
    let array = run(&mut s, "arrayrect", json!({ "handles": objects, "rows": 1, "cols": 3, "colSpacing": 20 }))["handle"].clone();
    let d = s.doc_mut().unwrap();
    let part = d.block("PART").unwrap().entities.clone();
    let source = d.blocks.values().find_map(|b| b.array.as_ref()).unwrap().source.clone();
    std::sync::Arc::make_mut(d.blocks.get_mut(&source).unwrap()).entities = part;
    run(&mut s, "explode", json!({ "handles": [array] }));

    let mut named = std::collections::HashSet::new();
    assert_eq!(hatches(&s).len(), 3);
    for h in hatches(&s) {
        assert_eq!(sources(h).len(), 4, "still linked");
        assert!(sources(h).into_iter().all(|src| named.insert(src)), "a line bounds one hatch");
    }
    for dm in dimensions(&s) {
        assert_attached(&s, dm, &["p13", "p14"], "item");
    }
}

#[test]
fn hatches_past_the_check_limit_are_reported() {
    let mut s = session();
    let sides = square(&mut s);
    let hatch = run(&mut s, "hatch", json!({ "points": [[5, 5]] }))["handle"].clone();
    let objects: Vec<Value> = [hatch].into_iter().chain(sides).collect();
    run(&mut s, "block", json!({ "name": "PART", "handles": objects, "base": [0, 0], "keep": "retain" }));
    let array = run(&mut s, "arrayrect", json!({ "handles": objects, "rows": 1, "cols": 1001, "colSpacing": 20 }))["handle"].clone();
    let d = s.doc_mut().unwrap();
    let part = d.block("PART").unwrap().entities.clone();
    let source = d.blocks.values().find_map(|b| b.array.as_ref()).unwrap().source.clone();
    std::sync::Arc::make_mut(d.blocks.get_mut(&source).unwrap()).entities = part;
    run(&mut s, "explode", json!({ "handles": [array] }));

    assert_eq!(hatches(&s).len(), 1001);
    assert_eq!(hatches(&s).iter().filter(|h| h.associative).count(), 1000, "the first 1000 keep their links");
    let said = s.log.iter().filter(|m| m.contains("1 new associative hatches past the first 1000")).count();
    assert_eq!(said, 1, "{:?}", s.log.iter().rev().take(3).collect::<Vec<_>>());
}
