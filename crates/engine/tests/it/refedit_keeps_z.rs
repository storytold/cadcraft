//! REFEDIT works at the heights the reference shows its block at, and REFCLOSE Save takes them back
//! into the block (#4737).

use std::sync::Arc;

use cadcraft_engine::Session;
use cadcraft_engine::doc::{Arc as CircleArc, Block, Common, Entity, EntityKind, Handle, Helix, Insert, Line, LwPolyline, RayLine, Space};
use cadcraft_engine::geom::{PolyVertex, Vec2, Vec3};
use serde_json::{Value, json};

fn line(a: (f64, f64, f64), b: (f64, f64, f64)) -> EntityKind {
    EntityKind::Line(Line { a: Vec3::new(a.0, a.1, a.2), b: Vec3::new(b.0, b.1, b.2) })
}

fn reference(block: &str, insert: Vec3, scale: Vec3) -> EntityKind {
    EntityKind::Insert(Insert { block: block.into(), insert, scale, ..Default::default() })
}

fn block(s: &mut Session, name: &str, base_z: f64, kinds: Vec<EntityKind>) {
    let d = s.doc_mut().unwrap();
    let mut b = Block::new(name);
    b.base = Vec3::new(0.0, 0.0, base_z);
    for kind in kinds {
        b.entities.push(Entity::new(d.new_handle(), kind));
    }
    d.blocks.insert(name.into(), Arc::new(b));
}

fn place(s: &mut Session, common: Common, kind: EntityKind) -> String {
    s.doc_mut().unwrap().add(&Space::Model, common, kind).unwrap().hex()
}

fn objects(s: &Session, name: &str) -> Vec<Entity> {
    s.doc().unwrap().block(name).unwrap().entities.iter().map(|e| (**e).clone()).collect()
}

/// The Z of both ends of each line in `es`.
fn line_z<'a>(es: impl IntoIterator<Item = &'a Entity>) -> Vec<(f64, f64)> {
    es.into_iter().filter_map(|e| if let EntityKind::Line(l) = &e.kind { Some((l.a.z, l.b.z)) } else { None }).collect()
}

/// The working copies of a `refedit` or `refset` result.
fn working(s: &Session, r: &Value) -> Vec<Entity> {
    let handles = r["working"].as_array().unwrap().iter().map(|h| Handle::parse_hex(h.as_str().unwrap()).unwrap());
    handles.map(|h| (**s.doc().unwrap().entity(h).unwrap()).clone()).collect()
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}

/// Block B, base Z 2, holds a line from Z 5 to Z 7; its reference at Z 10 with a Z scale of 3 draws
/// it from 10 + 3 * (5 - 2) = 19 to 25.
#[test]
fn a_raised_reference_is_edited_where_it_shows() {
    let mut s = Session::new();
    block(&mut s, "B", 2.0, vec![line((0.0, 0.0, 5.0), (4.0, 0.0, 7.0))]);
    let a = place(&mut s, Common::default(), reference("B", Vec3::new(30.0, 40.0, 10.0), Vec3::new(1.0, 1.0, 3.0)));
    let r = s.execute("refedit", &json!({ "handle": a })).unwrap();
    let shown = line_z(&working(&s, &r));
    assert!(near(shown[0].0, 19.0) && near(shown[0].1, 25.0), "{shown:?}");

    // A polyline at Z 19, where the reference shows the block's Z 5, and a line at Z 0.
    s.execute("setvar", &json!({ "name": "ELEVATION", "value": 19 })).unwrap();
    s.execute("pline", &json!({ "vertices": [[30, 45], [34, 45]] })).unwrap();
    s.execute("line", &json!({ "points": [[30, 50], [34, 50]] })).unwrap();
    s.execute("refclose", &json!({ "option": "save" })).unwrap();
    let saved = objects(&s, "B");
    let elevation = saved.iter().find_map(|e| if let EntityKind::LwPolyline(p) = &e.kind { Some(p.elevation) } else { None });
    assert!(elevation.is_some_and(|z| near(z, 5.0)), "{elevation:?}");
    let z = line_z(&saved);
    assert_eq!(z[0], (5.0, 7.0), "the line nobody edited");
    let ground = 2.0 - 10.0 / 3.0;
    assert!(near(z[1].0, ground) && near(z[1].1, ground), "{z:?}");
}

