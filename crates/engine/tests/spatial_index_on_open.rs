//! Opening a drawing builds its spatial index in the background (#1087). One test, alone in its
//! file: the index cache is process-wide, and other tests filling it could evict an index before
//! it is looked for.

use std::sync::Arc;
use std::time::{Duration, Instant};

use cadcraft_engine::Session;
use cadcraft_engine::doc::{Block, Common, Drawing, Entity, EntityKind, Handle, Line, Raster, RawTag, Space, Unknown, ole_key};
use cadcraft_engine::geom::{Vec2, Vec3};
use cadcraft_engine::{select, spatial};

/// A drawing of `n` short lines in a row.
fn lines(n: usize) -> Drawing {
    let mut d = Drawing::new_metric();
    for i in 0..n {
        let x = i as f64;
        d.add(&Space::Model, Common::default(), EntityKind::Line(Line { a: Vec3::new(x, 0.0, 0.0), b: Vec3::new(x, 1.0, 0.0) })).unwrap();
    }
    d
}

#[test]
fn opening_a_drawing_builds_its_spatial_index_in_the_background() {
    // The first query finds the index built in the background, and nothing more is built.
    let d = Arc::new(lines(2_000));
    let built = spatial::warm(&d).expect("a build starts").join().unwrap().upgrade().expect("an index");
    let found = spatial::index(&d, &Space::Model).expect("indexed");
    assert!(Arc::ptr_eq(&built, &found), "the first query finds the background's index");
    assert!(spatial::warm(&d).is_none(), "an indexed space isn't built again");

    // A query that comes while the build runs waits for it rather than building a second index
    // beside it (on two cores that would have slowed both).
    let big = Arc::new(lines(300_000));
    let running = spatial::warm(&big).expect("a build starts");
    let found = spatial::index(&big, &Space::Model).expect("indexed");
    let built = running.join().unwrap().upgrade().expect("an index");
    assert!(Arc::ptr_eq(&found, &built), "the query took the background's index");

    // A build in another context (a block definition loaded since, as an XREF's is) is no build of
    // this drawing: its index couldn't be used, so nothing waits for it and another one starts.
    let bare = Arc::new(lines(300_000));
    let mut loaded = (*bare).clone();
    loaded.blocks.insert("XREF".into(), Arc::new(Block::new("XREF")));
    let loaded = Arc::new(loaded);
    let running = spatial::warm(&bare).expect("a build starts");
    let other = spatial::warm(&loaded).expect("another context starts its own build").join().unwrap().upgrade().expect("an index");
    assert!(Arc::ptr_eq(&other, &spatial::index(&loaded, &Space::Model).unwrap()));
    // The build it superseded measured the drawing as it was: its index isn't kept, no cache slot
    // goes to an index no drawing can use.
    assert!(running.join().unwrap().upgrade().is_none(), "an out-of-date build's index isn't kept");

    // The same where opening replaced the model space itself (PROXYOBJECTSIMPORT does): the build
    // of the space the drawing no longer has is forgotten.
    let replaced = Arc::new(lines(300_000));
    let running = spatial::warm(&replaced).expect("a build starts");
    spatial::forget_builds_of(&replaced.model);
    assert!(running.join().unwrap().upgrade().is_none(), "the index of a replaced model space isn't kept");

    // The drawing itself may be copied meanwhile (loading its image files does): the build is
    // still of its objects, and its index is kept.
    let first = Arc::new(lines(100_000));
    let running = spatial::warm(&first).expect("a build starts");
    let copy = (*first).clone();
    drop(first);
    let built = running.join().unwrap().upgrade().expect("kept, though the first copy is gone");
    assert!(Arc::ptr_eq(&built, &spatial::index(&copy, &Space::Model).unwrap()));

    // Closed while its index is being built: the index isn't kept.
    let closed = Arc::new(lines(300_000));
    let running = spatial::warm(&closed).expect("a build starts");
    spatial::forget_closed([]);
    assert!(running.join().unwrap().upgrade().is_none(), "a closed drawing's index isn't kept");
    assert!(spatial::cached_index(&closed, &Space::Model).is_none());

    // Too small to index: nothing starts.
    assert!(spatial::warm(&Arc::new(lines(10))).is_none());

    // Opening a drawing starts it: the index is there without any query, and the first pick
    // uses it.
    let mut s = Session::new();
    let at = s.open_drawing(lines(5_000), "big", None);
    let doc = s.docs[at].doc.clone();
    let start = Instant::now();
    while spatial::cached_index(&doc, &Space::Model).is_none() {
        assert!(start.elapsed() < Duration::from_secs(60), "the index is built after opening");
        std::thread::sleep(Duration::from_millis(5));
    }
    let ready = spatial::cached_index(&doc, &Space::Model).unwrap();
    assert!(select::pick(&doc, &Space::Model, Vec2::new(10.0, 0.5), 0.1).is_some());
    assert!(Arc::ptr_eq(&ready, &spatial::index(&doc, &Space::Model).unwrap()), "the pick used it");

    // An index built before the OLE pictures load (they load just after opening) isn't used once
    // they have: an OLE frame is measured by its proxy graphics without its picture and by its
    // frame with it, so a pick on the frame would find nothing.
    let tag = |code: i32, value: &str| RawTag { code, value: value.into() };
    let ole = Unknown {
        dxf_type: "OLE2FRAME".into(),
        tags: vec![tag(10, "0"), tag(20, "10"), tag(11, "20"), tag(21, "0"), tag(310, &format!("{}AABB", "00".repeat(98)))],
        graphics: vec![Entity::new(Handle(0), EntityKind::Line(Line { a: Vec3::ZERO, b: Vec3::new(5.0, 5.0, 0.0) }))],
    };
    let key = ole_key(&ole.tags).expect("a key");
    let mut d = lines(400);
    let frame = d.add(&Space::Model, Common::default(), EntityKind::Unknown(ole)).unwrap();
    let before = Arc::new(d);
    let _ = spatial::warm(&before).expect("a build starts").join();
    assert!(spatial::cached_index(&before, &Space::Model).is_some());
    let mut with_picture = (*before).clone();
    with_picture.rasters.insert_ole(key, Arc::new(Raster::new(1, 1, vec![0; 4]).unwrap()));
    assert!(spatial::cached_index(&with_picture, &Space::Model).is_none(), "not the index measured without the picture");
    assert_eq!(select::pick(&with_picture, &Space::Model, Vec2::new(20.0, 5.0), 0.1), Some(frame), "the frame's edge is picked");
}
