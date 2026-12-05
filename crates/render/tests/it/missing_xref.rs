//! A reference to an external drawing that was not found, or could not be loaded, shows its stored
//! path where it is inserted instead of nothing.

use std::sync::Arc;

use cadcraft_doc::{Block, Common, Drawing, EntityKind, Insert, Space, XrefStatus};
use cadcraft_geom::{Bounds2, Vec3};
use cadcraft_render::{Options, build};

/// A drawing with an xref block "SITE" of `path` in `status`, referenced at (100, 50) at scale 2;
/// the box of what the reference draws.
fn drawn_path(status: XrefStatus, path: &str) -> Bounds2 {
    let mut d = Drawing::new_imperial();
    let mut blk = Block::new("SITE");
    blk.xref_path = Some(path.into());
    blk.xref_status = status;
    d.blocks.insert("SITE".into(), Arc::new(blk));
    let ins = Insert {
        block: "SITE".into(),
        insert: Vec3::new(100.0, 50.0, 0.0),
        scale: Vec3::new(2.0, 2.0, 1.0),
        rotation: 0.0,
        attribs: vec![],
        cols: 1,
        rows: 1,
        col_spacing: 0.0,
        row_spacing: 0.0,
        clip: None,
    };
    let h = d.add(&Space::Model, Common::default(), EntityKind::Insert(ins)).unwrap();
    let l = build(&d, &Space::Model, &Options::default());
    let mut b = Bounds2::EMPTY;
    for p in l.prims.iter().filter(|p| p.handle == h) {
        for q in l.points(p) {
            b.add(*q);
        }
    }
    b
}

fn drawn(status: XrefStatus) -> Bounds2 {
    drawn_path(status, "..\\xref\\site.dwg")
}

#[test]
fn a_missing_xref_draws_its_path_at_its_insertion_point() {
    for status in [XrefStatus::NotFound, XrefStatus::Unresolved] {
        let b = drawn(status);
        assert!(!b.is_empty(), "{status:?}: something is drawn");
        // A line of text starting at the insertion point, running along x, wider than it is tall.
        assert!((b.min.x - 100.0).abs() < 0.5 && (b.min.y - 50.0).abs() < 0.5, "{status:?}: {b:?}");
        assert!(b.width() > 4.0 * b.height(), "{status:?}: {b:?}");
    }
    // A path is shown as stored, not read as text codes: one made only of codes still shows.
    let codes = drawn_path(XrefStatus::NotFound, "%%u%%o\\U+0041");
    assert!(!codes.is_empty() && codes.width() > 4.0 * codes.height(), "{codes:?}");
    // Control characters in a stored path are left out: the label is the path without them.
    let plain = drawn_path(XrefStatus::NotFound, "C:/xref/site.dwg");
    let controls = drawn_path(XrefStatus::NotFound, "C:/xref/\n\r\t\u{1b}\u{7f}\u{85}site.dwg");
    assert!(!plain.is_empty() && plain.min.dist(controls.min) < 1e-9 && plain.max.dist(controls.max) < 1e-9, "{plain:?} vs {controls:?}");
    // A path over 260 characters keeps its end (the file name) after "...": as wide as one of
    // exactly 260 characters, and its end drawn where that one's is.
    let long = drawn_path(XrefStatus::NotFound, &format!("{}{}", "a/".repeat(130), "site.dwg"));
    let shown = drawn_path(XrefStatus::NotFound, &format!(".../{}site.dwg", "a/".repeat(124)));
    let front = drawn_path(XrefStatus::NotFound, &"a/".repeat(130));
    assert!(front.max.dist(shown.max) > 1e-6, "the two are told apart: {front:?} vs {shown:?}");
    assert!(!long.is_empty() && long.min.dist(shown.min) < 1e-9 && long.max.dist(shown.max) < 1e-9, "{long:?} vs {shown:?}");
    // An xref the user unloaded, or one not looked for yet, still draws nothing.
    for status in [XrefStatus::Unloaded, XrefStatus::NotLoaded] {
        assert!(drawn(status).is_empty(), "{status:?}");
    }
}