/// Up to a reference at Z 10.1 and back a height loses its last digits: an object nobody edited
/// goes back unchanged, and so do the heights of one that was only moved in plan, also through
/// REFSET.
#[test]
fn heights_nobody_edited_go_back_exactly() {
    let (z0, z1) = (0.1, 0.7);
    assert_ne!((z0 + 10.1) - 10.1, z0, "a height that shows it");
    for released in [false, true] {
        let mut s = Session::new();
        block(&mut s, "B", 0.0, vec![line((0.3, 0.0, z0), (4.0, 0.0, z1)), line((0.0, 1.0, z0), (4.0, 1.0, z1))]);
        let before = objects(&s, "B");
        let a = place(&mut s, Common::default(), reference("B", Vec3::new(30.1, 40.0, 10.1), Vec3::new(1.0, 1.0, 1.0)));
        let r = s.execute("refedit", &json!({ "handle": a })).unwrap();
        let moved = r["working"][1].clone();
        s.execute("move", &json!({ "handles": [moved], "delta": [0, 5] })).unwrap();
        if released {
            s.execute("refset", &json!({ "remove": r["working"] })).unwrap();
        }
        s.execute("refclose", &json!({ "option": "save" })).unwrap();
        let after = objects(&s, "B");
        assert_eq!(after[0], before[0], "released: {released}");
        assert_eq!(line_z(&after), vec![(z0, z1); 2], "released: {released}");
        assert_ne!(after[1], before[1], "the move is saved");
    }
}

/// The elevation of a polyline facing down is the negative of its Z. An edit that makes an object
/// store its height that way, or no longer, changes what the same number means: it isn't put back.
#[test]
fn a_height_stored_the_other_way_round_is_not_put_back() {
    let down = Vec3::new(0.0, 0.0, -1.0);
    let z = |s: &Session| {
        let es = objects(s, "B");
        let EntityKind::LwPolyline(p) = &es[0].kind else { panic!("not a polyline: {:?}", es[0].kind) };
        p.elevation * es[0].common.extrusion.z
    };
    let edit = |s: &mut Session, at: f64| {
        let a = place(s, Common::default(), reference("B", Vec3::new(0.0, 0.0, at), Vec3::new(1.0, 1.0, 1.0)));
        let r = s.execute("refedit", &json!({ "handle": a })).unwrap();
        r["working"][0].as_str().unwrap().to_string()
    };
    // An arc facing down at Z -10, shown at Z 0, becomes a polyline.
    let mut s = Session::new();
    block(&mut s, "B", 0.0, vec![EntityKind::Arc(CircleArc { center: Vec3::new(0.0, 0.0, -10.0), radius: 2.0, start: 0.0, end: 1.0 })]);
    let b = s.doc_mut().unwrap().blocks.get_mut("B").unwrap();
    let h = b.entities.iter().next().unwrap().handle;
    let mut arc = (**b.entities.get(h).unwrap()).clone();
    arc.common.extrusion = down;
    let mut store = cadcraft_engine::doc::EntityStore::new();
    store.push(arc);
    Arc::make_mut(b).entities = store;
    let w = edit(&mut s, 10.0);
    s.execute("pedit", &json!({ "handle": w, "option": "width", "width": 0.5, "convert": true })).unwrap();
    s.execute("refclose", &json!({ "option": "save" })).unwrap();
    assert!(near(z(&s), -10.0), "{}", z(&s));

    // A polyline at elevation 5, shown at 15, is turned over: it is at Z -15 then, -25 in the block.
    let mut s = Session::new();
    let vertices = vec![PolyVertex::new(Vec2::new(0.0, 0.0)), PolyVertex::new(Vec2::new(4.0, 0.0))];
    block(&mut s, "B", 0.0, vec![EntityKind::LwPolyline(LwPolyline { vertices, closed: false, const_width: 0.0, elevation: 5.0, plinegen: false })]);
    let w = edit(&mut s, 10.0);
    s.doc_mut().unwrap().modify_entity(Handle::parse_hex(&w).unwrap(), |e| e.common.extrusion = down).unwrap();
    s.execute("refclose", &json!({ "option": "save" })).unwrap();
    assert!(near(z(&s), -25.0), "{}", z(&s));
}

