//! A TEXT or MTEXT whose file stores a height of 0 (the DXF reader keeps it as 1e-9) is drawn and
//! measured at the height a new text gets: its style's fixed height, else TEXTSIZE.

use cadcraft_doc::{Common, Drawing, EntityKind, MText, Space, Text, TextStyle};
use cadcraft_geom::{Bounds2, Vec3};
use cadcraft_render::{Options, build};

fn text(height: f64, style: &str) -> EntityKind {
    EntityKind::Text(Text {
        insert: Vec3::new(10.0, 5.0, 0.0),
        align_pt: None,
        height,
        value: "ABC".into(),
        rotation: 0.0,
        width_factor: 1.0,
        oblique: 0.0,
        style: style.into(),
        halign: Default::default(),
        valign: Default::default(),
        backwards: false,
        upside_down: false,
    })
}

fn mtext(height: f64, style: &str) -> EntityKind {
    EntityKind::MText(MText {
        insert: Vec3::new(10.0, 5.0, 0.0),
        height,
        width: 0.0,
        attach: 1,
        rotation: 0.0,
        style: style.into(),
        contents: "ABC\\PDEF".into(),
        line_spacing: 1.0,
        line_spacing_exact: false,
        columns: None,
        background: None,
    })
}

/// A drawing with TEXTSIZE 3 and a style "FIXED" of fixed height 5, holding `kind` alone: the box
/// of what it draws, and its extents.
fn drawn_and_extents(kind: EntityKind) -> (Bounds2, Bounds2) {
    let mut d = Drawing::new_metric();
    d.header.set_f64("TEXTSIZE", 3.0);
    let standard = d.text_style("Standard").cloned().unwrap_or_default();
    d.text_styles.push(TextStyle { name: "FIXED".into(), height: 5.0, ..standard });
    d.add(&Space::Model, Common::default(), kind).unwrap();
    let l = build(&d, &Space::Model, &Options::default());
    let mut drawn = Bounds2::EMPTY;
    for p in &l.prims {
        for q in l.points(p) {
            drawn.add(*q);
        }
    }
    (drawn, d.extents(&Space::Model))
}

fn same(a: Bounds2, b: Bounds2) -> bool {
    !a.is_empty() && a.min.dist(b.min) < 1e-6 && a.max.dist(b.max) < 1e-6
}

#[test]
fn a_text_stored_without_a_height_is_drawn_and_measured_at_the_height_a_new_text_gets() {
    for stored in [0.0, 1e-9] {
        for (style, size) in [("Standard", 3.0), ("FIXED", 5.0)] {
            for (kind, sized) in [(text(stored, style), text(size, style)), (mtext(stored, style), mtext(size, style))] {
                let name = format!("{stored} {style} {}", if matches!(kind, EntityKind::Text(_)) { "TEXT" } else { "MTEXT" });
                let (drawn, extents) = drawn_and_extents(kind);
                let (drawn_sized, extents_sized) = drawn_and_extents(sized);
                assert!(same(drawn, drawn_sized), "{name}: drawn {drawn:?}, at {size}: {drawn_sized:?}");
                assert!(same(extents, extents_sized), "{name}: extents {extents:?}, at {size}: {extents_sized:?}");
            }
        }
    }
}
