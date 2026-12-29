//! Closing a drawing frees what the spatial index kept of it. This test is alone in its file: the
//! index cache is process-wide, and another test using it could evict the closed drawing's index
//! first and let this pass without the fix.

use std::sync::Arc;

use cadcraft_engine::Session;
use cadcraft_engine::doc::{Block, Common, Drawing, Entity, EntityKind, Handle, Insert, Line, Space};
use cadcraft_engine::geom::{Vec2, Vec3};
use cadcraft_engine::{select, spatial};
use serde_json::json;

/// A drawing big enough to be indexed: a reference to a one-line block, and more lines.
fn drawing() -> (Drawing, std::sync::Weak<Block>) {
    let mut d = Drawing::new_metric();
    let mut blk = Block::new("B");
    blk.entities.push(Entity {
        handle: Handle(9_000_000),
        common: Common::default(),
        kind: EntityKind::Line(Line { a: Vec3::ZERO, b: Vec3::new(10.0, 0.0, 0.0) }),
    });
    let blk = Arc::new(blk);
    let weak = Arc::downgrade(&blk);
    d.blocks.insert("B".into(), blk);
    let insert = Insert {
        block: "B".into(),
        insert: Vec3::ZERO,
        scale: Vec3::new(1.0, 1.0, 1.0),
        rotation: 0.0,
        attribs: Vec::new(),
        cols: 1,
        rows: 1,
        col_spacing: 0.0,
        row_spacing: 0.0,
        clip: None,
    };
    d.add(&Space::Model, Common::default(), EntityKind::Insert(insert)).unwrap();
    for i in 0..spatial::MIN_INDEXED {
        let y = 100.0 + i as f64;
        d.add(&Space::Model, Common::default(), EntityKind::Line(Line { a: Vec3::new(0.0, y, 0.0), b: Vec3::new(1.0, y, 0.0) })).unwrap();
    }
    (d, weak)
}

/// Two drawings open and picked in (so each has a cached index): closing one frees its block
/// definitions, and the other still picks; CLOSEALL frees the rest. A drawing in the Block Editor
/// keeps the index of the drawing outside it when another drawing is closed. (One test: the cache
/// is process-wide, so tests in this file running in parallel would evict each other's indexes.)
#[test]
fn closing_a_drawing_frees_its_spatial_index() {
    let mut s = Session::empty();
    let (a, a_block) = drawing();
    let (b, b_block) = drawing();
    let first = s.open_drawing(a, "a", None);
    s.open_drawing(b, "b", None);
    for i in [first, first + 1] {
        s.execute("document.switch", &json!({ "index": i })).unwrap();
        assert!(select::pick(s.doc().unwrap(), &Space::Model, Vec2::new(5.0, 0.0), 0.25).is_some());
        assert!(spatial::index(s.doc().unwrap(), &Space::Model).is_some(), "the drawing is indexed");
    }
    s.execute("close", &json!({ "index": first })).unwrap();
    assert!(a_block.upgrade().is_none(), "the closed drawing's blocks are freed");
    assert!(b_block.upgrade().is_some());
    assert!(select::pick(s.doc().unwrap(), &Space::Model, Vec2::new(5.0, 0.0), 0.25).is_some(), "the open drawing still picks");

    // The open drawing goes into the Block Editor; another is opened, picked in and closed.
    let host_index = spatial::index(s.doc().unwrap(), &Space::Model).expect("indexed");
    s.execute("bedit", &json!({ "name": "B" })).unwrap();
    let (c, c_block) = drawing();
    let c_at = s.open_drawing(c, "c", None);
    assert!(select::pick(s.doc().unwrap(), &Space::Model, Vec2::new(5.0, 0.0), 0.25).is_some());
    s.execute("close", &json!({ "index": c_at })).unwrap();
    assert!(c_block.upgrade().is_none());
    let host = s.state().unwrap().drawing().clone();
    let kept = spatial::index(&host, &Space::Model).expect("indexed");
    assert!(Arc::ptr_eq(&kept, &host_index), "the index of the drawing outside the Block Editor is kept, not rebuilt");
    drop((host, kept, host_index));

    s.execute("closeall", &json!({})).unwrap();
    assert!(b_block.upgrade().is_none(), "CLOSEALL frees them all");
}
