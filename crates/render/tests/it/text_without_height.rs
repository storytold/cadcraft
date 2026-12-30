//! A TEXT or MTEXT whose file stores a height of 0 (the DXF reader keeps it as 1e-9) is drawn and
//! measured at the height a new text gets: its style's fixed height, else TEXTSIZE.

use cadcraft_doc::{AnnoScale, Common, Drawing, EntityKind, MLeader, MText, MTextBackground, Space, Text, TextStyle};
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
    drawn_and_extents_with(kind, Common::default())
}

/// [`drawn_and_extents`] for an object with `common`.
fn drawn_and_extents_with(kind: EntityKind, common: Common) -> (Bounds2, Bounds2) {
    let mut d = Drawing::new_metric();
    d.header.set_f64("TEXTSIZE", 3.0);
    let standard = d.text_style("Standard").cloned().unwrap_or_default();
    d.text_styles.push(TextStyle { name: "FIXED".into(), height: 5.0, ..standard });
    d.header.set_str("CANNOSCALE", "1:100");
    d.add(&Space::Model, common, kind).unwrap();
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

/// The background mask's border is a factor of the height the MTEXT is laid out at, so one stored
/// without a height gets the border of one stored at that height.
#[test]
fn a_masked_mtext_stored_without_a_height_gets_the_border_of_its_drawn_height() {
    let masked = |height: f64| match mtext(height, "Standard") {
        EntityKind::MText(m) => EntityKind::MText(MText { background: Some(MTextBackground { mask: 3, color: None, scale: 1.5 }), ..m }),
        _ => unreachable!(),
    };
    let unmasked = drawn_and_extents(mtext(3.0, "Standard")).0;
    for stored in [0.0, 1e-9] {
        let (drawn, _) = drawn_and_extents(masked(stored));
        let (drawn_sized, _) = drawn_and_extents(masked(3.0));
        assert!(same(drawn, drawn_sized), "{stored}: drawn {drawn:?}, at 3: {drawn_sized:?}");
        // The border reaches past the text by (1.5 - 1) * 3 on each side: past its ink above and
        // below, and past its insertion point on the left, where its first letter starts.
        let past = [unmasked.min.y - drawn.min.y, drawn.max.y - unmasked.max.y, 10.0 - drawn.min.x];
        assert!(past.iter().all(|by| (by - 1.5).abs() < 1e-6), "{stored}: border {drawn:?} vs text {unmasked:?}");
    }
}

/// An annotative text stored without a height takes the paper height a new text gets, and that
/// is scaled to the annotation scale: at 1:100 with TEXTSIZE 3 it is drawn 300 high, as one
/// stored 3 high is, not 3 (the fallback unscaled) or 1e-7 (the reader's 1e-9 scaled).
#[test]
fn an_annotative_text_stored_without_a_height_takes_the_scaled_text_size() {
    let anno = || Common { anno_scales: vec![AnnoScale::new("1:100", 1.0, 100.0)], ..Default::default() };
    for stored in [0.0, 1e-9] {
        for (kind, sized) in [(text(stored, "Standard"), text(3.0, "Standard")), (mtext(stored, "Standard"), mtext(3.0, "Standard"))] {
            let name = format!("{stored} {}", if matches!(kind, EntityKind::Text(_)) { "TEXT" } else { "MTEXT" });
            let (drawn, extents) = drawn_and_extents_with(kind, anno());
            let (drawn_sized, extents_sized) = drawn_and_extents_with(sized, anno());
            assert!(drawn_sized.height() > 100.0, "{name}: scaled at all: {drawn_sized:?}");
            assert!(same(drawn, drawn_sized), "{name}: drawn {drawn:?}, at 3: {drawn_sized:?}");
            assert!(same(extents, extents_sized), "{name}: extents {extents:?}, at 3: {extents_sized:?}");
        }
    }
}

/// A multileader's text stored without a height is scaled the same way: the fallback is resolved
/// first and then scaled with the rest of the annotative multileader.
#[test]
fn an_annotative_multileader_text_stored_without_a_height_takes_the_scaled_text_size() {
    let anno = || Common { anno_scales: vec![AnnoScale::new("1:100", 1.0, 100.0)], ..Default::default() };
    let leader = |height: f64| {
        let EntityKind::MText(t) = mtext(height, "Standard") else { unreachable!() };
        EntityKind::MLeader(MLeader {
            leaders: vec![vec![Vec3::new(0.0, 0.0, 0.0)]],
            landing: Vec3::new(10.0, 5.0, 0.0),
            dogleg: 0.0,
            text: Some(t),
            style: "Standard".into(),
            arrow_size: 0.0,
            spline: false,
            block: None,
            underline: None,
        })
    };
    for stored in [0.0, 1e-9] {
        let (drawn, extents) = drawn_and_extents_with(leader(stored), anno());
        let (drawn_sized, extents_sized) = drawn_and_extents_with(leader(3.0), anno());
        assert!(drawn_sized.height() > 100.0, "{stored}: scaled at all: {drawn_sized:?}");
        assert!(same(drawn, drawn_sized), "{stored}: drawn {drawn:?}, at 3: {drawn_sized:?}");
        assert!(same(extents, extents_sized), "{stored}: extents {extents:?}, at 3: {extents_sized:?}");
    }
}
