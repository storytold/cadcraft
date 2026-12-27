//! EXPLODE of a block reference leaves its objects at the heights the reference draws them at:
//! the Z of the insertion point, of the block's base point and the Z scale all count.

use std::sync::Arc;

use cadcraft_engine::Session;
use cadcraft_engine::doc::{Block, Circle, Entity, EntityKind, Handle, Hatch, Helix, Insert, Line, LwPolyline};
use cadcraft_engine::geom::{Mat3, PolyVertex, Vec2, Vec3};
use serde_json::json;

fn block(s: &mut Session, name: &str, base: Vec3, kinds: Vec<EntityKind>) {
    let d = s.doc_mut().unwrap();
    let mut b = Block::new(name);
    b.base = base;
    for kind in kinds {
        let mut e = Entity::new(d.new_handle(), kind);
        e.common.thickness = 1.5;
        b.entities.push(e);
    }
    d.blocks.insert(name.into(), Arc::new(b));
}

fn reference(block: &str, insert: Vec3, scale: Vec3, rotation: f64) -> EntityKind {
    EntityKind::Insert(Insert { block: block.into(), insert, scale, rotation, ..Default::default() })
}

/// Block A, base (1,2,2): a sloped line and a circle, both with a thickness.
fn block_a(s: &mut Session) {
    let line = EntityKind::Line(Line { a: Vec3::new(1.0, 2.0, 5.0), b: Vec3::new(4.0, 2.0, 7.0) });
    let circle = EntityKind::Circle(Circle { center: Vec3::new(3.0, 3.0, -4.0), radius: 1.0 });
    block(s, "A", Vec3::new(1.0, 2.0, 2.0), vec![line, circle]);
}

fn cloned<'a>(es: impl Iterator<Item = &'a Arc<Entity>>) -> Vec<Entity> {
    es.map(|e| (**e).clone()).collect()
}

/// Points of `es` and of what the references among them draw, in the drawing: `m` places them in
/// plan and `z0 + zs * z` in height. The top of a line's or circle's thickness is one of them.
fn points(s: &Session, es: &[Entity], m: &Mat3, (z0, zs): (f64, f64), out: &mut Vec<Vec3>) {
    let mut add = |p: Vec3| out.push(m.apply(p.xy()).to3(z0 + zs * p.z));
    for e in es {
        let up = Vec3::new(0.0, 0.0, e.common.thickness);
        match &e.kind {
            EntityKind::Line(l) => [l.a, l.b, l.a + up].into_iter().for_each(&mut add),
            EntityKind::Circle(c) => [c.center, c.center + up].into_iter().for_each(&mut add),
            EntityKind::Ellipse(c) => [c.center, c.center + up].into_iter().for_each(&mut add),
            EntityKind::Helix(h) => [h.start_point(), h.end_point()].into_iter().for_each(&mut add),
            _ => {}
        }
    }
    for e in es {
        if let EntityKind::Insert(i) = &e.kind {
            let b = s.doc().unwrap().block(&i.block).unwrap();
            let mm = m.then_before(i.transform(b.base.xy()));
            let f = zs * i.scale.z;
            points(s, &cloned(b.entities.iter()), &mm, (z0 + zs * i.insert.z - f * b.base.z, f), out);
        }
    }
}

fn drawn(s: &Session) -> Vec<Vec3> {
    let mut out = Vec::new();
    points(s, &cloned(s.doc().unwrap().model.iter()), &Mat3::IDENTITY, (0.0, 1.0), &mut out);
    out
}

fn assert_same(before: &[Vec3], after: &[Vec3]) {
    let within = |a: &[Vec3], b: &[Vec3]| a.iter().all(|p| b.iter().any(|q| (p.x - q.x).abs() + (p.y - q.y).abs() + (p.z - q.z).abs() < 1e-9));
    assert!(!before.is_empty() && before.len() == after.len(), "{before:?}\n{after:?}");
    assert!(within(before, after) && within(after, before), "{before:?}\n{after:?}");
}

fn references(s: &Session) -> Vec<String> {
    s.doc().unwrap().model.iter().filter(|e| matches!(e.kind, EntityKind::Insert(_))).map(|e| e.handle.hex()).collect()
}