/// The sizes along Z that nobody changed go back exactly, as the heights do.
#[test]
fn z_sizes_nobody_edited_go_back_exactly() {
    let size = 0.7;
    assert_ne!(size * 3.0 * (1.0 / 3.0), size, "a size that shows it");
    let mut s = Session::new();
    block(&mut s, "IN", 0.0, vec![line((0.0, 0.0, 0.0), (1.0, 0.0, 0.0))]);
    let helix = EntityKind::Helix(Helix {
        center: Vec3::ZERO,
        base_radius: 1.0,
        top_radius: 1.0,
        height: size,
        turns: 3.0,
        start_angle: 0.0,
        ccw: true,
        constrain: Default::default(),
    });
    block(&mut s, "B", 0.0, vec![helix, reference("IN", Vec3::new(5.0, 0.0, 0.0), Vec3::new(1.0, 1.0, size))]);
    let a = place(&mut s, Common::default(), reference("B", Vec3::new(0.0, 0.0, 10.0), Vec3::new(1.0, 1.0, 3.0)));
    let r = s.execute("refedit", &json!({ "handle": a })).unwrap();
    s.execute("move", &json!({ "handles": r["working"], "delta": [0, 5] })).unwrap();
    s.execute("refclose", &json!({ "option": "save" })).unwrap();
    let sizes: Vec<f64> = objects(&s, "B")
        .iter()
        .map(|e| match &e.kind {
            EntityKind::Helix(h) => h.height,
            EntityKind::Insert(i) => i.scale.z,
            k => panic!("unexpected {k:?}"),
        })
        .collect();
    assert_eq!(sizes, [size, size]);
}

/// The heights of a nested reference add up, for the edited block and for its parent's objects.
#[test]
fn a_nested_reference_is_edited_at_its_height() {
    let mut s = Session::new();
    block(&mut s, "IN", 0.0, vec![line((0.0, 0.0, 1.0), (4.0, 0.0, 1.0))]);
    let inner = reference("IN", Vec3::new(0.0, 0.0, 5.0), Vec3::new(1.0, 1.0, 1.0));
    block(&mut s, "OUT", 0.0, vec![inner, line((0.0, 9.0, 2.0), (4.0, 9.0, 2.0))]);
    let a = place(&mut s, Common::default(), reference("OUT", Vec3::new(0.0, 0.0, 10.0), Vec3::new(1.0, 1.0, 2.0)));
    let r = s.execute("refedit", &json!({ "handle": a, "nested": "IN" })).unwrap();
    // 10 + 2 * (5 + 1), and 10 + 2 * 2 for the parent's line, which stands faded.
    let work = working(&s, &r);
    assert_eq!(line_z(&work), vec![(22.0, 22.0)]);
    let all = line_z(s.doc().unwrap().model.iter().map(AsRef::as_ref));
    assert!(all.contains(&(14.0, 14.0)), "{all:?}");
    s.doc_mut().unwrap().modify_entity(work[0].handle, |e| e.kind = line((0.0, 0.0, 26.0), (4.0, 0.0, 26.0))).unwrap();
    s.execute("refclose", &json!({ "option": "save" })).unwrap();
    assert_eq!(line_z(&objects(&s, "IN")), vec![(3.0, 3.0)]);
}

