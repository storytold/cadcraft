//! Opening a drawing builds its spatial index in the background (#1087). One test, alone in its
//! file: the index cache is process-wide, and other tests filling it could evict an index before
//! it is looked for.

use std::sync::Arc;
use std::time::{Duration, Instant};

use cadcraft_engine::Session;
use cadcraft_engine::doc::{Common, Drawing, EntityKind, Line, Space};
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
    let built = spatial::warm(&d).expect("a build starts").join().unwrap().expect("an index");
    let found = spatial::index(&d, &Space::Model).expect("indexed");
    assert!(Arc::ptr_eq(&built, &found), "the first query finds the background's index");
    assert!(spatial::warm(&d).is_none(), "an indexed space isn't built again");

    // A query that comes while the build runs waits for it rather than building a second index
    // beside it (on two cores that would have slowed both).
    let big = Arc::new(lines(300_000));
    let running = spatial::warm(&big).expect("a build starts");
    let found = spatial::index(&big, &Space::Model).expect("indexed");
    let built = running.join().unwrap().expect("an index");
    assert!(Arc::ptr_eq(&found, &built), "the query took the background's index");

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
}