/// EXPLODE every reference, level by level: what is drawn never moves.
fn explode_all(s: &mut Session) {
    let before = drawn(s);
    for _ in 0..4 {
        let hs = references(s);
        if hs.is_empty() {
            return;
        }
        s.execute("explode", &json!({ "handles": hs })).unwrap();
        assert_same(&before, &drawn(s));
    }
    panic!("references left: {:?}", references(s));
}

fn line_z(s: &Session) -> Vec<(f64, f64)> {
    s.doc().unwrap().model.iter().filter_map(|e| if let EntityKind::Line(l) = &e.kind { Some((l.a.z, l.b.z)) } else { None }).collect()
}

#[test]
fn a_raised_reference_explodes_at_its_height() {
    let mut s = Session::new();
    block_a(&mut s);
    s.add_entity(reference("A", Vec3::new(30.0, 40.0, 10.0), Vec3::new(1.0, 1.0, 1.0), 0.5)).unwrap();
    explode_all(&mut s);
    // 10 + (5 - 2) and 10 + (7 - 2).
    assert_eq!(line_z(&s), vec![(13.0, 15.0)]);
}

#[test]
fn z_scale_and_mirroring_explode_as_drawn() {
    // Its own Z scale; mirrored in X; turned over in Z; X and Y scales that differ (the circle
    // becomes an ellipse).
    for scale in [Vec3::new(2.0, 2.0, 3.0), Vec3::new(-1.0, 1.0, 1.0), Vec3::new(1.0, 1.0, -2.0), Vec3::new(2.0, 0.5, 3.0)] {
        let mut s = Session::new();
        block_a(&mut s);
        s.add_entity(reference("A", Vec3::new(30.0, 40.0, 10.0), scale, 0.5)).unwrap();
        explode_all(&mut s);
    }
}

#[test]
fn nested_references_and_helices_explode_as_drawn() {
    for scale in [Vec3::new(2.0, 2.0, 3.0), Vec3::new(-2.0, 2.0, 0.5)] {
        let mut s = Session::new();
        block_a(&mut s);
        let helix = Helix {
            center: Vec3::new(1.0, 1.0, 6.0),
            base_radius: 2.0,
            top_radius: 1.0,
            height: 5.0,
            turns: 2.25,
            start_angle: 0.0,
            ccw: true,
            constrain: Default::default(),
        };
        let inner = reference("A", Vec3::new(5.0, 6.0, 7.0), Vec3::new(1.0, 1.0, 2.0), 0.25);
        block(&mut s, "B", Vec3::new(0.0, 1.0, -3.0), vec![inner, EntityKind::Helix(helix)]);
        s.add_entity(reference("B", Vec3::new(30.0, 40.0, 10.0), scale, 0.5)).unwrap();
        explode_all(&mut s);
    }
}

#[test]
fn burst_and_an_exploded_insert_keep_the_heights_too() {
    let mut s = Session::new();
    block_a(&mut s);
    let h = s.add_entity(reference("A", Vec3::new(30.0, 40.0, 10.0), Vec3::new(1.0, 1.0, 1.0), 0.0)).unwrap();
    s.execute("burst", &json!({ "handles": [h.hex()] })).unwrap();
    assert_eq!(line_z(&s), vec![(13.0, 15.0)]);

    // INSERT puts the block's base point, at Z 2, at Z 0.
    let mut s = Session::new();
    block_a(&mut s);
    s.execute("insert", &json!({ "name": "A", "at": [30, 40], "explode": true })).unwrap();
    assert_eq!(line_z(&s), vec![(3.0, 5.0)]);
}

#[test]
fn a_raised_array_explodes_with_its_levels() {
    let mut s = Session::new();
    let line = EntityKind::Line(Line { a: Vec3::new(0.0, 0.0, 5.0), b: Vec3::new(1.0, 0.0, 7.0) });
    let h = s.add_entity(line).unwrap();
    let p = json!({
        "handles": [h.hex()], "rows": 1, "cols": 2, "rowSpacing": 4, "colSpacing": 3, "levels": 2, "levelSpacing": 10, "associative": true
    });
    let r = s.execute("arrayrect", &p).unwrap();
    let a = Handle::parse_hex(r["handle"].as_str().unwrap()).unwrap();
    let raise = |e: &mut Entity| {
        if let EntityKind::Insert(i) = &mut e.kind {
            i.insert.z = 100.0;
        }
    };
    s.doc_mut().unwrap().modify_entity(a, raise).unwrap();
    explode_all(&mut s);
    let mut z = line_z(&s);
    z.sort_by(|a, b| a.0.total_cmp(&b.0));
    assert_eq!(z, vec![(105.0, 107.0), (105.0, 107.0), (115.0, 117.0), (115.0, 117.0)]);
}

