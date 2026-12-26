//! NCOPY copies an object of a block reference at the height the reference draws it at: the Z of
//! the insertion point, of the block's base point and the Z scale all count, at every nesting level.

use std::sync::Arc;

use cadcraft_engine::Session;
use cadcraft_engine::doc::{Block, Circle, Entity, EntityKind, Handle, Helix, Insert, Line, LwPolyline};
use cadcraft_engine::geom::{PolyVertex, Vec2, Vec3};
use serde_json::{Value, json};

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

fn reference(block: &str, insert: Vec3, z_scale: f64) -> EntityKind {
    EntityKind::Insert(Insert { block: block.into(), insert, scale: Vec3::new(1.0, 1.0, z_scale), ..Default::default() })
}

/// Block A, base Z 2: a sloped line from Z 5 to Z 7 and a circle at Z -4.
fn block_a(s: &mut Session) {
    let line = EntityKind::Line(Line { a: Vec3::new(0.0, 0.0, 5.0), b: Vec3::new(4.0, 0.0, 7.0) });
    let circle = EntityKind::Circle(Circle { center: Vec3::new(2.0, 5.0, -4.0), radius: 1.0 });
    block(s, "A", Vec3::new(0.0, 0.0, 2.0), vec![line, circle]);
}

fn copies(s: &Session, r: &Value) -> Vec<Entity> {
    let handle = |v: &Value| Handle::parse_hex(v.as_str().unwrap()).unwrap();
    r["handles"].as_array().unwrap().iter().map(|v| (**s.doc().unwrap().entity(handle(v)).unwrap()).clone()).collect()
}

fn heights(e: &Entity) -> Vec<f64> {
    match &e.kind {
        EntityKind::Line(l) => vec![l.a.z, l.b.z],
        EntityKind::Circle(c) => vec![c.center.z],
        EntityKind::Helix(h) => vec![h.center.z, h.height],
        k => panic!("unexpected {}", k.type_name()),
    }
}

#[test]
fn a_raised_reference_gives_copies_at_its_height() {
    let mut s = Session::new();
    block_a(&mut s);
    let h = s.add_entity(reference("A", Vec3::new(30.0, 40.0, 10.0), 1.0)).unwrap();
    let r = s.execute("ncopy", &json!({ "handle": h.hex(), "delta": [100, 0] })).unwrap();
    // 10 + (5 - 2), 10 + (7 - 2) and 10 + (-4 - 2).
    assert_eq!(copies(&s, &r).iter().map(heights).collect::<Vec<_>>(), vec![vec![13.0, 15.0], vec![4.0]]);
}

#[test]
fn a_picked_object_is_copied_at_its_height_from_the_command_line() {
    let mut s = Session::new();
    s.settings.osmode = 0;
    block_a(&mut s);
    s.add_entity(reference("A", Vec3::new(30.0, 40.0, 10.0), 1.0)).unwrap();
    s.script("NCOPY *32,40\n\n0,0\n0,50\n").unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    let last = s.doc().unwrap().model.iter().last().unwrap().clone();
    assert!(matches!(&last.kind, EntityKind::Line(l) if (l.a.y - 90.0).abs() < 1e-9));
    assert_eq!(heights(&last), vec![13.0, 15.0]);
}

#[test]
fn nested_references_and_z_scales_add_up() {
    let mut s = Session::new();
    block_a(&mut s);
    let helix = Helix {
        center: Vec3::new(1.0, 1.0, 6.0),
        base_radius: 2.0,
        top_radius: 1.0,
        height: 5.0,
        turns: 2.0,
        start_angle: 0.0,
        ccw: true,
        constrain: Default::default(),
    };
    block(&mut s, "B", Vec3::new(0.0, 0.0, -3.0), vec![reference("A", Vec3::new(5.0, 6.0, 7.0), 2.0), EntityKind::Helix(helix)]);
    let h = s.add_entity(reference("B", Vec3::new(30.0, 40.0, 10.0), 3.0)).unwrap();
    let r = s.execute("ncopy", &json!({ "handle": h.hex() })).unwrap();
    let got = copies(&s, &r);
    // In B, A's objects are at 7 + 2 (z - 2); in the drawing, B's are at 10 + 3 (z + 3).
    assert_eq!(got.iter().map(heights).collect::<Vec<_>>(), vec![vec![58.0, 70.0], vec![4.0], vec![37.0, 15.0]]);
    // A thickness is a size along Z too: 1.5 times 2 and 3, and 1.5 times 3.
    assert_eq!(got.iter().map(|e| e.common.thickness).collect::<Vec<_>>(), vec![9.0, 9.0, 4.5]);
}

/// A polyline facing down has its elevation along -Z: elevation 5 is at Z -5, copied to
/// 10 + 3 * (-5 - 2) = -11.
#[test]
fn a_polyline_facing_down_is_copied_at_its_world_height() {
    let mut s = Session::new();
    let vertices = vec![PolyVertex::new(Vec2::new(0.0, 0.0)), PolyVertex::new(Vec2::new(4.0, 0.0))];
    let mut e = Entity::new(
        s.doc_mut().unwrap().new_handle(),
        EntityKind::LwPolyline(LwPolyline { vertices, closed: false, const_width: 0.0, elevation: 5.0, plinegen: false }),
    );
    e.common.extrusion = Vec3::new(0.0, 0.0, -1.0);
    let mut b = Block::new("D");
    b.base = Vec3::new(0.0, 0.0, 2.0);
    b.entities.push(e);
    s.doc_mut().unwrap().blocks.insert("D".into(), Arc::new(b));
    let h = s.add_entity(reference("D", Vec3::new(30.0, 40.0, 10.0), 3.0)).unwrap();
    let r = s.execute("ncopy", &json!({ "handle": h.hex() })).unwrap();
    let got = copies(&s, &r);
    let [copy] = got.as_slice() else { panic!("{got:?}") };
    assert!(copy.common.extrusion.z < 0.0);
    assert!(matches!(&copy.kind, EntityKind::LwPolyline(p) if (p.elevation - 11.0).abs() < 1e-9), "{copy:?}");
}