/// A reference with a Z scale of 0, or next to it, or in a tilted plane can't take heights back: its block is
/// edited at its own heights, and nothing is lost.
#[test]
fn heights_that_cannot_go_back_are_left_alone() {
    let tilted = Common { extrusion: Vec3::new(0.6, 0.0, 0.8), ..Common::default() };
    for (common, zs) in [(Common::default(), 0.0), (Common::default(), 1e-13), (tilted, 1.0)] {
        let mut s = Session::new();
        block(&mut s, "B", 0.0, vec![line((0.0, 0.0, 5.0), (4.0, 0.0, 7.0))]);
        let a = place(&mut s, common, reference("B", Vec3::new(30.0, 40.0, 10.0), Vec3::new(1.0, 1.0, zs)));
        let r = s.execute("refedit", &json!({ "handle": a })).unwrap();
        assert_eq!(line_z(&working(&s, &r)), vec![(5.0, 7.0)]);
        s.execute("move", &json!({ "handles": r["working"], "delta": [0, 5] })).unwrap();
        s.execute("refclose", &json!({ "option": "save" })).unwrap();
        assert_eq!(line_z(&objects(&s, "B")), vec![(5.0, 7.0)]);
    }
}

/// A ray shows the slope the reference draws it with, and an edit in plan leaves its own alone.
#[test]
fn a_ray_is_edited_at_the_slope_the_reference_shows() {
    let dir = Vec3::new(0.6, 0.0, 0.8);
    let ray = || RayLine { base: Vec3::ZERO, dir };
    let slopes = |es: &[Entity]| -> Vec<Vec3> {
        es.iter().filter_map(|e| if let EntityKind::Ray(l) | EntityKind::XLine(l) = &e.kind { Some(l.dir) } else { None }).collect()
    };
    let mut s = Session::new();
    block(&mut s, "B", 0.0, vec![EntityKind::Ray(ray()), EntityKind::XLine(ray())]);
    let a = place(&mut s, Common::default(), reference("B", Vec3::new(0.0, 0.0, 10.0), Vec3::new(2.0, 2.0, 3.0)));
    let r = s.execute("refedit", &json!({ "handle": a })).unwrap();
    let shown = slopes(&working(&s, &r));
    assert!(shown.len() == 2 && shown.iter().all(|d| near(d.z / d.x, 0.8 * 3.0 / (0.6 * 2.0))), "{shown:?}");
    s.execute("move", &json!({ "handles": r["working"], "delta": [0, 5] })).unwrap();
    // One turned to 45 degrees where it shows is 2 / 3 as steep in the block.
    let turned = Handle::parse_hex(r["working"][1].as_str().unwrap()).unwrap();
    s.doc_mut()
        .unwrap()
        .modify_entity(turned, |e| {
            if let EntityKind::XLine(l) = &mut e.kind {
                l.dir = Vec3::new(1.0, 0.0, 1.0).normalized();
            }
        })
        .unwrap();
    s.execute("refclose", &json!({ "option": "save" })).unwrap();
    let saved = slopes(&objects(&s, "B"));
    assert_eq!(saved[0], dir, "nobody turned it");
    assert!(near(saved[1].z / saved[1].x, 2.0 / 3.0), "{saved:?}");
}

/// A steep ray through a very small reference still has a direction, the one the reference shows.
#[test]
fn a_ray_through_a_very_small_reference_keeps_a_direction() {
    let dir = Vec3::new(1e-4, 0.0, 1.0).normalized();
    let mut s = Session::new();
    block(&mut s, "B", 0.0, vec![EntityKind::Ray(RayLine { base: Vec3::ZERO, dir })]);
    let a = place(&mut s, Common::default(), reference("B", Vec3::ZERO, Vec3::new(2e-6, 2e-6, 2e-12)));
    let r = s.execute("refedit", &json!({ "handle": a })).unwrap();
    let shown = working(&s, &r);
    let EntityKind::Ray(l) = &shown[0].kind else { panic!("not a ray") };
    assert!(near(l.dir.len(), 1.0) && near(l.dir.z / l.dir.x, 0.01), "{:?}", l.dir);
}