/// A polyline or hatch facing down has its elevation along -Z: elevation 5 is at Z -5, which the
/// reference draws at 10 + 3 * (-5 - 2) = -11.
#[test]
fn pieces_facing_down_explode_at_their_world_height() {
    let vertices = vec![PolyVertex::new(Vec2::new(0.0, 0.0)), PolyVertex::with_bulge(Vec2::new(4.0, 0.0), 1.0), PolyVertex::new(Vec2::new(4.0, 2.0))];
    let hatch: Hatch = serde_json::from_value(json!({
        "pattern": "SOLID", "solid": true, "loops": [{ "vertices": &vertices, "outer": true }], "elevation": 5.0
    }))
    .unwrap();
    let polyline = LwPolyline { vertices, closed: false, const_width: 0.0, elevation: 5.0, plinegen: false };
    // With X and Y scales that differ the polyline comes out as lines and elliptical arcs, whose
    // points are in world coordinates.
    for (scale, pieces) in [(Vec3::new(2.0, 2.0, 3.0), 2), (Vec3::new(2.0, 0.5, 3.0), 3)] {
        let mut s = Session::new();
        let mut b = Block::new("D");
        b.base = Vec3::new(0.0, 0.0, 2.0);
        for kind in [EntityKind::LwPolyline(polyline.clone()), EntityKind::Hatch(hatch.clone())] {
            let mut e = Entity::new(s.doc_mut().unwrap().new_handle(), kind);
            e.common.extrusion = Vec3::new(0.0, 0.0, -1.0);
            b.entities.push(e);
        }
        s.doc_mut().unwrap().blocks.insert("D".into(), Arc::new(b));
        let h = s.add_entity(reference("D", Vec3::new(30.0, 40.0, 10.0), scale, 0.0)).unwrap();
        s.execute("explode", &json!({ "handles": [h.hex()] })).unwrap();
        let mut z = Vec::new();
        for e in s.doc().unwrap().model.iter() {
            match &e.kind {
                EntityKind::LwPolyline(p) => z.push(p.elevation * e.common.extrusion.z),
                EntityKind::Hatch(h) => z.push(h.elevation * e.common.extrusion.z),
                EntityKind::Line(l) => z.extend([l.a.z, l.b.z]),
                EntityKind::Ellipse(el) => z.push(el.center.z),
                k => panic!("unexpected piece {k:?}"),
            }
        }
        assert_eq!(s.doc().unwrap().model.iter().count(), pieces);
        assert!(z.iter().all(|z| (z + 11.0).abs() < 1e-9), "{scale:?}: {z:?}");
    }
}

/// An array reference in a mirrored or tilted plane leaves the heights of its source objects
/// alone, the Z of its rows included.
#[test]
fn an_array_out_of_plan_leaves_the_heights_alone() {
    for normal in [Vec3::new(0.0, 0.0, -1.0), Vec3::new(0.6, 0.0, 0.8)] {
        let mut s = Session::new();
        let line = EntityKind::Line(Line { a: Vec3::new(0.0, 0.0, 5.0), b: Vec3::new(1.0, 0.0, 7.0) });
        let h = s.add_entity(line).unwrap();
        let p = json!({ "handles": [h.hex()], "rows": 2, "cols": 1, "rowSpacing": 4, "rowElevation": 10, "associative": true });
        let r = s.execute("arrayrect", &p).unwrap();
        let a = Handle::parse_hex(r["handle"].as_str().unwrap()).unwrap();
        s.doc_mut().unwrap().modify_entity(a, |e| e.common.extrusion = normal).unwrap();
        s.execute("explode", &json!({ "handles": [a.hex()] })).unwrap();
        assert_eq!(line_z(&s), vec![(5.0, 7.0); 2], "{normal:?}");
    }
}
