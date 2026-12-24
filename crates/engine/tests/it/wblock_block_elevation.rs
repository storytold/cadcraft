//! WBLOCK of a block whose base point has an elevation, then INSERT of the file: the geometry
//! lands where a reference to the block itself puts it, in Z too (#4423).

use std::sync::Arc;

use cadcraft_engine::Session;
use cadcraft_engine::doc::geom::Vec3;
use cadcraft_engine::doc::{Block, Drawing, Entity, EntityKind, Insert, Line};
use serde_json::{Value, json};

use crate::temp_dir::TempDir;

fn define(d: &mut Drawing, name: &str, base: Vec3, kind: EntityKind) {
    let mut b = Block::new(name);
    b.base = base;
    let h = d.new_handle();
    b.entities.push(Entity::new(h, kind));
    d.blocks.insert(name.into(), Arc::new(b));
}

/// A drawing with the block INNER, a sloped line from its raised base point, and the block OUTER,
/// a raised, turned and scaled reference to INNER.
fn drawing() -> Session {
    crate::refedit_xref::hooks();
    cadcraft_io::dwg_worker::allow_in_process();
    let mut s = Session::new();
    s.new_drawing(true);
    let d = s.doc_mut().unwrap();
    let base = Vec3::new(10.0, 20.0, 5.0);
    define(d, "INNER", base, EntityKind::Line(Line { a: base, b: Vec3::new(14.0, 20.0, 7.0) }));
    let inner = Insert {
        block: "INNER".into(),
        insert: Vec3::new(6.0, 8.0, 4.0),
        scale: Vec3::new(2.0, 2.0, 2.0),
        rotation: 30f64.to_radians(),
        ..Insert::default()
    };
    define(d, "OUTER", Vec3::new(1.0, 2.0, 3.0), EntityKind::Insert(inner));
    s
}

/// The world endpoints of the lines `e` draws, through every level of block reference.
fn ends(d: &Drawing, e: &Entity) -> Vec<Vec3> {
    match &e.kind {
        EntityKind::Line(l) => vec![l.a, l.b],
        EntityKind::Insert(i) => {
            let b = d.block(&i.block).unwrap();
            let m = i.transform(b.base.xy());
            let place = |p: Vec3| m.apply(p.xy()).to3(i.insert.z + i.scale.z * (p.z - b.base.z));
            b.entities.iter().flat_map(|c| ends(d, c)).map(place).collect()
        }
        k => panic!("unexpected object {k:?}"),
    }
}

/// The endpoints drawn by the one reference INSERT adds with `p` to the empty model space of `s`.
fn inserted(s: &mut Session, p: &Value) -> Vec<Vec3> {
    s.execute("insert", p).unwrap();
    let d = s.doc().unwrap();
    assert_eq!(d.model.len(), 1);
    ends(d, d.model.iter().next().unwrap())
}

fn assert_same(got: &[Vec3], want: &[Vec3], what: &str) {
    assert_eq!(got.len(), want.len(), "{what}");
    for (g, w) in got.iter().zip(want) {
        assert!(g.xy().dist(w.xy()) < 1e-9 && (g.z - w.z).abs() < 1e-9, "{what}: {got:?}, not {want:?}");
    }
}

/// Write block `name` (from `base` when given) with each command and format, and insert each file
/// in a new drawing: the endpoints are `want`, those of the block's own reference placed alike.
fn check(name: &str, base: Option<Value>, place: &Value, want: &[Vec3]) {
    let dir = TempDir::new("wblock-block-elevation");
    let mut s = drawing();
    for cmd in ["wblock", "-wblock"] {
        for ext in ["dxf", "dwg"] {
            let path = dir.path_str(&format!("{cmd}.{ext}"));
            let mut p = json!({ "name": name, "path": path });
            if let Some(base) = &base {
                p["base"] = base.clone();
            }
            s.execute(cmd, &p).unwrap();
            let mut target = Session::new();
            target.new_drawing(true);
            let mut p = place.clone();
            p["file"] = json!(path);
            p["name"] = json!("PART");
            assert_same(&inserted(&mut target, &p), want, &format!("{cmd} {ext}"));
        }
    }
}

#[test]
fn a_block_with_a_raised_base_point_comes_back_at_its_height() {
    // The issue's case: the base point lands on the insertion point, at height 0.
    let want = [Vec3::new(30.0, 40.0, 0.0), Vec3::new(34.0, 40.0, 2.0)];
    check("INNER", None, &json!({ "at": [30, 40] }), &want);
}

#[test]
fn a_nested_turned_and_scaled_reference_comes_back_at_its_height() {
    let place = json!({ "at": [30, 40], "scale": 3, "rotation": 45 });
    let mut p = place.clone();
    p["name"] = json!("OUTER");
    let want = inserted(&mut drawing(), &p);
    check("OUTER", None, &place, &want);
}

#[test]
fn an_explicit_base_moves_the_block_in_x_and_y_only() {
    let base = json!([12, 21]);
    let place = json!({ "at": [30, 40], "scale": 3, "rotation": 45 });
    let mut p = place.clone();
    p["name"] = json!("INNER");
    p["basePoint"] = base.clone();
    let want = inserted(&mut drawing(), &p);
    check("INNER", Some(base), &place, &want);
}