/// A dimension is linked to the copy of its line during the edit. One nobody edited goes back exactly
/// all the same, with its links.
#[test]
fn a_linked_dimension_nobody_edited_goes_back_exactly() {
    let mut s = Session::new();
    s.execute("line", &json!({ "points": [[0.1, 0.7], [20.3, 0.7]] })).unwrap();
    s.execute("dimaligned", &json!({ "p1": [0.1, 0.7], "p2": [20.3, 0.7], "at": [10, 5.3] })).unwrap();
    let handles: Vec<String> = s.doc().unwrap().model.iter().map(|e| e.handle.hex()).collect();
    s.execute("block", &json!({ "name": "B", "base": [0, 0], "handles": handles, "keep": "delete" })).unwrap();
    let before = objects(&s, "B");
    assert!(before.iter().any(|e| matches!(&e.kind, EntityKind::Dimension(d) if d.assoc.len() == 2)), "{before:?}");
    let a = place(&mut s, Common::default(), reference("B", Vec3::new(0.3, 7.1, 10.0), Vec3::new(3.0, 3.0, 3.0)));
    for out in [false, true] {
        let r = s.execute("refedit", &json!({ "handle": a })).unwrap();
        if out {
            s.execute("refset", &json!({ "remove": r["working"] })).unwrap();
        }
        s.execute("refclose", &json!({ "option": "save" })).unwrap();
        assert_eq!(objects(&s, "B"), before, "taken out: {out}");
    }
}

/// Finite heights can overflow on their way into the block. Neither REFCLOSE Save nor REFSET
/// Remove takes them, for an edited object or a new one, and the edit goes on as it was.
#[test]
fn heights_that_overflow_in_the_block_are_refused() {
    for new in [false, true] {
        let mut s = Session::new();
        block(&mut s, "B", 0.0, vec![line((0.0, 0.0, 0.0), (4.0, 0.0, 0.0))]);
        let a = place(&mut s, Common::default(), reference("B", Vec3::ZERO, Vec3::new(1.0, 1.0, 1e-10)));
        let r = s.execute("refedit", &json!({ "handle": a })).unwrap();
        let high = line((0.0, 0.0, 1e300), (4.0, 0.0, 1e300));
        let work = r["working"][0].as_str().unwrap().to_string();
        if new {
            s.execute("line", &json!({ "points": [[0, 9], [4, 9]] })).unwrap();
            let drawn = s.doc().unwrap().refedit.as_ref().unwrap().items.last().unwrap().copy;
            assert_ne!(drawn.hex(), work);
            s.doc_mut().unwrap().modify_entity(drawn, |e| e.kind = high).unwrap();
        } else {
            s.doc_mut().unwrap().modify_entity(Handle::parse_hex(&work).unwrap(), |e| e.kind = high).unwrap();
        }
        let state = |s: &Session| {
            let d = s.doc().unwrap();
            (format!("{:?}", d.refedit), d.model.iter().map(|e| (**e).clone()).collect::<Vec<_>>(), objects(s, "B"))
        };
        let before = state(&s);
        let mut refused = vec![("refclose", json!({ "option": "save" }))];
        if !new {
            refused.push(("refset", json!({ "remove": [work] })));
        }
        for (cmd, p) in refused {
            let e = s.execute(cmd, &p).unwrap_err().to_string();
            assert!(e.contains("too large") && e.contains("the edit stays open"), "{cmd}: {e}");
            assert!(state(&s) == before, "{cmd}, new: {new}");
        }
        s.execute("refclose", &json!({ "option": "discard" })).unwrap();
        assert_eq!(line_z(&objects(&s, "B")), vec![(0.0, 0.0)]);
    }
}
