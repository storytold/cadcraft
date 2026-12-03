//! A reference to an external drawing that was not found, or could not be loaded, shows its stored
//! path where it is inserted instead of nothing.

use std::sync::Arc;

use cadcraft_doc::{Block, Common, Drawing, EntityKind, Insert, Space, XrefStatus};
use cadcraft_geom::{Bounds2, Vec3};
use cadcraft_render::{Options, build};

/// A drawing with an xref block "SITE" in `status`, referenced at (100, 50) at scale 2; the box of
/// what the reference draws.
fn drawn(status: XrefStatus) -> Bounds2 {
    let mut d = Drawing::new_imperial();
    let mut blk = Block::new("SITE");
    blk.xref_path = Some("..\\xref\\site.dwg".into());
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

#[test]
fn a_missing_xref_draws_its_path_at_its_insertion_point() {
    for status in [XrefStatus::NotFound, XrefStatus::Unresolved] {
        let b = drawn(status);
        assert!(!b.is_empty(), "{status:?}: something is drawn");
        // A line of text starting at the insertion point, running along x, wider than it is tall.
        assert!((b.min.x - 100.0).abs() < 0.5 && (b.min.y - 50.0).abs() < 0.5, "{status:?}: {b:?}");
        assert!(b.width() > 4.0 * b.height(), "{status:?}: {b:?}");
    }
    // An xref the user unloaded, or one not looked for yet, still draws nothing.
    for status in [XrefStatus::Unloaded, XrefStatus::NotLoaded] {
        assert!(drawn(status).is_empty(), "{status:?}");
    }
}
