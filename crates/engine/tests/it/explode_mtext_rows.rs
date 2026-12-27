//! EXPLODE of an MTEXT leaves its lines where they were drawn.

use cadcraft_engine::doc::{EntityKind, MText};
use cadcraft_engine::geom::{Bounds2, Vec3};
use cadcraft_engine::{Session, render};
use serde_json::json;

/// The box around what the texts of the drawing draw.
fn ink(s: &Session) -> Bounds2 {
    let d = s.doc().unwrap();
    let strokes = d.model.iter().flat_map(|e| match &e.kind {
        EntityKind::MText(t) => render::layout_mtext_entity(d, t).strokes,
        EntityKind::Text(t) => render::place_text_entity(d, t, &t.value).0.outlines(),
        k => panic!("{k:?}"),
    });
    Bounds2::from_points(strokes.flatten())
}

/// For every attachment point, turned, wrapped to a width, with a line spacing, a paragraph
/// alignment, and a style that narrows the letters.
#[test]
fn an_exploded_mtext_keeps_its_lines_in_place() {
    for contents in ["HH\\PHHHH", "HHH HHH HHH HHH", "\\pxqc;HH\\PHHHH"] {
        for attach in 1..=9 {
            let mut s = Session::new();
            s.execute("style", &json!({ "name": "NARROW", "width": 0.7 })).unwrap();
            let t = MText {
                insert: Vec3::new(20.0, 30.0, 25.0),
                height: 3.0,
                width: 20.0,
                attach,
                rotation: 0.4,
                style: "NARROW".into(),
                contents: contents.into(),
                line_spacing: 1.5,
                line_spacing_exact: false,
                columns: None,
                background: None,
            };
            let h = s.add_entity(EntityKind::MText(t)).unwrap();
            let before = ink(&s);
            s.execute("explode", &json!({ "handles": [h.hex()] })).unwrap();
            let after = ink(&s);
            assert!(before.min.dist(after.min) < 1e-6 && before.max.dist(after.max) < 1e-6, "{contents} {attach}: {before:?} {after:?}");
            assert!(s.doc().unwrap().model.len() > 1, "{contents}: one row for all lines");
        }
    }
}
