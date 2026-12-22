use crate::raster::{RasterOptions, View, render};
use crate::*;
use cadcraft_doc::{Common, Drawing, EntityKind, Hatch, HatchLoop, Space};
use cadcraft_geom::{PolyVertex, Vec3};

// The synthetic TrueType file both this suite and the PDF writer's build: the fonts layer's
// test-only helper, inlined rather than published or depended on.
#[path = "../../fonts/tests/support/sfnt.rs"]
mod sfnt;

fn sample() -> Drawing {
    let mut d = Drawing::new_imperial();
    d.add(&Space::Model, Common::default(), EntityKind::Line(cadcraft_doc::Line { a: Vec3::new(0.0, 0.0, 0.0), b: Vec3::new(10.0, 0.0, 0.0) }))
        .unwrap();
    d.add(
        &Space::Model,
        Common { color: Color::Index(1), ..Default::default() },
        EntityKind::Circle(cadcraft_doc::Circle { center: Vec3::new(5.0, 5.0, 0.0), radius: 3.0 }),
    )
    .unwrap();
    d
}

#[test]
fn builds_lines_and_circles() {
    let d = sample();
    let l = build(&d, &Space::Model, &Options { tolerance: 0.01, ..Default::default() });
    assert_eq!(l.prims.len(), 2);
    assert!(l.prims[1].len > 20);
    assert_eq!(l.prims[1].color, Rgb(255, 0, 0));
}

#[test]
fn unresolved_xref_insert_draws_its_path_as_text() {
    // AutoCAD shows the stored path at the insertion point of an xref block it
    // cannot find; an ordinary empty block draws nothing.
    let mut d = Drawing::new_metric();
    let mut blk = cadcraft_doc::Block::new("MYXREF");
    blk.xref_path = Some("..\\xsections\\myxref.dwg".into());
    blk.xref_status = cadcraft_doc::XrefStatus::NotFound;
    d.blocks.insert("MYXREF".into(), std::sync::Arc::new(blk));
    d.blocks.insert("EMPTY".into(), std::sync::Arc::new(cadcraft_doc::Block::new("EMPTY")));
    d.add(
        &Space::Model,
        Common::default(),
        EntityKind::Insert(cadcraft_doc::Insert { block: "MYXREF".into(), insert: Vec3::new(10.0, 20.0, 0.0), ..Default::default() }),
    )
    .unwrap();
    d.add(
        &Space::Model,
        Common::default(),
        EntityKind::Insert(cadcraft_doc::Insert { block: "EMPTY".into(), insert: Vec3::new(10.0, 60.0, 0.0), ..Default::default() }),
    )
    .unwrap();
    let l = build(&d, &Space::Model, &Options::default());
    assert!(l.prims.len() > 5, "placeholder text drawn: {} prims", l.prims.len());
    assert!((l.bounds.min.x - 10.0).abs() < 1.0 && (l.bounds.min.y - 20.0).abs() < 1.0, "placeholder at the insert point: {:?}", l.bounds);
    assert!(l.bounds.max.y < 40.0, "the empty block at y=60 drew nothing: {:?}", l.bounds);
    // With a nonzero block base the label still lands on the insertion point.
    {
        let blk = std::sync::Arc::make_mut(d.blocks.get_mut("MYXREF").unwrap());
        blk.base = Vec3::new(5.0, 5.0, 0.0);
    }
    let l = build(&d, &Space::Model, &Options::default());
    assert!(
        (l.bounds.min.x - 10.0).abs() < 1.0 && (l.bounds.min.y - 20.0).abs() < 1.0,
        "label at the insert point with a nonzero base: {:?}",
        l.bounds
    );
    // Unloaded: kept, but no label (and nothing else to draw).
    {
        let blk = std::sync::Arc::make_mut(d.blocks.get_mut("MYXREF").unwrap());
        blk.xref_status = cadcraft_doc::XrefStatus::Unloaded;
    }
    let l = build(&d, &Space::Model, &Options::default());
    assert!(l.prims.is_empty(), "unloaded xref draws no label: {} prims", l.prims.len());
}

#[test]
fn linetype_dashes_line() {
    let mut d = sample();
    d.linetypes.extend(cadcraft_doc::library::standard_linetypes());
    d.layer_mut("0").unwrap().linetype = "DASHED".into();
    let l = build(&d, &Space::Model, &Options::default());
    assert!(l.prims.len() > 10);
}

/// Loose entities built as a layout viewport draws them leave out what is on a layer frozen in
/// it, the part of a block reference on that layer too, whatever the case of the layer's name.
/// With no such layer the list is the one [`build_entities`] gives.
#[test]
fn loose_entities_built_for_a_viewport_leave_out_its_frozen_layers() {
    let line = |handle: u64, y: f64, layer: &str| {
        let kind = EntityKind::Line(cadcraft_doc::Line { a: Vec3::new(0.0, y, 0.0), b: Vec3::new(10.0, y, 0.0) });
        let mut e = cadcraft_doc::Entity::new(Handle(handle), kind);
        e.common.layer = layer.into();
        e
    };
    let mut d = Drawing::new_metric();
    d.ensure_layer("Hidden");
    let mut b = cadcraft_doc::Block::new("B");
    for part in [line(1, 0.0, "0"), line(2, 5.0, "Hidden")] {
        b.entities.push(part);
    }
    d.blocks.insert("B".into(), std::sync::Arc::new(b));
    let reference = cadcraft_doc::Insert { block: "B".into(), ..Default::default() };
    let ents = [cadcraft_doc::Entity::new(Handle(3), EntityKind::Insert(reference)), line(4, 5.0, "Hidden"), line(5, 8.0, "0")];
    let ys = |l: &DisplayList| -> Vec<f64> { l.prims.iter().map(|p| l.points(p)[0].y).collect() };
    let opts = Options::default();
    let frozen = ["HIDDEN".to_string()];
    assert_eq!(ys(&build_entities_in_viewport(&d, &ents, &opts, &frozen)), [0.0, 8.0]);
    assert_eq!(ys(&build_entities_in_viewport(&d, &ents, &opts, &[])), [0.0, 5.0, 5.0, 8.0]);
    assert_eq!(ys(&build_entities(&d, &ents, &opts)), [0.0, 5.0, 5.0, 8.0]);
}

/// A drawing with the layers Defpoints and "Hidden" and the block P: a line along y = 0 on layer
/// 0, a point at y = 5 and a line along y = 6 on Defpoints, and a line along y = 7 on "Hidden".
/// The block N holds a dimension that draws P ([`dimension_of_p`]).
fn drawing_with_p() -> Drawing {
    let line = |handle: u64, y: f64, layer: &str| {
        let kind = EntityKind::Line(cadcraft_doc::Line { a: Vec3::new(0.0, y, 0.0), b: Vec3::new(10.0, y, 0.0) });
        let mut e = cadcraft_doc::Entity::new(Handle(handle), kind);
        e.common.layer = layer.into();
        e
    };
    let mut point = cadcraft_doc::Entity::new(Handle(2), EntityKind::Point(cadcraft_doc::Point { p: Vec3::new(5.0, 5.0, 0.0), angle: 0.0 }));
    point.common.layer = "Defpoints".into();
    let mut d = Drawing::new_metric();
    d.ensure_layer("Defpoints");
    d.ensure_layer("Hidden");
    let mut p = cadcraft_doc::Block::new("P");
    for part in [line(1, 0.0, "0"), point, line(3, 6.0, "Defpoints"), line(4, 7.0, "Hidden")] {
        p.entities.push(part);
    }
    d.blocks.insert("P".into(), std::sync::Arc::new(p));
    let mut n = cadcraft_doc::Block::new("N");
    n.entities.push(cadcraft_doc::Entity::new(Handle(1), dimension_of_p()));
    d.blocks.insert("N".into(), std::sync::Arc::new(n));
    d
}

/// A dimension that draws the block P of [`drawing_with_p`].
fn dimension_of_p() -> EntityKind {
    EntityKind::Dimension(cadcraft_doc::Dimension {
        kind: cadcraft_doc::DimKind::Aligned,
        defpt: Vec3::new(5.0, 1.0, 0.0),
        text_mid: Vec3::ZERO,
        p13: Vec3::ZERO,
        p14: Vec3::new(10.0, 0.0, 0.0),
        p15: Vec3::ZERO,
        p16: Vec3::ZERO,
        text: String::new(),
        style: "Standard".into(),
        measurement: 0.0,
        text_rotation: 0.0,
        user_text_pos: false,
        block: Some("P".into()),
        insertion_point: Vec3::ZERO,
        overrides: Default::default(),
        assoc: Vec::new(),
        marks: Default::default(),
    })
}

/// Built for a selection through a viewport that freezes the layer Defpoints, a point on that
/// layer that is a part of a block is kept: in the block a dimension draws, where its definition
/// points are, in that of a dimension inside a block and in that of a plain reference. The line
/// on Defpoints in the same block is left out, in a dimension too, like the line on the other
/// frozen layer. A point on Defpoints that is not a part of a block is left out with its layer,
/// like every object on a layer the viewport freezes: the rule is about the parts of blocks.
#[test]
fn entities_built_for_a_viewport_keep_the_points_on_defpoints_in_a_block() {
    let d = drawing_with_p();
    let reference = |handle: u64, block: &str| {
        cadcraft_doc::Entity::new(Handle(handle), EntityKind::Insert(cadcraft_doc::Insert { block: block.into(), ..Default::default() }))
    };
    let mut loose = cadcraft_doc::Entity::new(Handle(7), EntityKind::Point(cadcraft_doc::Point { p: Vec3::new(5.0, 9.0, 0.0), angle: 0.0 }));
    loose.common.layer = "Defpoints".into();
    let ents = [cadcraft_doc::Entity::new(Handle(4), dimension_of_p()), reference(5, "N"), reference(6, "P"), loose];
    let ys = |l: &DisplayList| -> Vec<f64> { l.prims.iter().map(|p| l.points(p)[0].y).collect() };
    let opts = Options::default();
    let frozen = ["defpoints".to_string(), "Hidden".to_string()];
    assert_eq!(ys(&build_entities_in_viewport(&d, &ents, &opts, &frozen)), [0.0, 5.0, 0.0, 5.0, 0.0, 5.0]);
    assert_eq!(ys(&build_entities_in_viewport(&d, &ents, &opts, &[])), [0.0, 5.0, 6.0, 7.0, 0.0, 5.0, 6.0, 7.0, 0.0, 5.0, 6.0, 7.0, 9.0]);
}

/// A layout viewport that freezes the layer Defpoints does not draw the points on it, a part of a
/// dimension's block or of a reference's: only a selection through the viewport counts them
/// ([`build_entities_in_viewport`]). A viewport that draws the layer draws them.
#[test]
fn a_viewport_that_freezes_defpoints_does_not_draw_the_points_on_it() {
    let drawn = |frozen: &[&str]| -> Vec<f64> {
        let mut d = drawing_with_p();
        d.add(&Space::Model, Common::default(), dimension_of_p()).unwrap();
        let held = cadcraft_doc::Insert { block: "N".into(), insert: Vec3::new(0.0, 10.0, 0.0), ..Default::default() };
        d.add(&Space::Model, Common::default(), EntityKind::Insert(held)).unwrap();
        let plain = cadcraft_doc::Insert { block: "P".into(), insert: Vec3::new(0.0, 20.0, 0.0), ..Default::default() };
        d.add(&Space::Model, Common::default(), EntityKind::Insert(plain)).unwrap();
        // The viewport shows model space at 1:1 around (5, 15), so paper and model coordinates
        // are the same.
        let mut v = vp(Vec2::new(5.0, 15.0), 60.0, 60.0, Vec2::new(5.0, 15.0), 60.0, 2);
        v.frozen_layers = frozen.iter().map(|layer| layer.to_string()).collect();
        let paper = Space::Paper("Layout1".into());
        d.add(&paper, Common::default(), EntityKind::Viewport(v)).unwrap();
        viewport_points(&build(&d, &paper, &Options::default())).iter().map(|p| p[0].y).collect()
    };
    assert_eq!(drawn(&["defpoints"]), [0.0, 7.0, 10.0, 17.0, 20.0, 27.0]);
    assert_eq!(drawn(&[]), [0.0, 5.0, 6.0, 7.0, 10.0, 15.0, 16.0, 17.0, 20.0, 25.0, 26.0, 27.0]);
}

#[test]
fn frozen_layer_hidden() {
    let mut d = sample();
    d.layer_mut("0").unwrap().frozen = true;
    assert!(build(&d, &Space::Model, &Options::default()).prims.is_empty());
}

#[test]
fn text_produces_strokes() {
    let mut d = Drawing::new_imperial();
    d.add(
        &Space::Model,
        Common::default(),
        EntityKind::Text(cadcraft_doc::Text {
            insert: Vec3::ZERO,
            align_pt: None,
            height: 1.0,
            value: "CAD".into(),
            rotation: 0.0,
            width_factor: 1.0,
            oblique: 0.0,
            style: "Standard".into(),
            halign: Default::default(),
            valign: Default::default(),
            backwards: false,
            upside_down: false,
        }),
    )
    .unwrap();
    let l = build(&d, &Space::Model, &Options::default());
    assert!(l.prims.len() >= 3);
}

/// What is drawn of one TEXT whose two points are `span` apart, and the drawing's extents.
fn drawn_and_extents(
    halign: cadcraft_doc::HAlign,
    value: &str,
    height: f64,
    width_factor: f64,
    span: f64,
) -> (cadcraft_geom::Bounds2, cadcraft_geom::Bounds2) {
    drawn_and_extents_at(halign, Default::default(), value, height, width_factor, span, (false, false))
}

/// The same for a vertical justification and the text's generation flags (backwards, upside down).
fn drawn_and_extents_at(
    halign: cadcraft_doc::HAlign,
    valign: cadcraft_doc::VAlign,
    value: &str,
    height: f64,
    width_factor: f64,
    span: f64,
    (backwards, upside_down): (bool, bool),
) -> (cadcraft_geom::Bounds2, cadcraft_geom::Bounds2) {
    let mut d = Drawing::new_imperial();
    let text = cadcraft_doc::Text {
        insert: Vec3::ZERO,
        align_pt: Some(Vec3::new(span, 0.0, 0.0)),
        height,
        value: value.into(),
        rotation: 0.0,
        width_factor,
        oblique: 0.0,
        style: "Standard".into(),
        halign,
        valign,
        backwards,
        upside_down,
    };
    d.add(&Space::Model, Common::default(), EntityKind::Text(text)).unwrap();
    let l = build(&d, &Space::Model, &Options::default());
    let drawn = cadcraft_geom::Bounds2::from_points(l.prims.iter().flat_map(|p| l.points(p).iter().copied()));
    assert!(!drawn.is_empty(), "{value:?} over {span}: the text is drawn");
    (drawn, d.extents(&Space::Model))
}

/// Fit text whose two points are so close that the fitted width factor is too small to shape
/// is drawn unstretched, far wider than the span between its points: the drawing's extents hold
/// what is drawn, as they do for the same text fitted over a span it can be stretched to.
#[test]
fn fit_text_extents_hold_the_drawn_text_when_the_span_is_too_short_to_fit() {
    for span in [1e-7, 10.0] {
        let (drawn, extents) = drawn_and_extents(cadcraft_doc::HAlign::Fit, "AB", 1.0, 1.0, span);
        let slack = 1e-6;
        assert!(
            drawn.min.x >= extents.min.x - slack
                && drawn.max.x <= extents.max.x + slack
                && drawn.min.y >= extents.min.y - slack
                && drawn.max.y <= extents.max.y + slack,
            "span {span}: drawn {drawn:?} outside extents {extents:?}"
        );
    }
    // The short span is the case the fitted factor falls back in: the text is wider than its span.
    assert!(drawn_and_extents(cadcraft_doc::HAlign::Fit, "AB", 1.0, 1.0, 1e-7).0.width() > 1e-7 * 1000.0);
}

/// Backwards and upside-down text over two points is mirrored about its first point, along the
/// line through both. The drawing's extents are mirrored the same way: they are the plain text's
/// extents reflected, as what is drawn is the plain text reflected.
#[test]
fn mirrored_aligned_and_fit_text_extents_follow_the_drawn_text() {
    use cadcraft_doc::HAlign::{Aligned, Fit};
    use cadcraft_geom::{Bounds2, Vec2};
    let near = |a: Bounds2, b: Bounds2| a.min.dist(b.min) < 1e-9 && a.max.dist(b.max) < 1e-9;
    for halign in [Aligned, Fit] {
        // The first point is the origin and the second is at +x.
        let (plain_drawn, plain_extents) = drawn_and_extents(halign, "AB", 1.0, 1.0, 10.0);
        assert!(plain_drawn.min.x > -1e-9 && plain_drawn.max.y > 0.5, "{halign:?}: drawn {plain_drawn:?}");
        for flags in [(true, false), (false, true), (true, true)] {
            let (mx, my) = (if flags.0 { -1.0 } else { 1.0 }, if flags.1 { -1.0 } else { 1.0 });
            let reflect = |b: Bounds2| Bounds2::from_points([b.min, b.max].map(|p| Vec2::new(p.x * mx, p.y * my)));
            let (drawn, extents) = drawn_and_extents_at(halign, Default::default(), "AB", 1.0, 1.0, 10.0, flags);
            assert!(near(drawn, reflect(plain_drawn)), "{halign:?} {flags:?}: drawn {drawn:?}, plain {plain_drawn:?}");
            assert!(near(extents, reflect(plain_extents)), "{halign:?} {flags:?}: extents {extents:?}, plain {plain_extents:?}");
        }
    }
}

/// The extents estimate a line's width where the fonts measure it, so near the fonts' cutoffs
/// the two could decide differently. The extents then take the larger outcome, and stay near
/// what is drawn in each of these cases.
#[test]
fn aligned_and_fit_text_extents_stay_near_the_drawn_text_at_the_cutoffs() {
    use cadcraft_doc::HAlign::{Aligned, Fit};
    // Wide letters over a span just where the fitted factor reaches the cutoff: the estimate says
    // the text is stretched, the fonts draw it unstretched, a million times wider than its span.
    // (3.8e-6 against the Hershey 'A' width puts the factor under the fonts' 1e-6 cutoff.)
    let (drawn, extents) = drawn_and_extents(Fit, "AAAAAAAAA", 1.0, 1.0, 3.8e-6);
    assert!(drawn.width() > 1.0, "drawn unstretched: {drawn:?}");
    assert!(extents.width() > drawn.width() * 0.9, "drawn {drawn:?}, extents {extents:?}");
    // A narrow letter shrunk into a short span by Aligned stays about as tall as it was.
    let (drawn, extents) = drawn_and_extents(Aligned, "I", 1.0, 1.0, 1.0 / 3.0);
    assert!(extents.max.y >= drawn.max.y - 1e-6, "drawn {drawn:?}, extents {extents:?}");
    // A line of next to no width is left as it is: the extents do not reach for the second point.
    for halign in [Aligned, Fit] {
        let (drawn, extents) = drawn_and_extents(halign, "I", 1e-8, 1e-5, 10.0);
        assert!(drawn.width() < 1e-3 && drawn.height() < 1e-3, "{halign:?}: drawn as it is: {drawn:?}");
        assert!(extents.width() < 1e-3 && extents.height() < 1e-3, "{halign:?}: extents {extents:?}");
    }
}

/// Aligned text is as tall as its span makes it, and narrow letters over a long span are drawn far
/// taller than their own height: the extents hold them, without growing out of proportion for
/// wide letters.
#[test]
fn aligned_text_extents_hold_narrow_letters_stretched_over_a_long_span() {
    // The last two are control codes: toggles that draw nothing around "AB", and two symbols.
    for value in ["I", "IIII", "W", "WWWW", "AB", "%%uAB%%u", "%%c%%d"] {
        let (drawn, extents) = drawn_and_extents(cadcraft_doc::HAlign::Aligned, value, 1.0, 1.0, 20.0);
        assert!(drawn.height() > 1.0, "{value:?}: stretched taller than its own height: {drawn:?}");
        assert!(extents.max.y >= drawn.max.y - 1e-6, "{value:?}: drawn {drawn:?} above extents {extents:?}");
        // The box spans from the tallest (narrowest-glyph) to the shortest (widest-glyph)
        // fitted height: for a single wide letter that ratio is the font's own extreme
        // (advances 2.6..7.45 grid units), about 2.9x, so the proportion bound is 5x.
        assert!(extents.height() < drawn.height() * 5.0, "{value:?}: drawn {drawn:?}, extents {extents:?}");
    }
}

/// The fitted height also sets how far a vertical justification moves Aligned text, and the box
/// does not know that height exactly: it holds the text from its lowest possible bottom to its
/// highest possible top, whichever way it is justified.
#[test]
fn aligned_text_extents_hold_the_text_at_every_vertical_justification() {
    use cadcraft_doc::VAlign::{Baseline, Bottom, Middle, Top};
    for valign in [Baseline, Bottom, Middle, Top] {
        for value in ["I", "W", "WWWW"] {
            // Plain, and mirrored each way about the point the text is placed by.
            for flags in [(false, false), (true, false), (false, true), (true, true)] {
                let (drawn, extents) = drawn_and_extents_at(cadcraft_doc::HAlign::Aligned, valign, value, 1.0, 1.0, 20.0, flags);
                assert!(
                    extents.min.y <= drawn.min.y + 1e-6 && extents.max.y >= drawn.max.y - 1e-6,
                    "{valign:?} {value:?} {flags:?}: drawn {drawn:?} outside extents {extents:?}"
                );
            }
        }
    }
}

/// Text of next to no width is left as it is by the fonts, neither stretched nor scaled, and its
/// extents stay its own size: they follow the fonts' own cutoff.
#[test]
fn unfitted_text_of_next_to_no_width_keeps_extents_of_its_own_size() {
    for halign in [cadcraft_doc::HAlign::Aligned, cadcraft_doc::HAlign::Fit] {
        let (drawn, extents) = drawn_and_extents(halign, "I", 1e-7, 1e-5, 10.0);
        assert!(drawn.width() < 1e-3 && drawn.height() < 1e-3, "{halign:?}: drawn as it is: {drawn:?}");
        assert!(extents.width() < 1e-3 && extents.height() < 1e-3, "{halign:?}: extents {extents:?}");
    }
}

/// A value of nothing but underline and overline toggles draws nothing and has no extents: not
/// those of one character, which Aligned text would stretch over its span.
#[test]
fn text_that_draws_nothing_has_no_extents() {
    use cadcraft_doc::HAlign::{Aligned, Fit, Left};
    for halign in [Left, Aligned, Fit] {
        for value in ["%%u%%u", "%%o", ""] {
            let mut d = Drawing::new_imperial();
            let text = cadcraft_doc::Text {
                insert: Vec3::ZERO,
                align_pt: Some(Vec3::new(20.0, 0.0, 0.0)),
                height: 1.0,
                value: value.into(),
                rotation: 0.0,
                width_factor: 1.0,
                oblique: 0.0,
                style: "Standard".into(),
                halign,
                valign: Default::default(),
                backwards: false,
                upside_down: false,
            };
            d.add(&Space::Model, Common::default(), EntityKind::Text(text)).unwrap();
            assert!(build(&d, &Space::Model, &Options::default()).prims.is_empty(), "{halign:?} {value:?}: nothing is drawn");
            let extents = d.extents(&Space::Model);
            assert!(extents.is_empty(), "{halign:?} {value:?}: extents {extents:?}");
        }
    }
}

/// An underline is drawn below the baseline and an overline above the top of the line: the
/// extents hold them, however the text is justified, for plain text and for Aligned text, plain
/// or mirrored. A toggle that is off again before any character draws nothing and changes nothing.
#[test]
fn text_extents_hold_underlines_and_overlines() {
    use cadcraft_doc::HAlign::{Aligned, Left};
    use cadcraft_doc::VAlign::{Baseline, Bottom, Middle, Top};
    for halign in [Left, Aligned] {
        for valign in [Baseline, Bottom, Middle, Top] {
            for flags in [(false, false), (false, true)] {
                let of = |value: &str| drawn_and_extents_at(halign, valign, value, 1.0, 1.0, 20.0, flags);
                let (plain_drawn, plain_extents) = of("AB");
                // The last underlines only its second letter.
                for value in ["%%uAB", "%%oAB", "%%u%%oAB", "A%%uB"] {
                    let (drawn, extents) = of(value);
                    assert!(
                        drawn.height() > plain_drawn.height(),
                        "{halign:?} {valign:?} {flags:?} {value:?}: the line is drawn outside the letters"
                    );
                    assert!(
                        extents.min.y <= drawn.min.y + 1e-6 && extents.max.y >= drawn.max.y - 1e-6,
                        "{halign:?} {valign:?} {flags:?} {value:?}: drawn {drawn:?} outside extents {extents:?}"
                    );
                }
                let (_, off) = of("%%u%%uAB");
                assert_eq!((off.min.y, off.max.y), (plain_extents.min.y, plain_extents.max.y), "{halign:?} {valign:?} {flags:?}: no line, same box");
            }
        }
    }
}

#[test]
fn hatch_pattern_and_solid() {
    let mut d = Drawing::new_imperial();
    let sq = vec![
        PolyVertex::new(Vec2::new(0.0, 0.0)),
        PolyVertex::new(Vec2::new(4.0, 0.0)),
        PolyVertex::new(Vec2::new(4.0, 4.0)),
        PolyVertex::new(Vec2::new(0.0, 4.0)),
    ];
    let h = Hatch {
        pattern: "ANSI31".into(),
        solid: false,
        loops: vec![HatchLoop { vertices: sq.clone(), outer: true, boundary_flags: None, sources: Vec::new() }],
        scale: 1.0,
        angle: 0.0,
        associative: false,
        style: 0,
        elevation: 0.0,
        gradient: None,
        origin: Vec2::ZERO,
        background: None,
        pattern_lines: Vec::new(),
        pixel_size: None,
    };
    d.add(&Space::Model, Common::default(), EntityKind::Hatch(h.clone())).unwrap();
    let l = build(&d, &Space::Model, &Options::default());
    // 45° lines at 0.125 spacing across a 4x4 square: about 4*sqrt(2)/0.125 ≈ 45 lines.
    assert!(l.prims.len() > 35 && l.prims.len() < 60, "{}", l.prims.len());
    let mut d2 = Drawing::new_imperial();
    d2.add(&Space::Model, Common::default(), EntityKind::Hatch(Hatch { solid: true, pattern: "SOLID".into(), ..h })).unwrap();
    let l2 = build(&d2, &Space::Model, &Options::default());
    assert_eq!(l2.prims.len(), 1);
    assert_eq!(l2.prims[0].kind, Kind::Tris);
}

#[test]
fn raster_draws_pixels() {
    let d = sample();
    let l = build(&d, &Space::Model, &Options::default());
    let v = View::fit(&l.bounds, 200, 200, 0.1);
    let pm = render(&l, &v, &RasterOptions::default()).unwrap();
    let bg = pm.pixels().iter().filter(|p| p.red() == 33).count();
    assert!(bg < 200 * 200);
    // A red pixel exists from the circle.
    assert!(pm.pixels().iter().any(|p| p.red() > 200 && p.green() < 60));
}

#[test]
fn raster_rejects_bad_size() {
    let l = DisplayList::default();
    assert!(render(&l, &View { center: Vec2::ZERO, scale: 1.0, width: 0, height: 10 }, &RasterOptions::default()).is_none());
}

fn layout_with_viewport(vp: cadcraft_doc::Viewport) -> Drawing {
    let mut d = sample(); // line (0,0)-(10,0) and red circle at (5,5) r3
    let paper = Space::Paper("Layout1".into());
    d.add(&paper, Common::default(), EntityKind::Viewport(vp)).unwrap();
    d
}

fn vp(center: Vec2, w: f64, h: f64, view_center: Vec2, view_height: f64, id: u32) -> cadcraft_doc::Viewport {
    cadcraft_doc::Viewport {
        center: center.to3(0.0),
        width: w,
        height: h,
        view_center,
        view_height,
        id,
        locked: false,
        frozen_layers: Vec::new(),
        layer_colors: Vec::new(),
        clip: None,
        on: true,
        ucs: None,
        ucs_per_viewport: false,
        extra: Vec::new(),
        twist: 0.0,
    }
}

#[test]
fn layout_viewport_shows_model_clipped() {
    // Viewport 4x4 paper units centred at (5,4), showing model window centred at (5,5), 8 high:
    // scale 0.5, so model (5,5) → paper (5,4); the visible model window is (1,1)..(9,9).
    let d = layout_with_viewport(vp(Vec2::new(5.0, 4.0), 4.0, 4.0, Vec2::new(5.0, 5.0), 8.0, 2));
    let l = build(&d, &Space::Paper("Layout1".into()), &Options { tolerance: 0.01, ..Default::default() });
    let sheet = l.sheet.unwrap();
    assert!(sheet.size.x > sheet.size.y, "landscape sheet");
    let rect = Bounds2::new(Vec2::new(3.0, 2.0), Vec2::new(7.0, 6.0)).expand(1e-9);
    let content: Vec<&DPrim> = l.prims.iter().filter(|p| p.handle == VIEWPORT_CONTENT).collect();
    assert!(!content.is_empty(), "model geometry is drawn in the viewport");
    for p in &content {
        for q in l.points(p) {
            assert!(rect.contains(*q), "{q:?} outside the viewport");
        }
    }
    // The circle (red) is visible, scaled by 0.5 about the view centre: radius 1.5 around (5,4).
    let red: Vec<Vec2> = content.iter().filter(|p| p.color == Rgb(255, 0, 0)).flat_map(|p| l.points(p).to_vec()).collect();
    assert!(!red.is_empty());
    assert!(red.iter().all(|q| (q.dist(Vec2::new(5.0, 4.0)) - 1.5).abs() < 0.02));
    // The line y=0 maps to paper y=1.5, below the viewport: clipped away entirely.
    assert!(content.iter().filter(|p| p.color != Rgb(255, 0, 0)).all(|p| l.points(p).iter().all(|q| q.y > 1.9)));
    // The border is drawn with the viewport's own handle.
    assert!(l.prims.iter().any(|p| p.handle != VIEWPORT_CONTENT));
}

#[test]
fn layout_viewport_frozen_layer_and_id1() {
    let mut v = vp(Vec2::new(5.0, 4.0), 20.0, 20.0, Vec2::new(5.0, 5.0), 20.0, 2);
    v.frozen_layers = vec!["0".into()];
    let d = layout_with_viewport(v);
    let l = build(&d, &Space::Paper("Layout1".into()), &Options::default());
    assert!(l.prims.iter().all(|p| p.handle != VIEWPORT_CONTENT), "layer 0 is frozen in this viewport");
    // Viewport id 1 (the paper-space view) draws nothing.
    let d = layout_with_viewport(vp(Vec2::new(5.0, 4.0), 20.0, 20.0, Vec2::new(5.0, 5.0), 20.0, 1));
    assert!(build(&d, &Space::Paper("Layout1".into()), &Options::default()).prims.is_empty());
    // Model space never draws viewport contents; plotting skips non-plot layers.
    let mut d = sample();
    d.layer_mut("0").unwrap().plot = false;
    assert!(build_plot(&d, &Space::Model, &Options::default()).prims.is_empty());
    assert!(!build(&d, &Space::Model, &Options::default()).prims.is_empty());
}

#[test]
fn a_layouts_main_viewport_freezes_its_paper_space_layers() {
    let mut d = sample();
    let paper = Space::Paper("Layout1".into());
    d.ensure_layer("PS_HIDDEN");
    d.ensure_layer("VISIBLE");
    let line = |y: f64| EntityKind::Line(cadcraft_doc::Line { a: Vec3::new(0.0, y, 0.0), b: Vec3::new(10.0, y, 0.0) });
    let hidden = d.add(&paper, Common { layer: "PS_HIDDEN".into(), ..Default::default() }, line(1.0)).unwrap();
    let visible = d.add(&paper, Common { layer: "VISIBLE".into(), ..Default::default() }, line(2.0)).unwrap();
    let mut main = vp(Vec2::new(5.0, 4.0), 20.0, 20.0, Vec2::new(5.0, 5.0), 20.0, 1);
    main.frozen_layers = vec!["PS_HIDDEN".into()];
    d.add(&paper, Common::default(), EntityKind::Viewport(main)).unwrap();
    let l = build(&d, &paper, &Options::default());
    let drawn = |h| l.prims.iter().any(|p| p.handle == h);
    assert!(drawn(visible), "a layer the id-1 viewport does not freeze still draws");
    assert!(!drawn(hidden), "a layer frozen in the layout's paper-space viewport is left out");
}

/// The points of each primitive drawn through a viewport.
fn viewport_points(l: &DisplayList) -> Vec<Vec<Vec2>> {
    l.prims.iter().filter(|p| p.handle == VIEWPORT_CONTENT).map(|p| l.points(p).to_vec()).collect()
}

#[test]
fn viewport_contents_can_be_left_out_and_built_for_any_area() {
    let d = layout_with_viewport(vp(Vec2::new(5.0, 4.0), 4.0, 4.0, Vec2::new(5.0, 5.0), 8.0, 2));
    let paper = Space::Paper("Layout1".into());
    let h = d.space(&paper).unwrap().iter().find(|e| matches!(e.kind, EntityKind::Viewport(_))).unwrap().handle;
    let opts = Options { tolerance: 0.01, ..Default::default() };
    // Left out of the layout: only the border remains.
    let skipped = build(&d, &paper, &Options { skip_viewport: Some(h), ..opts.clone() });
    assert!(viewport_points(&skipped).is_empty());
    assert!(skipped.prims.iter().any(|p| p.handle == h));
    // Built for the viewport's own rectangle: what the layout draws there.
    let rect = Bounds2::new(Vec2::new(3.0, 2.0), Vec2::new(7.0, 6.0));
    let full = build(&d, &paper, &opts);
    assert!(!viewport_points(&full).is_empty());
    assert_eq!(viewport_points(&viewport_content(&d, &paper, h, rect, &opts)), viewport_points(&full));
    // Built for a larger area, clipped to it instead of the viewport: the line y=0 (paper y=1.5,
    // below the viewport) is there.
    let wide = viewport_content(&d, &paper, h, rect.expand(2.0), &opts);
    assert!(viewport_points(&wide).iter().any(|pts| pts.iter().all(|q| (q.y - 1.5).abs() < 1e-9)));
    // Not a viewport, or an empty or non-finite area: nothing.
    assert!(viewport_content(&d, &paper, Handle(0xDEAD), rect, &opts).prims.is_empty());
    assert!(viewport_content(&d, &paper, h, Bounds2::EMPTY, &opts).prims.is_empty());
    let nan = Bounds2::new(Vec2::new(f64::NAN, 0.0), Vec2::new(1.0, 1.0));
    assert!(viewport_content(&d, &paper, h, nan, &opts).prims.is_empty());
}

#[test]
fn viewport_contents_built_on_all_cores_match_one_thread() {
    // Enough model objects for the parallel path; plots build on one thread.
    let mut d = layout_with_viewport(vp(Vec2::new(5.0, 4.0), 8.0, 6.0, Vec2::new(30.0, 30.0), 60.0, 2));
    for i in 0..1200 {
        let (x, y) = (f64::from(i % 40) * 1.5, f64::from(i / 40) * 2.0);
        let line = EntityKind::Line(cadcraft_doc::Line { a: Vec3::new(x, y, 0.0), b: Vec3::new(x + 1.0, y + 1.5, 0.0) });
        d.add(&Space::Model, Common::default(), line).unwrap();
    }
    let paper = Space::Paper("Layout1".into());
    let screen = build(&d, &paper, &Options::default());
    let plot = build_plot(&d, &paper, &Options::default());
    let pts = |l: &DisplayList| -> Vec<Vec<Vec2>> {
        let border: Vec<Handle> = d.space(&paper).unwrap().iter().map(|e| e.handle).collect();
        l.prims.iter().filter(|p| !border.contains(&p.handle)).map(|p| l.points(p).to_vec()).collect()
    };
    assert!(pts(&screen).len() > 1000);
    assert_eq!(pts(&screen), pts(&plot));
}

#[test]
fn hostile_viewports_do_not_panic() {
    for v in [
        vp(Vec2::new(f64::NAN, 0.0), 1.0, 1.0, Vec2::ZERO, 1.0, 2),
        vp(Vec2::ZERO, -1.0, 1.0, Vec2::ZERO, 1.0, 2),
        vp(Vec2::ZERO, 1.0, 1.0, Vec2::ZERO, 0.0, 2),
        vp(Vec2::ZERO, 1e308, 1e308, Vec2::new(1e308, -1e308), 1e-308, 2),
        vp(Vec2::ZERO, 1.0, 1.0, Vec2::new(f64::INFINITY, 0.0), 1.0, 2),
    ] {
        let d = layout_with_viewport(v);
        let _ = build(&d, &Space::Paper("Layout1".into()), &Options::default());
    }
}

/// A block line from `a` to `b` (z = 0) with handle `handle`.
fn block_line(handle: u64, a: Vec2, b: Vec2) -> cadcraft_doc::Entity {
    block_entity(handle, Common::default(), EntityKind::Line(cadcraft_doc::Line { a: a.to3(0.0), b: b.to3(0.0) }))
}

/// A block `name` of `n` lines a unit long, 10 units apart along x, at height `y`.
fn spread_block(name: &str, n: u64, y: f64) -> cadcraft_doc::Block {
    let mut blk = cadcraft_doc::Block::new(name);
    for i in 0..n {
        let x = i as f64 * 10.0;
        blk.entities.push(block_line(i + 1, Vec2::new(x, y), Vec2::new(x + 1.0, y)));
    }
    blk
}

/// Paper space "Layout1" holding one viewport 20 x 20 at paper (5, 5) showing the model window
/// of the same size around `view_center` (scale 1: model (x, y) is paper (x, y) + (5, 5) - centre).
fn small_viewport(d: &mut Drawing, view_center: Vec2) -> Space {
    let paper = Space::Paper("Layout1".into());
    d.add(&paper, Common::default(), EntityKind::Viewport(vp(Vec2::new(5.0, 5.0), 20.0, 20.0, view_center, 20.0, 2))).unwrap();
    paper
}

/// The plot of `paper` in a build that may hold at most `max_points` points.
fn plot_within(d: &Drawing, paper: &Space, max_points: usize) -> DisplayList {
    crate::pipeline::build_space_within(d, paper, &Options::default(), true, max_points, MAX_DISPLAY_PRIMS, MAX_DASH_ELEMENTS)
}

/// A block holding a whole site seen through a small viewport (#1719): the objects of the block,
/// and of a block nested in it, that cannot reach the viewport's model window are not built. The
/// build then needs room for what the viewport shows, not for the whole block: before, every
/// line was built and clipped away afterwards, and a build with room for a few hundred points
/// was spent by the block and left the lines in the window out.
#[test]
fn a_block_seen_through_a_small_viewport_builds_only_what_reaches_it() {
    let mut d = Drawing::new_imperial();
    d.blocks.insert("NESTED".into(), std::sync::Arc::new(spread_block("NESTED", 3_000, 2.0)));
    let mut site = spread_block("SITE", 10_000, 0.0);
    site.entities.push(block_entity(100_000, Common::default(), insert_of("NESTED")));
    d.blocks.insert("SITE".into(), std::sync::Arc::new(site));
    d.add(&Space::Model, Common::default(), insert_of("SITE")).unwrap();
    // The window -14..6 along x (with its slack -15..7): only the line at x = 0 of each block
    // reaches it, at paper x 9..10.
    let paper = small_viewport(&mut d, Vec2::new(-4.0, 0.0));
    // 26 000 points in the block; room for 500.
    let l = plot_within(&d, &paper, 500);
    assert!(!l.truncated, "the build was spent by block contents outside the viewport");
    let mut pts = viewport_points(&l);
    pts.sort_by(|a, b| a[0].y.total_cmp(&b[0].y));
    assert_eq!(pts, vec![vec![Vec2::new(9.0, 5.0), Vec2::new(10.0, 5.0)], vec![Vec2::new(9.0, 7.0), Vec2::new(10.0, 7.0)]]);
    // The whole build draws the same.
    let full = plot_within(&d, &paper, MAX_DISPLAY_POINTS);
    assert_eq!(viewport_points(&full).len(), 2);
}

/// Splines in a block are culled too, by the box of their control points.
#[test]
fn splines_in_a_block_are_culled_by_their_control_points() {
    let mut d = Drawing::new_imperial();
    let mut blk = cadcraft_doc::Block::new("SPL");
    for i in 0..1_000u64 {
        let x = i as f64 * 10.0;
        let s = cadcraft_geom::Spline::from_control(vec![Vec2::new(x, 0.0), Vec2::new(x + 1.0, 3.0), Vec2::new(x + 2.0, 0.0)], 2);
        blk.entities.push(block_entity(i + 1, Common::default(), EntityKind::Spline(s)));
    }
    d.blocks.insert("SPL".into(), std::sync::Arc::new(blk));
    d.add(&Space::Model, Common::default(), insert_of("SPL")).unwrap();
    // As above: only the first spline reaches the window.
    let paper = small_viewport(&mut d, Vec2::new(-4.0, 0.0));
    let l = plot_within(&d, &paper, 500);
    assert!(!l.truncated, "the build was spent by splines outside the viewport");
    assert_eq!(viewport_points(&l).len(), 1);
}

/// The rendered sample can round outside the control box, then appear in a small viewport
/// after the block's large origin has been subtracted.
#[test]
fn a_rounded_spline_sample_can_reach_beyond_its_control_box() {
    let d = Drawing::new_metric();
    let x = 1.1e16;
    let s = cadcraft_geom::Spline::from_control(vec![Vec2::new(x, 0.0), Vec2::new(x, 1.0)], 1);
    let xf = Mat3 { e: -x, ..Mat3::IDENTITY };
    let sample = xf.apply(s.eval(9.0 / 63.0));
    let win = Bounds2::new(Vec2::new(1.5, 0.0), Vec2::new(2.5, 1.0));
    assert!(win.intersects(&Bounds2::new(sample, sample)));
    let e = block_entity(1, Common::default(), EntityKind::Spline(s));
    assert!(Cull::new(&d, win, &Mat3::IDENTITY).reaches(&e, &xf, 1));
}

/// A spline retained by the local bound must still draw through the layout clip. The line
/// keeps the reference visible to the outer viewport filter and supplies a non-empty control.
#[test]
fn a_layout_viewport_keeps_a_spline_near_a_rounded_block_origin() {
    let point_count = |include_spline: bool| {
        let mut d = Drawing::new_metric();
        let x = 1.1e16;
        let mut blk = cadcraft_doc::Block::new("LOCAL");
        blk.base = Vec3::new(x, 0.0, 0.0);
        blk.entities.push(block_line(1, Vec2::new(x + 2.0, 0.25), Vec2::new(x + 2.0, 0.75)));
        if include_spline {
            let spline = cadcraft_geom::Spline::from_control(vec![Vec2::new(x, 0.0), Vec2::new(x, 1.0)], 1);
            blk.entities.push(block_entity(2, Common::default(), EntityKind::Spline(spline)));
        }
        d.blocks.insert("LOCAL".into(), std::sync::Arc::new(blk));
        d.add(&Space::Model, Common::default(), insert_of("LOCAL")).unwrap();
        let paper = Space::Paper("Layout1".into());
        let viewport = vp(Vec2::ZERO, 1.0, 1.0, Vec2::new(2.0, 0.5), 1.0, 2);
        d.add(&paper, Common::default(), EntityKind::Viewport(viewport)).unwrap();
        viewport_point_count(&d, &paper, &Options::default(), false)
    };
    let line_only = point_count(false);
    assert!(line_only > 0, "the line reaches the layout viewport");
    assert!(point_count(true) > line_only, "the spline samples also reach the layout viewport");
}

/// Each copy of a MINSERT array is culled on its own: a copy far from the window builds nothing,
/// the one the window shows draws its line there.
#[test]
fn minsert_copies_outside_a_viewport_are_not_built() {
    let mut d = Drawing::new_imperial();
    d.blocks.insert("SITE".into(), std::sync::Arc::new(spread_block("SITE", 2_000, 0.0)));
    let EntityKind::Insert(mut ins) = insert_of("SITE") else { panic!("an insert") };
    (ins.cols, ins.col_spacing) = (5, 100_000.0);
    d.add(&Space::Model, Common::default(), EntityKind::Insert(ins)).unwrap();
    // The window around the third copy's first line, as in the test above.
    let paper = small_viewport(&mut d, Vec2::new(200_000.0 - 4.0, 0.0));
    let l = plot_within(&d, &paper, 500);
    assert!(!l.truncated, "the build was spent by copies outside the viewport");
    assert_eq!(viewport_points(&l), vec![vec![Vec2::new(9.0, 5.0), Vec2::new(10.0, 5.0)]]);
}

/// Culling goes by where an object draws, through the reference's scale and rotation: a line far
/// from the window in block coordinates that a turned, scaled reference brings into it is drawn.
#[test]
fn a_turned_scaled_reference_is_culled_where_it_draws() {
    let mut d = Drawing::new_imperial();
    let mut blk = cadcraft_doc::Block::new("B");
    // Block (50, 0)-(60, 0), turned 90 degrees and scaled 0.1: model (0, 5)-(0, 6).
    blk.entities.push(block_line(1, Vec2::new(50.0, 0.0), Vec2::new(60.0, 0.0)));
    // Block (0, -2)-(0, 2), in the window as it stands: model (0.2, 0)-(-0.2, 0).
    blk.entities.push(block_line(2, Vec2::new(0.0, -2.0), Vec2::new(0.0, 2.0)));
    d.blocks.insert("B".into(), std::sync::Arc::new(blk));
    let EntityKind::Insert(mut ins) = insert_of("B") else { panic!("an insert") };
    ins.rotation = std::f64::consts::FRAC_PI_2;
    ins.scale = Vec3::new(0.1, 0.1, 1.0);
    d.add(&Space::Model, Common::default(), EntityKind::Insert(ins)).unwrap();
    let paper = small_viewport(&mut d, Vec2::ZERO);
    let pts = viewport_points(&plot_within(&d, &paper, MAX_DISPLAY_POINTS));
    let at = |p: &[Vec2], a: Vec2, b: Vec2| p.len() == 2 && p[0].dist(a) < 1e-9 && p[1].dist(b) < 1e-9;
    assert!(pts.iter().any(|p| at(p, Vec2::new(5.0, 10.0), Vec2::new(5.0, 11.0))), "{pts:?}");
    assert_eq!(pts.len(), 2, "{pts:?}");
}

/// Hostile reference scales (not a number, near `f64::MAX`, zero): culling measures nothing it
/// can't and the build doesn't panic. A shape whose box overflows through its transform (a circle
/// scaled 1e308 along y: its box's corners are infinite, the ellipse still crosses the window) is
/// built, not skipped (#1719).
#[test]
fn culling_hostile_reference_transforms_draws_rather_than_skips() {
    for scale in [Vec3::new(f64::NAN, 1.0, 1.0), Vec3::new(1e308, 1e308, 1.0), Vec3::new(0.0, 0.0, 1.0)] {
        let mut d = Drawing::new_imperial();
        let mut blk = cadcraft_doc::Block::new("B");
        blk.entities.push(block_line(1, Vec2::new(-1.0, -1.0), Vec2::new(1.0, 1.0)));
        d.blocks.insert("B".into(), std::sync::Arc::new(blk));
        let EntityKind::Insert(mut ins) = insert_of("B") else { panic!("an insert") };
        ins.scale = scale;
        d.add(&Space::Model, Common::default(), EntityKind::Insert(ins)).unwrap();
        let paper = small_viewport(&mut d, Vec2::ZERO);
        let _ = plot_within(&d, &paper, MAX_DISPLAY_POINTS);
    }
    let mut d = Drawing::new_imperial();
    let mut tall = cadcraft_doc::Block::new("TALL");
    let red = Common { color: Color::Index(1), ..Common::default() };
    tall.entities.push(block_entity(1, red, EntityKind::Circle(cadcraft_doc::Circle { center: Vec3::ZERO, radius: 2.0 })));
    d.blocks.insert("TALL".into(), std::sync::Arc::new(tall));
    let EntityKind::Insert(mut ins) = insert_of("TALL") else { panic!("an insert") };
    ins.scale = Vec3::new(1.0, 1e308, 1.0);
    // Nested, under a reference that reaches the window with a line of its own.
    let mut outer = cadcraft_doc::Block::new("OUTER");
    outer.entities.push(block_line(1, Vec2::new(-1.0, -5.0), Vec2::new(1.0, -5.0)));
    outer.entities.push(block_entity(2, Common::default(), EntityKind::Insert(ins)));
    d.blocks.insert("OUTER".into(), std::sync::Arc::new(outer));
    d.add(&Space::Model, Common::default(), insert_of("OUTER")).unwrap();
    let paper = small_viewport(&mut d, Vec2::ZERO);
    let l = plot_within(&d, &paper, MAX_DISPLAY_POINTS);
    assert!(l.prims.iter().any(|p| p.handle == VIEWPORT_CONTENT && p.color == Rgb(255, 0, 0)), "the ellipse crossing the window is drawn");
}

/// A model window whose corners overflow on paper (a viewport over an area near `f64::MAX`) culls
/// nothing: a box of the corners that stayed finite covers only part of it (#1719).
#[test]
fn a_viewport_window_overflowing_on_paper_culls_nothing() {
    let mut d = Drawing::new_imperial();
    let mut blk = cadcraft_doc::Block::new("B");
    blk.entities.push(block_line(1, Vec2::new(0.0, 0.0), Vec2::new(1.0, 1.0)));
    d.blocks.insert("B".into(), std::sync::Arc::new(blk));
    d.add(&Space::Model, Common::default(), insert_of("B")).unwrap();
    let center = Vec2::new(1e308, 1e308);
    let half = Vec2::new(0.75e308, 0.75e308);
    let area = Bounds2::new(center - half, center + half);
    assert!(area.min.is_finite() && area.max.is_finite(), "a finite area");
    let paper = Space::Paper("Layout1".into());
    d.add(&paper, Common::default(), EntityKind::Viewport(vp(center, 20.0, 20.0, Vec2::ZERO, 20.0, 2))).unwrap();
    let h = d.space(&paper).unwrap().iter().find(|e| matches!(e.kind, EntityKind::Viewport(_))).unwrap().handle;
    // The window with its slack reaches past f64::MAX on paper; the block sits at its centre.
    let l = viewport_content(&d, &paper, h, area, &Options::default());
    assert!(!viewport_points(&l).is_empty(), "the block at the visible centre is drawn");
}

/// Only plain shapes are culled by their box: a nested reference is drawn whatever its box, since
/// a block's box leaves out what has none (an XLINE through the window, inside a block whose
/// other contents are far away), and its own shapes are culled in turn.
#[test]
fn a_nested_block_is_not_culled_by_its_box() {
    let mut d = Drawing::new_imperial();
    let mut inner = cadcraft_doc::Block::new("INNER");
    inner.entities.push(block_line(1, Vec2::new(1e6, 0.0), Vec2::new(1e6 + 1.0, 0.0)));
    let xline = cadcraft_doc::RayLine { base: Vec3::ZERO, dir: Vec3::new(1.0, 1.0, 0.0) };
    inner.entities.push(block_entity(2, Common { color: Color::Index(1), ..Common::default() }, EntityKind::XLine(xline)));
    d.blocks.insert("INNER".into(), std::sync::Arc::new(inner));
    let mut outer = cadcraft_doc::Block::new("OUTER");
    outer.entities.push(block_line(1, Vec2::new(-1.0, -5.0), Vec2::new(1.0, -5.0)));
    outer.entities.push(block_entity(2, Common::default(), insert_of("INNER")));
    d.blocks.insert("OUTER".into(), std::sync::Arc::new(outer));
    d.add(&Space::Model, Common::default(), insert_of("OUTER")).unwrap();
    let paper = small_viewport(&mut d, Vec2::ZERO);
    let l = plot_within(&d, &paper, MAX_DISPLAY_POINTS);
    assert!(l.prims.iter().any(|p| p.handle == VIEWPORT_CONTENT && p.color == Rgb(255, 0, 0)), "the construction line is drawn");
}

/// A wide polyline's mitred corner reaches past the box of its segments: it is not culled by that
/// box. Its corner at (100, 0) between segments 20 wide points out to about (136, -10), and the
/// window sees the point only.
#[test]
fn a_wide_polyline_in_a_block_is_not_culled_by_its_box() {
    // The width for the whole polyline, or each segment's own.
    for (const_width, own) in [(20.0, 0.0), (0.0, 20.0)] {
        let mut d = Drawing::new_imperial();
        let mut blk = cadcraft_doc::Block::new("B");
        let vertices = [(0.0, 0.0), (100.0, 0.0), (0.0, 60.0)]
            .map(|(x, y)| PolyVertex { start_width: own, end_width: own, ..PolyVertex::new(Vec2::new(x, y)) })
            .to_vec();
        let wide = cadcraft_doc::LwPolyline { vertices, closed: false, const_width, elevation: 0.0, plinegen: false };
        blk.entities.push(block_entity(1, Common { color: Color::Index(1), ..Common::default() }, EntityKind::LwPolyline(wide)));
        // Something of the block in the window, so the reference itself is drawn.
        blk.entities.push(block_line(2, Vec2::new(120.0, -12.0), Vec2::new(121.0, -12.0)));
        d.blocks.insert("B".into(), std::sync::Arc::new(blk));
        d.add(&Space::Model, Common::default(), insert_of("B")).unwrap();
        let paper = small_viewport(&mut d, Vec2::new(124.0, -10.0));
        let l = plot_within(&d, &paper, MAX_DISPLAY_POINTS);
        let red = l.prims.iter().any(|p| p.handle == VIEWPORT_CONTENT && p.color == Rgb(255, 0, 0));
        assert!(red, "width {const_width} / {own}: the mitred corner is drawn");
    }
}

/// A model-space reference to a block holding nothing with a box (only an XLINE) is drawn: an
/// object without a box is not culled at the top level either.
#[test]
fn a_reference_without_a_box_is_drawn_through_a_viewport() {
    let mut d = Drawing::new_imperial();
    let mut blk = cadcraft_doc::Block::new("X");
    let xline = cadcraft_doc::RayLine { base: Vec3::ZERO, dir: Vec3::new(1.0, 1.0, 0.0) };
    blk.entities.push(block_entity(1, Common::default(), EntityKind::XLine(xline)));
    d.blocks.insert("X".into(), std::sync::Arc::new(blk));
    d.add(&Space::Model, Common::default(), insert_of("X")).unwrap();
    let paper = small_viewport(&mut d, Vec2::ZERO);
    assert!(!viewport_points(&plot_within(&d, &paper, MAX_DISPLAY_POINTS)).is_empty());
}

/// A linetype whose text, "GAS" five units high, stands above the line it decorates.
fn gas_text_linetype() -> cadcraft_doc::Linetype {
    use cadcraft_doc::DashElement;
    let text = DashElement { text: Some("GAS".into()), style: Some("Standard".into()), scale: 5.0, ..DashElement::dash(-12.0) };
    cadcraft_doc::Linetype { name: "GAS".into(), description: String::new(), pattern: vec![DashElement::dash(5.0), text, DashElement::dash(-2.0)] }
}

/// A linetype whose shape element, a 2 x 2 box scaled to 10 units, stands above the line it decorates.
fn fence_shape_linetype() -> cadcraft_doc::Linetype {
    use cadcraft_doc::DashElement;
    static REGISTERED: std::sync::Once = std::sync::Once::new();
    REGISTERED.call_once(|| {
        let src = "*130,7,BOX
1,020,024,028,02C,2,020,0
";
        cadcraft_fonts::shx::register("cadcraft-render-cull.shx", &cadcraft_fonts::shx::compile(src).unwrap()).unwrap();
    });
    let shape = DashElement { shape: Some(130), style: Some("cadcraft-render-cull.shx".into()), scale: 5.0, ..DashElement::dash(-12.0) };
    cadcraft_doc::Linetype { name: "FENCE".into(), description: String::new(), pattern: vec![DashElement::dash(5.0), shape, DashElement::dash(-2.0)] }
}

/// Points drawn through the one viewport of `paper`.
fn viewport_point_count(d: &Drawing, paper: &Space, opts: &Options, plotting: bool) -> usize {
    let l = crate::pipeline::build_space_within(d, paper, opts, plotting, MAX_DISPLAY_POINTS, MAX_DISPLAY_PRIMS, MAX_DASH_ELEMENTS);
    viewport_points(&l).iter().map(Vec::len).sum()
}

/// A drawing whose model space holds one reference to block OUTER: a line inside the viewport's
/// window, and a reference (with properties `inner`) to block INNER, which holds `subject`. Paper
/// space "Layout1" shows model y 2..12 and x around 10 as `width` wide (5..15 for 10) at scale 1.
fn nested_subject(subject: Option<(Common, EntityKind)>, inner: Common, width: f64, prepare: impl Fn(&mut Drawing)) -> (Drawing, Space) {
    let mut d = Drawing::new_metric();
    d.header.set_i64("PSLTSCALE", 0);
    prepare(&mut d);
    let mut inner_blk = cadcraft_doc::Block::new("INNER");
    if let Some((c, k)) = subject {
        inner_blk.entities.push(block_entity(1, c, k));
    }
    d.blocks.insert("INNER".into(), std::sync::Arc::new(inner_blk));
    let mut outer = cadcraft_doc::Block::new("OUTER");
    outer.entities.push(block_line(2, Vec2::new(10.0, 10.0), Vec2::new(11.0, 10.0)));
    outer.entities.push(block_entity(3, inner, insert_of("INNER")));
    d.blocks.insert("OUTER".into(), std::sync::Arc::new(outer));
    d.add(&Space::Model, Common::default(), insert_of("OUTER")).unwrap();
    let paper = Space::Paper("Layout1".into());
    d.add(&paper, Common::default(), EntityKind::Viewport(vp(Vec2::new(50.0, 50.0), width, 10.0, Vec2::new(10.0, 7.0), 10.0, 2))).unwrap();
    (d, paper)
}

/// A line in a nested block whose effective linetype has text is built even when only its text
/// reaches the viewport (#3898): the line, y = 0 across x 0..20, lies below the window (y 2..12),
/// its text above it does not. The linetype is the line's own, its layer's, that of the layer of
/// the reference it is on layer 0 in, the reference's (ByBlock), or a plot style's in place of
/// the line's (by colour or by name). The same line drawn continuous is still culled.
#[test]
fn a_decorated_linetype_in_a_nested_block_draws_where_only_its_text_shows() {
    let line = || EntityKind::Line(cadcraft_doc::Line { a: Vec3::ZERO, b: Vec3::new(20.0, 0.0, 0.0) });
    let gas_layers = |d: &mut Drawing| {
        d.linetypes.push(gas_text_linetype());
        d.linetypes.push(fence_shape_linetype());
        d.layers.push(cadcraft_doc::Layer { name: "PIPES".into(), linetype: "GAS".into(), ..Default::default() });
    };
    let lt = |name: &str| Common { linetype: name.into(), ..Default::default() };
    let gas_style = cadcraft_doc::PlotStyleTable::color_dependent("gas.ctb", "", |i| {
        (i == 1).then(|| cadcraft_doc::PlotStyle { linetype: Some("GAS".into()), ..Default::default() })
    });
    let styled = Options { plot_style_table: Some(std::sync::Arc::new(gas_style)), ..Default::default() };
    let gas_named = cadcraft_doc::PlotStyleTable::named(
        "gas.stb",
        "",
        vec![cadcraft_doc::PlotStyle { linetype: Some("GAS".into()), ..cadcraft_doc::PlotStyle::object("Gas") }],
    );
    let named = Options { plot_style_table: Some(std::sync::Arc::new(gas_named)), ..Default::default() };
    let plain = Options::default();
    let cases: [(&str, Common, Common, &Options); 7] = [
        ("own", lt("GAS"), Common::default(), &plain),
        ("shape", lt("FENCE"), Common::default(), &plain),
        ("layer", Common { layer: "PIPES".into(), ..Default::default() }, Common::default(), &plain),
        ("reference's layer", Common::default(), Common { layer: "PIPES".into(), ..Default::default() }, &plain),
        ("ByBlock", lt("ByBlock"), lt("GAS"), &plain),
        ("plot style", Common { color: Color::Index(1), ..lt("Continuous") }, Common::default(), &styled),
        ("named plot style", Common { plot_style: "Gas".into(), ..lt("Continuous") }, Common::default(), &named),
    ];
    for (name, own, inner, opts) in cases {
        for plotting in [false, true] {
            let points = |subject: Option<Common>| {
                // Width 12 (not 10): the Hershey 'G' inks a hair right of its
                // origin, so at width 10 its strokes fall just past the window edge.
                let (d, paper) = nested_subject(subject.map(|c| (c, line())), inner.clone(), 12.0, gas_layers);
                viewport_point_count(&d, &paper, opts, plotting)
            };
            let without = points(None);
            assert!(points(Some(own.clone())) > without, "{name}, plotting {plotting}: the linetype text is left out");
            if !name.ends_with("plot style") {
                assert_eq!(points(Some(lt("Continuous"))), without, "{name}, plotting {plotting}: a continuous line below the window draws");
            }
        }
    }
}

/// A plot style whose linetype is a standard one with text that the drawing does not hold (FENCELINE1,
/// a circle between dashes) keeps a block line whose text alone reaches the viewport (#3898): the
/// drawing has no decorated linetype of its own, so only the style can tell.
#[test]
fn a_plot_style_linetype_from_the_library_keeps_its_text_inside_a_viewport() {
    let fence = cadcraft_doc::PlotStyleTable::color_dependent("fence.ctb", "", |i| {
        (i == 1).then(|| cadcraft_doc::PlotStyle { linetype: Some("FENCELINE1".into()), ..Default::default() })
    });
    let opts = Options { plot_style_table: Some(std::sync::Arc::new(fence)), ..Default::default() };
    // The window is x 5..15, y 2..12 and the build culls to it with a margin of 5% of its size, 0.5,
    // so the box test culls the line at y = 1.2 (it keeps y >= 1.5). LTSCALE 2 makes the "o" of
    // FENCELINE1 reach 1.6 above the line, to 2.8: past the window's edge at 2 (at LTSCALE 1 it
    // reaches 0.8, short of it, and the line would have nothing to keep), so the text alone is in
    // the window. The pattern repeats every 48 and the line starts at x = -4 so that a circle falls
    // between x 5 and 15 (found by scanning the start; a start that puts every circle outside the
    // window draws nothing). A window much larger than this one would keep the line in its margin.
    let line = EntityKind::Line(cadcraft_doc::Line { a: Vec3::new(-4.0, 1.2, 0.0), b: Vec3::new(196.0, 1.2, 0.0) });
    for plotting in [false, true] {
        let points = |subject: Option<Common>| {
            let (d, paper) = nested_subject(subject.map(|c| (c, line.clone())), Common::default(), 10.0, |d| d.header.set_f64("LTSCALE", 2.0));
            viewport_point_count(&d, &paper, &opts, plotting)
        };
        let without = points(None);
        assert!(
            points(Some(Common { color: Color::Index(1), ..Default::default() })) > without,
            "plotting {plotting}: the style's linetype text is left out"
        );
        assert_eq!(
            points(Some(Common { color: Color::Index(2), ..Default::default() })),
            without,
            "plotting {plotting}: a line the style leaves alone draws"
        );
    }
}

/// A viewport far from the origin loses the size of its model window to rounding (both x edges
/// of a 1 x 1 area at 1e16 are 1e16): the window mapped back to paper is a point, which a line the
/// clip keeps does not meet. A block object the viewport shows is drawn all the same (#3898).
#[test]
fn a_viewport_window_that_rounds_to_nothing_culls_nothing() {
    let points = |with_line: bool| {
        let mut d = Drawing::new_metric();
        let mut blk = cadcraft_doc::Block::new("B");
        if with_line {
            blk.entities.push(block_line(1, Vec2::new(0.25, 0.0), Vec2::new(0.5, 0.0)));
        }
        d.blocks.insert("B".into(), std::sync::Arc::new(blk));
        let EntityKind::Insert(mut ins) = insert_of("B") else { panic!("an insert") };
        ins.insert = Vec3::new(1e16, 0.0, 0.0);
        d.add(&Space::Model, Common::default(), EntityKind::Insert(ins)).unwrap();
        let paper = Space::Paper("Layout1".into());
        d.add(&paper, Common::default(), EntityKind::Viewport(vp(Vec2::new(50.0, 50.0), 1.0, 1.0, Vec2::new(1e16, 0.0), 1.0, 2))).unwrap();
        viewport_point_count(&d, &paper, &Options::default(), false)
    };
    assert!(points(true) > points(false), "the line the clip keeps is culled");
}

/// A spline whose weights are so small that the evaluator returns its unnormalised sum draws
/// where its control box is not: it is not culled by that box (#3898). A block line puts the
/// reference through the top-level filter.
#[test]
fn a_spline_with_tiny_weights_is_not_culled_by_its_control_box() {
    let points = |tiny: bool| {
        let mut d = Drawing::new_metric();
        let mut blk = cadcraft_doc::Block::new("B");
        blk.entities.push(block_line(1, Vec2::new(1.0, 0.0), Vec2::new(1.1, 0.0)));
        if tiny {
            let mut s = cadcraft_geom::Spline::from_control(vec![Vec2::new(1e301, 0.0), Vec2::new(2e301, 0.0)], 1);
            s.weights = vec![1e-301, 1e-301];
            blk.entities.push(block_entity(2, Common::default(), EntityKind::Spline(s)));
        }
        d.blocks.insert("B".into(), std::sync::Arc::new(blk));
        d.add(&Space::Model, Common::default(), insert_of("B")).unwrap();
        let paper = small_viewport(&mut d, Vec2::new(1.5, 0.0));
        viewport_point_count(&d, &paper, &Options::default(), false)
    };
    assert!(points(true) > points(false), "the spline's run inside the window is culled");
}

/// A first knot span just over 1e-300 wide: the evaluator's denominators are rounded differences
/// and can come out at or under 1e-300 at some samples, which are the origin. The span must have
/// a margin over 1e-300 to be culled by the control box (#3898).
#[test]
fn a_spline_with_a_knot_span_just_over_the_evaluators_limit_is_not_culled_by_its_control_box() {
    let (a, b) = (-5.635893413755334e-301, 4.364106586244667e-301);
    let points = |with_spline: bool| {
        let mut d = Drawing::new_metric();
        let mut blk = cadcraft_doc::Block::new("B");
        // A line near the origin puts the reference through the top-level filter, which measures
        // the spline by sampling.
        blk.entities.push(block_line(2, Vec2::new(1.0, 0.0), Vec2::new(1.1, 0.0)));
        if with_spline {
            let s = cadcraft_geom::Spline {
                degree: 1,
                knots: vec![a, a, b, b],
                control: vec![Vec2::new(1000.0, 0.0), Vec2::new(2000.0, 0.0)],
                ..Default::default()
            };
            assert!(s.is_valid(), "the spline is accepted");
            blk.entities.push(block_entity(1, Common::default(), EntityKind::Spline(s)));
        }
        d.blocks.insert("B".into(), std::sync::Arc::new(blk));
        d.add(&Space::Model, Common::default(), insert_of("B")).unwrap();
        // The window around the origin, not around the control points.
        let paper = small_viewport(&mut d, Vec2::ZERO);
        viewport_point_count(&d, &paper, &Options::default(), false)
    };
    assert!(points(true) > points(false), "the spline's stroke to the origin is culled");
}

/// A spline whose weights overflow the weighted sum of the evaluator (all `f64::MAX`) evaluates to
/// the block origin at some samples, with control points inside the unit box: the strokes to the
/// origin are drawn, so the control box does not hold what the spline draws. A spline with
/// weights is not culled by it (#3898).
#[test]
fn a_spline_with_huge_weights_is_not_culled_by_its_control_box() {
    let points = |with_spline: bool| {
        let mut d = Drawing::new_metric();
        let mut blk = cadcraft_doc::Block::new("B");
        if with_spline {
            let control = vec![Vec2::new(0.1, 0.1), Vec2::new(0.3, 0.5), Vec2::new(0.5, 0.1)];
            let s = cadcraft_geom::Spline {
                degree: 2,
                knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
                control,
                weights: vec![f64::MAX; 3],
                ..Default::default()
            };
            assert!(s.is_valid(), "the spline is accepted");
            blk.entities.push(block_entity(1, Common::default(), EntityKind::Spline(s)));
        }
        d.blocks.insert("B".into(), std::sync::Arc::new(blk));
        let EntityKind::Insert(mut ins) = insert_of("B") else { panic!("an insert") };
        ins.scale = Vec3::new(100.0, 100.0, 100.0);
        d.add(&Space::Model, Common::default(), EntityKind::Insert(ins)).unwrap();
        // The window x, y -5..5 (the control box, scaled, is 10..50).
        let paper = Space::Paper("Layout1".into());
        d.add(&paper, Common::default(), EntityKind::Viewport(vp(Vec2::new(50.0, 50.0), 10.0, 10.0, Vec2::ZERO, 10.0, 2))).unwrap();
        viewport_point_count(&d, &paper, &Options::default(), false)
    };
    assert!(points(true) > points(false), "the spline's strokes to the origin are culled");
}

/// An extra end knot must leave the curve visible near its controls without drawing a
/// diagonal across the window halfway to the block origin (#4022).
#[test]
fn an_empty_last_knot_span_does_not_draw_a_stroke_to_the_block_origin() {
    let knots = [0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
    let on_curve = Vec2::new(101.0, 100.0);
    assert!(spline_stroke_points_at(true, &knots, on_curve) > spline_stroke_points_at(false, &knots, on_curve));
    assert_eq!(spline_stroke_points(true, &knots), spline_stroke_points(false, &knots));
}

/// With no positive knot span, every sample is at the block origin even though all the
/// controls are outside the viewport (#3898).
#[test]
fn a_spline_with_a_zero_width_domain_is_not_culled_by_its_control_box() {
    let points = |with_spline| spline_stroke_points_at(with_spline, &[0.0; 6], Vec2::ZERO);
    assert!(points(true) > points(false), "the spline's samples at the origin are culled");
}

/// If the last non-empty span is narrower than the evaluator's 1e-300, its samples still
/// reach the origin. The control box must not cull the stroke across the window (#3898).
#[test]
fn a_spline_with_an_empty_last_knot_span_is_not_culled_by_its_control_box() {
    let knots = [-1.0, -1.0, -1.0, 0.0, 1e-301, 1e-301, 1e-301, 1e-301];
    assert!(spline_stroke_points(true, &knots) > spline_stroke_points(false, &knots), "the spline's stroke across the window is culled");
}

/// The same for a first knot span narrower than the evaluator's 1e-300 (its start is the origin).
#[test]
fn a_spline_with_a_tiny_first_knot_span_is_not_culled_by_its_control_box() {
    let knots = [0.0, 0.0, 0.0, 1e-301, 1.0, 1.0, 1.0];
    assert!(spline_stroke_points(true, &knots) > spline_stroke_points(false, &knots), "the spline's stroke across the window is culled");
}

/// The same for knots whose differences overflow: the basis denominators are infinite, so the
/// first sample is the origin.
#[test]
fn a_spline_with_overflowing_knot_differences_is_not_culled_by_its_control_box() {
    let knots = [-1e308, -1e308, 0.0, 1e308, 1e308, 1e308];
    assert!(spline_stroke_points(true, &knots) > spline_stroke_points(false, &knots), "the spline's stroke across the window is culled");
}

/// Points drawn in a viewport halfway between the controls and the block origin.
fn spline_stroke_points(with_spline: bool, knots: &[f64]) -> usize {
    spline_stroke_points_at(with_spline, knots, Vec2::new(50.0, 50.0))
}

fn spline_stroke_points_at(with_spline: bool, knots: &[f64], center: Vec2) -> usize {
    let mut d = Drawing::new_metric();
    let mut blk = cadcraft_doc::Block::new("B");
    // Keep the block visible to the outer filter when the spline's bounds miss the origin.
    blk.entities.push(block_line(2, Vec2::new(1.0, 0.0), Vec2::new(1.1, 0.0)));
    if with_spline {
        let controls = [(100.0, 100.0), (101.0, 101.0), (102.0, 100.0), (103.0, 100.0), (104.0, 100.0)].map(|(x, y)| Vec2::new(x, y));
        let s = cadcraft_geom::Spline { degree: 2, knots: knots.to_vec(), control: controls[..knots.len() - 3].to_vec(), ..Default::default() };
        assert!(s.is_valid(), "the knot vector is accepted");
        blk.entities.push(block_entity(1, Common::default(), EntityKind::Spline(s)));
    }
    d.blocks.insert("B".into(), std::sync::Arc::new(blk));
    d.add(&Space::Model, Common::default(), insert_of("B")).unwrap();
    let paper = small_viewport(&mut d, center);
    viewport_point_count(&d, &paper, &Options::default(), false)
}

/// A reference to a block of `objects` lines, 50 copies of it, for the cancellation tests: the
/// lines lie at `y` (100: outside the 0..10 window the cull uses, 5: inside it), `clipped` gives
/// the reference an XCLIP boundary (so each copy has a clip region and a frame) and `attribute`
/// an attribute.
fn fifty_copies(objects: u64, y: f64, clipped: bool, attribute: bool) -> (Drawing, Entity, cadcraft_doc::Insert) {
    let mut d = Drawing::new_imperial();
    let mut blk = cadcraft_doc::Block::new("B");
    for i in 0..objects {
        blk.entities.push(block_line(i + 1, Vec2::new(1.0 + i as f64 * 0.1, y), Vec2::new(1.05 + i as f64 * 0.1, y)));
    }
    d.blocks.insert("B".into(), std::sync::Arc::new(blk));
    let EntityKind::Insert(mut ins) = insert_of("B") else { panic!("an insert") };
    (ins.cols, ins.col_spacing) = (50, 1.0);
    if attribute {
        ins.attribs.push(attrib("TAG"));
    }
    if clipped {
        ins.clip = Some(cadcraft_doc::ClipBoundary::new(vec![Vec2::new(-1.0, -1.0), Vec2::new(10.0, 10.0)]));
    }
    let e = block_entity(99, Common::default(), EntityKind::Insert(ins.clone()));
    (d, e, ins)
}

/// What `insert` of `ins` builds in a build with `opts`, room for `max_prims` primitives and
/// culling to the window 0..10, with `on_reach` called for each object the cull is asked about.
/// Calls `insert` directly, since `entity` stops a cancelled build before it. Returns the visits
/// charged, what was drawn (primitives, vertices and texts) and whether the list is truncated.
fn insert_built(
    d: &Drawing,
    e: &Entity,
    ins: &cadcraft_doc::Insert,
    opts: &Options,
    max_prims: usize,
    on_reach: Option<Box<dyn Fn(&Entity)>>,
) -> (usize, usize, bool) {
    insert_built_within(d, e, ins, opts, max_prims, on_reach, None)
}

/// [`insert_built`] with `shared`, if given, as the build's shared block-expansion count (the
/// build stops once it reaches [`MAX_BLOCK_EXPANSION`]).
fn insert_built_within(
    d: &Drawing,
    e: &Entity,
    ins: &cadcraft_doc::Insert,
    opts: &Options,
    max_prims: usize,
    on_reach: Option<Box<dyn Fn(&Entity)>>,
    shared: Option<&std::sync::atomic::AtomicUsize>,
) -> (usize, usize, bool) {
    let (points, prims, dashes) =
        (std::sync::atomic::AtomicUsize::new(0), std::sync::atomic::AtomicUsize::new(0), std::sync::atomic::AtomicUsize::new(0));
    let loops = crate::BlockLoops::new();
    let mut b = Builder {
        list: DisplayList::default(),
        opts,
        plotting: false,
        straight: false,
        styles: None,
        named: None,
        shared_budget: shared,
        work: None,
        transparency: 0,
        own_transparency: 0,
        points: &points,
        max_points: MAX_DISPLAY_POINTS,
        prims: &prims,
        max_prims,
        dashes: &dashes,
        max_dashes: MAX_DASH_ELEMENTS,
        loops: &loops,
        fade: None,
        ole_keys: Default::default(),
    };
    let window = Bounds2::from_points([Vec2::new(0.0, 0.0), Vec2::new(10.0, 10.0)]);
    let mut cull = Cull::new(d, window, &Mat3::IDENTITY);
    cull.reach_hook = on_reach;
    let ctx = Ctx { cull: Some(&cull), ..crate::pipeline::top_ctx(d, Mat3::IDENTITY, cadcraft_doc::Handle(99), &[], &[]) };
    let ink = Ink { rgb: cadcraft_color::Rgb(255, 255, 255), aci7: true, aci: 7 };
    crate::blocks::insert(&mut b, &ctx, e, ins, ink, 0);
    (b.list.expanded, b.list.prims.len() + b.list.verts.len() + b.list.texts.len(), b.list.truncated)
}

fn cancel_flag(set: bool) -> Options {
    Options { cancel: set.then(|| std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true))), ..Default::default() }
}

/// A build that is already cancelled does no work for a block reference (#3898): it does not
/// visit the first copy, set up a copy (its XCLIP region and frame) or ask the cull about an
/// object, whether the block holds objects or none (an empty block never reaches a check made on
/// its objects), and it draws no attribute of the reference.
#[test]
fn a_cancelled_build_stops_visiting_a_block_before_it_culls() {
    let built =
        |d: &Drawing, e: &Entity, ins: &cadcraft_doc::Insert, cancelled| insert_built(d, e, ins, &cancel_flag(cancelled), MAX_DISPLAY_PRIMS, None);
    // A build that goes on charges every copy and object, and draws each copy's XCLIP frame and
    // the attribute.
    let (d, e, ins) = fifty_copies(10, 100.0, false, false);
    assert_eq!(built(&d, &e, &ins, false), (50 * 11, 0, false), "every copy and object is visited when the build goes on");
    let (d, e, ins) = fifty_copies(0, 100.0, false, false);
    assert_eq!(built(&d, &e, &ins, false), (50, 0, false), "every copy of an empty block is visited when the build goes on");
    let (d, e, ins) = fifty_copies(0, 100.0, true, false);
    assert!(built(&d, &e, &ins, false).1 > 0, "a clipped copy draws its frame when the build goes on");
    let (d, e, ins) = fifty_copies(0, 100.0, false, true);
    assert!(built(&d, &e, &ins, false).1 > 0, "the attribute of a reference is drawn when the build goes on");
    // A reference whose block is not defined has no copies, only its attribute.
    let (d, e, mut undefined) = fifty_copies(0, 100.0, false, true);
    undefined.block = "NO_SUCH_BLOCK".into();
    assert!(built(&d, &e, &undefined, false).1 > 0, "the attribute of a reference to no block is drawn when the build goes on");
    // A cancelled one stops before the first copy: there is no second copy or second object.
    assert_eq!(built(&d, &e, &undefined, true), (0, 0, false), "a cancelled build draws the attribute of a reference to no block");
    for (objects, clipped, attribute) in [(10, false, false), (10, true, true), (0, false, false), (0, true, false), (0, false, true)] {
        let (d, e, ins) = fifty_copies(objects, 100.0, clipped, attribute);
        assert_eq!(
            built(&d, &e, &ins, true),
            (0, 0, false),
            "a cancelled build of {objects} objects (clipped: {clipped}, attribute: {attribute}) goes on"
        );
    }
}

/// A build cancelled while a copy is being built stops at the next object, or at the end of the
/// copy, without finishing it; and the stop skips what an expansion-budget stop finishes: the clip of
/// the copy, its frame and the reference's attributes.
#[test]
fn a_build_cancelled_inside_a_copy_stops_there() {
    // Cancelled when the cull is asked about the object of handle `at` (the lines have handles 1
    // to 10): the visits are the 50 copies' and objects' charges up to the stop.
    let built = |at: u64, clipped: bool, attribute: bool| {
        let (d, e, ins) = fifty_copies(10, 100.0, clipped, attribute);
        let flag = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let opts = Options { cancel: Some(flag.clone()), ..Default::default() };
        let hook: Box<dyn Fn(&Entity)> = Box::new(move |e| {
            if e.handle.0 == at {
                flag.store(true, std::sync::atomic::Ordering::Relaxed);
            }
        });
        insert_built(&d, &e, &ins, &opts, MAX_DISPLAY_PRIMS, Some(hook))
    };
    // Cancelled at the first object of the first copy: the copy's charge and that object's, then
    // the next object's check ends the reference. A clipped copy's objects are charged to its own
    // part, which the stop leaves out with the XCLIP frame and the attribute.
    assert_eq!(built(1, true, true), (1, 0, false), "a build cancelled at an object goes on to the next object, or finishes the clip");
    assert_eq!(built(1, false, false), (2, 0, false), "a build cancelled at an object goes on to the next object");
    // Cancelled at the last object of the first copy: the copy is whole (11 charges); the next
    // copy is not charged or set up.
    assert_eq!(built(10, false, false), (11, 0, false), "a build cancelled at the last object goes on to the next copy");
    // A clipped copy cancelled at its last object is not finished either: no clip, frame or
    // attribute, and its part's charges are left out.
    assert_eq!(built(10, true, true), (1, 0, false), "a clipped build cancelled at the last object finishes no copy");
}

/// A budget stop inside a clipped copy still finishes it, unlike a cancel, which discards the
/// list (#3898). Here the primitive budget runs out: what the copy drew before is clipped and
/// kept, and no further copy is visited.
#[test]
fn a_budget_stop_inside_a_clipped_copy_keeps_what_it_drew() {
    // Ten lines inside the window, XCLIP boundary around it, room for 3 primitives.
    let (d, e, ins) = fifty_copies(10, 5.0, true, false);
    let (expanded, drawn, truncated) = insert_built(&d, &e, &ins, &cancel_flag(false), 3, None);
    assert!(truncated, "the budget is spent");
    // The same objects with room for one line: what one clipped line is worth in `drawn`.
    let (one, one_drawn, _) = insert_built(&d, &e, &ins, &cancel_flag(false), 1, None);
    assert!(one_drawn > 0 && one < expanded, "one line is kept: {one_drawn} drawn in {one} visits");
    assert_eq!(drawn, 3 * one_drawn, "all three lines survive the clip, not one of them");
    // The copy, three drawn objects and the object the budget refused: the stop ends the copy
    // loop, so no sixth visit is charged for a second copy.
    assert_eq!(expanded, 5, "the stop ends the copies");
}

/// A stop on the block-expansion limit, with the primitive budget unspent, still finishes a
/// clipped copy: its XCLIP frame and the reference's attributes are drawn (#3898).
#[test]
fn an_expansion_stop_inside_a_clipped_copy_keeps_its_frame_and_attribute() {
    let built = |clipped, attribute| {
        let (d, e, ins) = fifty_copies(10, 5.0, clipped, attribute);
        // Five charges are left: the copy, four objects, and the fifth is refused.
        let shared = std::sync::atomic::AtomicUsize::new(MAX_BLOCK_EXPANSION - 5);
        insert_built_within(&d, &e, &ins, &cancel_flag(false), MAX_DISPLAY_PRIMS, None, Some(&shared))
    };
    let (_, lines, truncated) = built(false, false);
    assert!(truncated && lines > 0, "the limit is spent after some lines: {lines} drawn");
    let (_, framed, _) = built(true, false);
    assert!(framed > lines, "the clipped copy draws its frame: {framed} drawn, {lines} without it");
    let (_, attributed, _) = built(true, true);
    assert!(attributed > framed, "the reference's attribute is drawn: {attributed} drawn, {framed} without it");
}

/// A build cancelled during the last object of a copy, a nested reference that ends at its own
/// check, finishes no copy either: nothing of the clip, the frame or the attributes is drawn
/// (#3898).
#[test]
fn a_build_cancelled_inside_a_last_nested_reference_finishes_no_copy() {
    let built = |at: u64, clipped: bool, attribute: bool| {
        let (mut d, e, ins) = fifty_copies(3, 5.0, clipped, attribute);
        let mut outer = (*d.blocks["B"]).clone();
        outer.entities.push(block_entity(4, Common::default(), insert_of("N")));
        d.blocks.insert("B".into(), std::sync::Arc::new(outer));
        let mut inner = cadcraft_doc::Block::new("N");
        inner.entities.push(block_line(100, Vec2::new(2.0, 5.0), Vec2::new(2.5, 5.0)));
        d.blocks.insert("N".into(), std::sync::Arc::new(inner));
        let flag = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let opts = Options { cancel: Some(flag.clone()), ..Default::default() };
        let hook: Box<dyn Fn(&Entity)> = Box::new(move |e| {
            if e.handle.0 == at {
                flag.store(true, std::sync::atomic::Ordering::Relaxed);
            }
        });
        insert_built(&d, &e, &ins, &opts, MAX_DISPLAY_PRIMS, Some(hook))
    };
    // Uncancelled (no object has handle 0): the copies draw lines, frames and attributes.
    let (whole, drawn, _) = built(0, true, true);
    assert!(drawn > 0 && whole > 7, "a build that goes on draws: {drawn} drawn in {whole} visits");
    // Cancelled at the nested line, the last thing the first copy visits. Unclipped, the copy, three
    // lines, the nested reference, its copy and its line are charged, and the next copy is not. A
    // clipped copy is not finished: its part's charges and drawing are left out.
    assert_eq!(built(100, false, false).0, 7, "the next copy is not visited");
    for attribute in [true, false] {
        assert_eq!(built(100, true, attribute), (1, 0, false), "the cancelled clipped copy is not clipped or framed (attribute {attribute})");
    }
}

/// Linetype text that the build does not draw (text or linetypes off in the options) keeps nothing
/// in a block: 10,000 GAS lines below the window are culled, and a build with room for 500 points
/// draws the viewport whole.
#[test]
fn decorated_block_lines_are_culled_when_the_build_draws_no_linetype_text() {
    let mut site = cadcraft_doc::Block::new("SITE");
    for i in 0..10_000u64 {
        let x = i as f64 * 10.0 + 20.0;
        let line = EntityKind::Line(cadcraft_doc::Line { a: Vec3::new(x, 0.0, 0.0), b: Vec3::new(x, 1.0, 0.0) });
        site.entities.push(block_entity(i + 1, Common { linetype: "GAS".into(), ..Default::default() }, line));
    }
    site.entities.push(block_line(20_000, Vec2::new(10.0, 10.0), Vec2::new(11.0, 10.0)));
    let mut d = Drawing::new_metric();
    d.linetypes.push(gas_text_linetype());
    d.blocks.insert("SITE".into(), std::sync::Arc::new(site));
    d.add(&Space::Model, Common::default(), insert_of("SITE")).unwrap();
    let paper = Space::Paper("Layout1".into());
    d.add(&paper, Common::default(), EntityKind::Viewport(vp(Vec2::new(50.0, 50.0), 10.0, 10.0, Vec2::new(10.0, 7.0), 10.0, 2))).unwrap();
    for (name, opts) in
        [("no text", Options { text: false, ..Default::default() }), ("no linetypes", Options { linetypes: false, ..Default::default() })]
    {
        for plotting in [false, true] {
            let l = crate::pipeline::build_space_within(&d, &paper, &opts, plotting, 500, MAX_DISPLAY_PRIMS, MAX_DASH_ELEMENTS);
            assert!(!l.truncated && !viewport_points(&l).is_empty(), "{name}, plotting {plotting}: lines outside the window spent the build");
        }
    }
}

/// A plot style's square ends widen a line before the viewport clips it: a 2.11 mm line in a block
/// just outside the window still shows its strip inside the viewport (#3898). Lines with square
/// ends no wider than [`crate::pen::WIDE_MM`], and wide lines without line ends, are still culled.
/// A wide line with square ends is built wherever it lies, and the clip leaves nothing of one far
/// from the window.
#[test]
fn a_wide_plot_style_line_in_a_block_shows_its_strip_inside_a_viewport() {
    let table = cadcraft_doc::PlotStyleTable::color_dependent("sq.ctb", "", |i| {
        // Colour 1: a 2.11 mm line with square ends; 3: as wide, no line ends; 5: square ends on
        // the object's own width; 7: square ends on a 0.25 mm line.
        let (width, end) = match i {
            1 => (Some(211), cadcraft_doc::EndStyle::Square),
            3 => (Some(211), cadcraft_doc::EndStyle::Object),
            5 => (None, cadcraft_doc::EndStyle::Square),
            7 => (Some(25), cadcraft_doc::EndStyle::Square),
            _ => return None,
        };
        Some(cadcraft_doc::PlotStyle { lineweight: width, end, ..Default::default() })
    });
    let opts = Options { plot_style_table: Some(std::sync::Arc::new(table)), lineweights: true, ..Default::default() };
    // The window x 0.6..10.6, y 30..40 (with its slack, from x 0.1): a line at x = 0 is outside it,
    // its half width 1.055 reaches into it.
    let wide = |x: f64| {
        (
            Common { color: Color::Index(1), ..Default::default() },
            EntityKind::Line(cadcraft_doc::Line { a: Vec3::new(x, 0.0, 0.0), b: Vec3::new(x, 100.0, 0.0) }),
        )
    };
    // A wide line whose style sets no line ends is drawn as it is, without an outline. Its centreline
    // is outside the clip area either way, so only the many lines of the loop below show the cull.
    let object_ends = |x: f64| (Common { color: Color::Index(3), ..Default::default() }, wide(x).1);
    // The object's own 2.11 mm width, with square ends from its style: the strip shows.
    let own_width = |x: f64| (Common { color: Color::Index(5), lineweight: cadcraft_doc::Lineweight::Mm100(211), ..Default::default() }, wide(x).1);
    let points = |subject: Option<(Common, EntityKind)>, plotting: bool| {
        let mut d = Drawing::new_metric();
        let mut blk = cadcraft_doc::Block::new("B");
        blk.entities.push(block_line(1, Vec2::new(5.0, 35.0), Vec2::new(6.0, 35.0)));
        if let Some((c, k)) = subject {
            blk.entities.push(block_entity(2, c, k));
        }
        d.blocks.insert("B".into(), std::sync::Arc::new(blk));
        d.add(&Space::Model, Common::default(), insert_of("B")).unwrap();
        let paper = Space::Paper("Layout1".into());
        d.add(&paper, Common::default(), EntityKind::Viewport(vp(Vec2::new(50.0, 50.0), 10.0, 10.0, Vec2::new(5.6, 35.0), 10.0, 2))).unwrap();
        viewport_point_count(&d, &paper, &opts, plotting)
    };
    for plotting in [false, true] {
        let without = points(None, plotting);
        assert!(points(Some(wide(0.0)), plotting) > without, "plotting {plotting}: the strip is left out");
        assert!(points(Some(own_width(0.0)), plotting) > without, "plotting {plotting}: the strip of the object's own width is left out");
        assert_eq!(points(Some(wide(-30.0)), plotting), without, "plotting {plotting}: a wide line far from the window leaves something in it");
        assert_eq!(points(Some(object_ends(0.0)), plotting), without, "plotting {plotting}: a wide line without line ends draws");
    }
    // 10,000 lines outside the window and one inside, as thin lines with square ends (colour 7) and
    // as wide lines without line ends (colour 3): both are culled, and a build with room for 500
    // points draws the viewport whole.
    for colour in [7, 3] {
        let mut site = cadcraft_doc::Block::new("SITE");
        for i in 0..10_000u64 {
            let x = i as f64 * 10.0 + 20.0;
            let line = EntityKind::Line(cadcraft_doc::Line { a: Vec3::new(x, 0.0, 0.0), b: Vec3::new(x, 1.0, 0.0) });
            site.entities.push(block_entity(i + 1, Common { color: Color::Index(colour), ..Default::default() }, line));
        }
        site.entities.push(block_line(20_000, Vec2::new(5.0, 35.0), Vec2::new(6.0, 35.0)));
        let mut d = Drawing::new_metric();
        d.blocks.insert("SITE".into(), std::sync::Arc::new(site));
        d.add(&Space::Model, Common::default(), insert_of("SITE")).unwrap();
        let paper = Space::Paper("Layout1".into());
        d.add(&paper, Common::default(), EntityKind::Viewport(vp(Vec2::new(50.0, 50.0), 10.0, 10.0, Vec2::new(5.6, 35.0), 10.0, 2))).unwrap();
        for plotting in [false, true] {
            let l = crate::pipeline::build_space_within(&d, &paper, &opts, plotting, 500, MAX_DISPLAY_PRIMS, MAX_DASH_ELEMENTS);
            assert!(
                !l.truncated && !viewport_points(&l).is_empty(),
                "colour {colour}, plotting {plotting}: lines outside the window spent the build"
            );
        }
    }
}

/// The viewport contents built on all cores cull block contents as on one thread.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn viewport_block_culling_on_all_cores_matches_one_thread() {
    let mut d = Drawing::new_imperial();
    d.blocks.insert("SITE".into(), std::sync::Arc::new(spread_block("SITE", 2_000, 0.0)));
    d.add(&Space::Model, Common::default(), insert_of("SITE")).unwrap();
    // Enough model objects for the parallel path (screen builds), all outside the window.
    for i in 0..(2 * crate::pipeline::PARALLEL_CHUNK) {
        let x = 1000.0 + i as f64;
        d.add(&Space::Model, Common::default(), EntityKind::Line(cadcraft_doc::Line { a: Vec3::new(x, 0.0, 0.0), b: Vec3::new(x, 1.0, 0.0) }))
            .unwrap();
    }
    let paper = small_viewport(&mut d, Vec2::new(-4.0, 0.0));
    let screen = crate::pipeline::build_space_within(&d, &paper, &Options::default(), false, 500, MAX_DISPLAY_PRIMS, MAX_DASH_ELEMENTS);
    assert!(!screen.truncated, "the build was spent by block contents outside the viewport");
    assert_eq!(viewport_points(&screen), viewport_points(&plot_within(&d, &paper, 500)));
    assert_eq!(viewport_points(&screen).len(), 1);
}

/// The viewport contents built on all cores keep a block line whose linetype text alone reaches
/// the window, as on one thread (#3898): every chunk culls with the drawing's decorated linetypes.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn viewport_decorated_linetypes_on_all_cores_match_one_thread() {
    let points = |subject: bool, plotting: bool| {
        let line = EntityKind::Line(cadcraft_doc::Line { a: Vec3::ZERO, b: Vec3::new(20.0, 0.0, 0.0) });
        let own = Common { linetype: "GAS".into(), ..Default::default() };
        let (mut d, paper) =
            nested_subject(subject.then_some((own, line)), Common::default(), 12.0, |d: &mut Drawing| d.linetypes.push(gas_text_linetype()));
        // Enough model objects for the parallel path (screen builds), all outside the window.
        for i in 0..(2 * crate::pipeline::PARALLEL_CHUNK) {
            let x = 1000.0 + i as f64;
            d.add(&Space::Model, Common::default(), EntityKind::Line(cadcraft_doc::Line { a: Vec3::new(x, 0.0, 0.0), b: Vec3::new(x, 1.0, 0.0) }))
                .unwrap();
        }
        viewport_point_count(&d, &paper, &Options::default(), plotting)
    };
    // Plots are built on one thread, screen builds on all cores.
    assert!(points(true, true) > points(false, true), "one thread leaves the linetype text out");
    assert_eq!(points(true, false), points(true, true), "all cores and one thread differ");
}

fn text_doc(style_font: &str, value: &str) -> Drawing {
    let mut d = Drawing::new_imperial();
    d.text_styles.push(cadcraft_doc::TextStyle { name: "TT".into(), font: style_font.into(), ..Default::default() });
    d.add(
        &Space::Model,
        Common::default(),
        EntityKind::Text(cadcraft_doc::Text {
            insert: Vec3::ZERO,
            align_pt: None,
            height: 1.0,
            value: value.into(),
            rotation: 0.0,
            width_factor: 1.0,
            oblique: 0.0,
            style: "TT".into(),
            halign: Default::default(),
            valign: Default::default(),
            backwards: false,
            upside_down: false,
        }),
    )
    .unwrap();
    d
}

/// The first common system TrueType font, if any is installed (tests skip otherwise).
fn system_font() -> Option<&'static str> {
    ["Arial", "Helvetica", "DejaVuSans", "Verdana", "LiberationSans-Regular"].into_iter().find(|n| cadcraft_fonts::ttf::find(n).is_some())
}

/// #666: on screen, filled glyphs outside the area being looked at are left out (the canvas
/// builds again when the view leaves it); plots and builds without a view keep every glyph.
#[test]
fn glyphs_outside_the_view_are_left_out_of_screen_builds_only() {
    let Some(font) = system_font() else { return };
    let d = text_doc(font, "OH");
    let tris = |o: &Options| build(&d, &Space::Model, o).prims.iter().filter(|p| p.kind == Kind::Tris).count();
    let all = tris(&Options::default());
    assert!(all > 0);
    let near = Options { view: Some(Bounds2::new(Vec2::new(-1.0, -1.0), Vec2::new(3.0, 2.0))), ..Options::default() };
    assert_eq!(tris(&near), all, "a view over the text keeps it");
    let far = Options { view: Some(Bounds2::new(Vec2::new(100.0, 100.0), Vec2::new(110.0, 110.0))), ..Options::default() };
    assert_eq!(tris(&far), 0, "a view far from the text leaves its glyphs out");
    let plot = build_plot(&d, &Space::Model, &far);
    assert_eq!(plot.prims.iter().filter(|p| p.kind == Kind::Tris).count(), all, "plots keep every glyph");
}

// ---------- a fixture TrueType font: no font file, no installed font ----------

/// A closed ellipse round (500, 350), wound by `clockwise`: one contour of a glyph outline.
fn ring(rx: f64, ry: f64, points: usize, clockwise: bool) -> Vec<(i16, i16)> {
    let dir = if clockwise { -1.0 } else { 1.0 };
    (0..points)
        .map(|i| {
            (
                (500.0 + rx * (dir * std::f64::consts::TAU * i as f64 / points as f64).cos()) as i16,
                (350.0 + ry * (dir * std::f64::consts::TAU * i as f64 / points as f64).sin()) as i16,
            )
        })
        .collect()
}

/// A TrueType font whose only glyph, "O", is a 128-point ring: the flattened outline a real font's
/// curve gives, at the same scale, with plenty of detail to simplify. It is built in code so the
/// level-of-detail test needs no installed font and no font file in the repository (#651).
fn fixture_font() -> &'static str {
    const NAME: &str = "cadcraft-render-lod.ttf";
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| cadcraft_fonts::ttf::register(NAME, fixture_font_bytes()));
    NAME
}

fn fixture_font_bytes() -> Vec<u8> {
    sfnt::bytes(&sfnt::Sfnt {
        // Glyph 1 is "O": a 128-point ring, its counter a second, oppositely wound contour.
        glyphs: &[sfnt::notdef(), sfnt::glyph(&[ring(500.0, 350.0, 128, false), ring(250.0, 150.0, 128, true)])],
        cmap: &[(0x4F, 0x4F, 1 - 0x4F)], // "O" → glyph 1
        advance: 1000,                   // one em wide
        lsb: 0,
        metrics: 2,                 // hmtx matches the two metrics hhea declares
        fs_type: 0,                 // any use
        ink_box: [0, 0, 1000, 700], // the ring's box; the 700-unit cap height is the unit scale
        family: None,
    })
}

#[test]
fn truetype_text_is_filled_or_outlined() {
    let Some(font) = system_font() else { return };
    let mut d = text_doc(font, "OH");
    let l = build(&d, &Space::Model, &Options::default());
    assert!(l.prims.iter().any(|p| p.kind == Kind::Tris), "TEXTFILL=1 fills glyphs");
    // The O's counter is a hole: filled area is well below the glyph box area.
    let area: f64 = l
        .prims
        .iter()
        .filter(|p| p.kind == Kind::Tris)
        .flat_map(|p| l.points(p).chunks(3).map(|t| ((t[1] - t[0]).cross(t[2] - t[0]) / 2.0).abs()).collect::<Vec<_>>())
        .sum();
    assert!(area > 0.1 && area < l.bounds.width() * l.bounds.height() * 0.8, "area {area}");
    assert!((l.bounds.max.y - 1.0).abs() < 0.1, "cap height = text height");
    d.header.set_i64("TEXTFILL", 0);
    let l = build(&d, &Space::Model, &Options::default());
    assert!(l.prims.iter().all(|p| p.kind == Kind::Polyline), "TEXTFILL=0 outlines");
    assert!(l.prims.len() >= 3, "O has two contours, H one");
}

// Regression test for #651: filled TrueType text was triangulated at full outline detail at every
// zoom, so a page of small text on screen produced millions of triangles and froze the canvas.
#[test]
fn small_filled_text_on_screen_is_simplified_but_plots_keep_full_detail() {
    let d = text_doc(fixture_font(), "OOOO");
    let tris = |l: &DisplayList| l.prims.iter().filter(|p| p.kind == Kind::Tris).map(|p| l.points(p).len() / 3).sum::<usize>();
    let plot = build_plot(&d, &Space::Model, &Options::default());
    let full = tris(&plot);
    assert!(full > 100, "a plot keeps every point of the 128-point rings: {full} triangles");
    // One pixel is a tenth of the cap height: the rings are simplified to a few points, the shapes
    // stay.
    let reduced = build(&d, &Space::Model, &screen(0.1, None));
    assert!(tris(&reduced) < full / 2, "{} triangles at 10 px per cap height, {full} in a plot", tris(&reduced));
    assert!(tris(&reduced) > 0 && reduced.bounds.width() > plot.bounds.width() * 0.9, "{:?} vs {:?}", reduced.bounds, plot.bounds);
    // An em under two pixels is drawn as the ink's box: two triangles a glyph, same extent.
    let tiny = build(&d, &Space::Model, &screen(2.0, None));
    assert_eq!(tris(&tiny), 2 * 4, "one box per glyph");
    assert!(
        tiny.bounds.width() > plot.bounds.width() * 0.9 && tiny.bounds.height() > plot.bounds.height() * 0.9,
        "{:?} vs {:?}",
        tiny.bounds,
        plot.bounds
    );
}

#[test]
fn missing_font_falls_back_to_stroke() {
    let d = text_doc("NoSuchFontAnywhere.ttf", "OH");
    let l = build(&d, &Space::Model, &Options::default());
    assert!(!l.prims.is_empty() && l.prims.iter().all(|p| p.kind == Kind::Polyline));
}

#[test]
fn backwards_and_upside_down_mirror_text() {
    let mut d = text_doc("CADCraft Stroke", "ABC");
    let normal = build(&d, &Space::Model, &Options::default()).bounds;
    assert!(normal.min.x >= -1e-9 && normal.min.y >= -1e-9);
    // The text's own flags (DXF 71) mirror it, as AutoCAD's do; its style's are what new text
    // starts with and don't change it.
    let set = |d: &mut Drawing, backwards: bool, upside_down: bool| {
        let h = d.model.iter().next().map(|e| e.handle).unwrap();
        d.modify_entity(h, |e| {
            if let EntityKind::Text(t) = &mut e.kind {
                t.backwards = backwards;
                t.upside_down = upside_down;
            }
        })
        .unwrap();
    };
    d.text_styles.iter_mut().for_each(|s| s.backwards = true);
    let styled = build(&d, &Space::Model, &Options::default()).bounds;
    assert!((styled.min.x - normal.min.x).abs() < 1e-9, "the style's flag doesn't mirror existing text");
    set(&mut d, true, false);
    let back = build(&d, &Space::Model, &Options::default()).bounds;
    assert!(back.max.x <= 1e-9 && (back.width() - normal.width()).abs() < 1e-9, "mirrored to the left");
    set(&mut d, false, true);
    let up = build(&d, &Space::Model, &Options::default()).bounds;
    assert!(up.max.y <= 1e-9 && up.min.y < -0.9, "mirrored below the baseline");
}

#[test]
fn truetype_mtext_and_dimension_text() {
    let Some(font) = system_font() else { return };
    let mut d = Drawing::new_imperial();
    d.text_styles.iter_mut().for_each(|s| s.font = font.into());
    d.add(
        &Space::Model,
        Common::default(),
        EntityKind::MText(cadcraft_doc::MText {
            insert: Vec3::ZERO,
            height: 1.0,
            width: 0.0,
            attach: 1,
            rotation: 0.0,
            style: "Standard".into(),
            contents: "A{\\C1;B}\\P\\S1/2;".into(),
            line_spacing: 1.0,
            line_spacing_exact: false,
            columns: None,
            background: None,
        }),
    )
    .unwrap();
    let l = build(&d, &Space::Model, &Options::default());
    assert!(l.prims.iter().any(|p| p.kind == Kind::Tris && p.color == Rgb(255, 0, 0)), "red B");
    assert!(l.prims.iter().any(|p| p.kind == Kind::Tris && p.color != Rgb(255, 0, 0)));
    let mut d = Drawing::new_imperial();
    d.text_styles.iter_mut().for_each(|s| s.font = font.into());
    d.add(&Space::Model, Common::default(), EntityKind::Dimension(lin_dim())).unwrap();
    let l = build(&d, &Space::Model, &Options::default());
    assert!(l.prims.iter().filter(|p| p.kind == Kind::Tris).count() > 2, "arrows plus filled glyphs");
}

#[test]
fn mtext_inline_bylayer_takes_the_layer_colour() {
    // Blue MTEXT on a red layer: a `\C256;` (ByLayer) run is red, the rest blue (#3135).
    let mut d = Drawing::new_imperial();
    d.layers.push(cadcraft_doc::Layer { name: "Red".into(), color: Color::Index(1), ..Default::default() });
    let mt = cadcraft_doc::MText {
        insert: Vec3::ZERO,
        height: 1.0,
        width: 0.0,
        attach: 1,
        rotation: 0.0,
        style: "Standard".into(),
        contents: "{\\C256;A}B".into(),
        line_spacing: 1.0,
        line_spacing_exact: false,
        columns: None,
        background: None,
    };
    let common = Common { layer: "Red".into(), color: Color::Index(5), ..Common::default() };
    d.add(&Space::Model, common, EntityKind::MText(mt)).unwrap();
    let l = build(&d, &Space::Model, &Options::default());
    let colours: Vec<Rgb> = l.prims.iter().map(|p| p.color).collect();
    assert!(colours.contains(&Rgb(255, 0, 0)), "ByLayer run in the layer's red: {colours:?}");
    assert!(colours.contains(&Rgb(0, 0, 255)), "plain run in the object's blue: {colours:?}");
}

fn bylayer_run_mtext() -> EntityKind {
    EntityKind::MText(cadcraft_doc::MText {
        insert: Vec3::ZERO,
        height: 1.0,
        width: 0.0,
        attach: 1,
        rotation: 0.0,
        style: "Standard".into(),
        contents: "{\\C256;A}B".into(),
        line_spacing: 1.0,
        line_spacing_exact: false,
        columns: None,
        background: None,
    })
}

#[test]
fn mtext_inline_bylayer_on_layer_0_in_a_block_takes_the_references_layer() {
    // A blue MTEXT on layer 0 in a green block reference on a red layer: the `\C256;` run is red, not green.
    let mut d = Drawing::new_imperial();
    d.layers.push(cadcraft_doc::Layer { name: "Red".into(), color: Color::Index(1), ..Default::default() });
    let mut blk = cadcraft_doc::Block::new("T");
    blk.entities.push(block_entity(1, Common { color: Color::Index(5), ..Common::default() }, bylayer_run_mtext()));
    d.blocks.insert("T".into(), std::sync::Arc::new(blk));
    d.add(&Space::Model, Common { layer: "Red".into(), color: Color::Index(3), ..Common::default() }, insert_of("T")).unwrap();
    let l = build(&d, &Space::Model, &Options::default());
    let colours: Vec<Rgb> = l.prims.iter().map(|p| p.color).collect();
    assert!(colours.contains(&Rgb(255, 0, 0)), "ByLayer run in the reference's red: {colours:?}");
    assert!(!colours.contains(&Rgb(0, 255, 0)), "no run in the reference's own green: {colours:?}");
    assert!(colours.contains(&Rgb(0, 0, 255)), "plain run in the object's blue: {colours:?}");
}

#[test]
fn mtext_inline_bylayer_takes_a_viewports_layer_colour_override() {
    // Seen through a viewport that shows layer Red in green, the `\C256;` run is green, not red.
    let mut d = Drawing::new_imperial();
    d.layers.push(cadcraft_doc::Layer { name: "Red".into(), color: Color::Index(1), ..Default::default() });
    d.add(&Space::Model, Common { layer: "Red".into(), color: Color::Index(5), ..Common::default() }, bylayer_run_mtext()).unwrap();
    let paper = Space::Paper("Layout1".into());
    let mut view = vp(Vec2::new(5.0, 5.0), 20.0, 20.0, Vec2::ZERO, 20.0, 2);
    view.layer_colors = vec![("Red".into(), Color::Index(3))];
    d.add(&paper, Common::default(), EntityKind::Viewport(view)).unwrap();
    let l = build(&d, &paper, &Options::default());
    let colours: Vec<Rgb> = l.prims.iter().map(|p| p.color).collect();
    assert!(colours.contains(&Rgb(0, 255, 0)), "ByLayer run in the viewport's green: {colours:?}");
    assert!(!colours.contains(&Rgb(255, 0, 0)), "no run in the layer's own red: {colours:?}");
    assert!(colours.contains(&Rgb(0, 0, 255)), "plain run in the object's blue: {colours:?}");
}

fn lin_dim() -> cadcraft_doc::Dimension {
    cadcraft_doc::Dimension {
        kind: cadcraft_doc::DimKind::Linear { rotation: 0.0 },
        defpt: Vec3::new(0.0, 2.0, 0.0),
        text_mid: Vec3::ZERO,
        p13: Vec3::ZERO,
        p14: Vec3::new(10.0, 0.0, 0.0),
        p15: Vec3::ZERO,
        p16: Vec3::ZERO,
        text: String::new(),
        style: "Standard".into(),
        measurement: 0.0,
        text_rotation: 0.0,
        user_text_pos: false,
        block: None,
        overrides: Default::default(),
        assoc: Vec::new(),
        marks: Default::default(),
        insertion_point: Vec3::ZERO,
    }
}

#[test]
fn dimension_colours_by_role() {
    let mut d = Drawing::new_imperial();
    if let Some(st) = d.dim_styles.first_mut() {
        st.dim_line_color = Color::Index(1);
        st.ext_line_color = Color::Index(3);
        st.text_color = Color::Index(5);
    }
    d.add(&Space::Model, Common::default(), EntityKind::Dimension(lin_dim())).unwrap();
    let l = build(&d, &Space::Model, &Options::default());
    let has = |c: Rgb, k: Kind| l.prims.iter().any(|p| p.color == c && p.kind == k);
    assert!(has(Rgb(255, 0, 0), Kind::Polyline) && has(Rgb(255, 0, 0), Kind::Tris), "dimension line and arrows red");
    assert!(has(Rgb(0, 255, 0), Kind::Polyline), "extension lines green");
    assert!(has(Rgb(0, 0, 255), Kind::Polyline), "text blue");
    // ByBlock (the default) takes the dimension's own colour.
    let mut d = Drawing::new_imperial();
    d.add(&Space::Model, Common { color: Color::Index(6), ..Default::default() }, EntityKind::Dimension(lin_dim())).unwrap();
    let l = build(&d, &Space::Model, &Options::default());
    assert!(l.prims.iter().all(|p| p.color == Rgb(255, 0, 255)));
}

#[test]
fn table_title_is_centred_and_merged() {
    let mut d = Drawing::new_imperial();
    let cell = |t: &str| cadcraft_doc::TableCell { text: t.into(), ..Default::default() };
    let mut title = vec![cell("TITLE"), cell(""), cell("")];
    title[0].merged = Some((1, 3));
    let t = cadcraft_doc::Table {
        insert: Vec3::new(0.0, 0.0, 0.0),
        col_widths: vec![2.0, 2.0, 2.0],
        row_heights: vec![1.0, 1.0],
        cells: vec![title, vec![cell("a"), cell("b"), cell("c")]],
        style: "Standard".into(),
        text_height: 0.2,
        title: true,
        header: false,
        ..Default::default()
    };
    d.add(&Space::Model, Common::default(), EntityKind::Table(t)).unwrap();
    let l = build(&d, &Space::Model, &Options::default());
    // No vertical cell borders cross the merged title row (y in 0..-1) except the outer ones.
    let inner_vertical_in_title = l.prims.iter().filter(|p| p.kind == Kind::Polyline).any(|p| {
        l.points(p).windows(2).any(|w| {
            (w[0].x - w[1].x).abs() < 1e-12
                && (w[0].y - w[1].y).abs() > 0.5
                && w[0].x > 0.1
                && w[0].x < 5.9
                && w[0].y.max(w[1].y) > -0.99
                && w[0].y.min(w[1].y) < -0.01
        })
    });
    assert!(!inner_vertical_in_title);
    // Title text centred on the table width.
    let text: Vec<Vec2> = l
        .prims
        .iter()
        .filter(|p| p.kind == Kind::Polyline)
        .flat_map(|p| l.points(p).to_vec())
        .filter(|q| q.y > -0.95 && q.y < -0.05 && q.x > 0.05 && q.x < 5.95)
        .collect();
    let b = Bounds2::from_points(text);
    assert!((b.center().x - 3.0).abs() < 0.05, "{b:?}");
}

// ---------- hatch level of detail (on-screen builds, issue #544) ----------

fn pattern_hatch(pattern: &str, scale: f64, (x0, y0, x1, y1): (f64, f64, f64, f64)) -> Hatch {
    let sq = [(x0, y0), (x1, y0), (x1, y1), (x0, y1)].map(|(x, y)| PolyVertex::new(Vec2::new(x, y)));
    Hatch {
        pattern: pattern.into(),
        solid: false,
        loops: vec![HatchLoop { vertices: sq.to_vec(), outer: true, boundary_flags: None, sources: Vec::new() }],
        scale,
        angle: 0.0,
        associative: false,
        style: 0,
        elevation: 0.0,
        gradient: None,
        origin: Vec2::ZERO,
        background: None,
        pattern_lines: Vec::new(),
        pixel_size: None,
    }
}

fn drawing_with(h: Hatch) -> Drawing {
    let mut d = Drawing::new_imperial();
    d.add(&Space::Model, Common::default(), EntityKind::Hatch(h)).unwrap();
    d
}

fn loops_of(h: &Hatch) -> Vec<Vec<Vec2>> {
    crate::hatch::fill_loops(h, 0.001)
}

/// On-screen options for a view where one pixel is `px` drawing units.
fn screen(px: f64, view: Option<Bounds2>) -> Options {
    Options { tolerance: px / 2.0, min_dash: px * 2.0, view, ..Default::default() }
}

#[test]
fn dense_hatch_on_screen_is_one_solid_fill() {
    // ANSI31 at scale 0.01: lines 0.00125 apart over a 4x4 square. On a 1000 px view of it a
    // pixel is 0.004, so the lines run together: one solid fill. Plots keep every line.
    let d = drawing_with(pattern_hatch("ANSI31", 0.01, (0.0, 0.0, 4.0, 4.0)));
    let plot = build(&d, &Space::Model, &Options::default());
    assert!(plot.prims.len() > 4000, "plots keep every line: {}", plot.prims.len());
    let l = build(&d, &Space::Model, &screen(0.004, None));
    assert_eq!(l.prims.len(), 1);
    assert_eq!(l.prims[0].kind, Kind::Tris);
}

#[test]
fn sparse_dots_keep_their_look_when_lines_are_close() {
    // Dot rows half a pixel apart but dots five pixels apart along them: not solid colour.
    let fam = |dashes: &[f64]| cadcraft_doc::library::PatternLine { angle: 0.0, origin: (0.0, 0.0), delta: (0.0, 0.5), dashes: dashes.to_vec() };
    let sparse = Hatch { pattern_lines: vec![fam(&[0.0, -5.0])], ..pattern_hatch("MYDOTS", 1.0, (0.0, 0.0, 40.0, 40.0)) };
    assert!(!crate::hatch::reads_solid(&cadcraft_doc::Drawing::new_imperial(), &sparse, 1.0));
    // Dots closer than a pixel along rows closer than a pixel: solid.
    let dense = Hatch { pattern_lines: vec![fam(&[0.0, -0.5])], ..sparse.clone() };
    assert!(crate::hatch::reads_solid(&cadcraft_doc::Drawing::new_imperial(), &dense, 1.0));
    // A family with only gaps draws nothing, so it never reads as solid.
    let blank = Hatch { pattern_lines: vec![fam(&[-0.5])], ..sparse.clone() };
    assert!(!crate::hatch::reads_solid(&cadcraft_doc::Drawing::new_imperial(), &blank, 1.0));
    assert!(crate::hatch::pattern_lines(&cadcraft_doc::Drawing::new_imperial(), &blank, &loops_of(&blank), 1.0, None).is_empty());
    // Full detail is never solid.
    assert!(!crate::hatch::reads_solid(&cadcraft_doc::Drawing::new_imperial(), &dense, 0.0));
}

#[test]
fn scattered_dot_pattern_reads_solid_once_dots_fill_the_pixels() {
    // AR-SAND at scale 3/16 (the library pattern is drawn 16x coarser since #643, so this is the
    // geometry of the old scale 3): three dot families, no single one dense enough on its own at
    // 0.5 per pixel, but together about four dots on every pixel. Zoomed in 4x the dots stand apart.
    let h = pattern_hatch("AR-SAND", 3.0 / 16.0, (0.0, 0.0, 100.0, 100.0));
    assert!(crate::hatch::reads_solid(&cadcraft_doc::Drawing::new_imperial(), &h, 0.5));
    assert!(!crate::hatch::reads_solid(&cadcraft_doc::Drawing::new_imperial(), &h, 0.125));
}

/// Same polylines up to float noise: the view-limited path rotates into the family frame and back,
/// so a start point can differ by ~1e-16 between platforms (#804). Structure must match exactly.
fn assert_lines_close(a: &[Vec<Vec2>], b: &[Vec<Vec2>], what: &str) {
    assert_eq!(a.len(), b.len(), "{what}: line count");
    for (i, (ra, rb)) in a.iter().zip(b).enumerate() {
        assert_eq!(ra.len(), rb.len(), "{what}: run {i} length");
        for (pa, pb) in ra.iter().zip(rb) {
            assert!((pa.x - pb.x).abs() < 1e-9 && (pa.y - pb.y).abs() < 1e-9, "{what}: run {i}: {pa:?} vs {pb:?}");
        }
    }
}

#[test]
fn normal_zoom_pattern_is_unchanged() {
    // Lines and dash repeats a few pixels long or more: the level of detail changes nothing.
    for (pattern, px) in [("ANSI31", 0.05), ("ANSI33", 0.05), ("AR-CONC", 0.02), ("AR-SAND", 0.01), ("DOTS", 0.01)] {
        let h = pattern_hatch(pattern, 1.0, (0.0, 0.0, 6.0, 4.0));
        let loops = loops_of(&h);
        let full = crate::hatch::pattern_lines(&cadcraft_doc::Drawing::new_imperial(), &h, &loops, 0.0, None);
        assert!(!full.is_empty(), "{pattern}");
        assert!(!crate::hatch::reads_solid(&cadcraft_doc::Drawing::new_imperial(), &h, px), "{pattern}");
        let same_res = crate::hatch::pattern_lines(&cadcraft_doc::Drawing::new_imperial(), &h, &loops, px, None);
        assert_lines_close(&same_res, &full, pattern);
        // A view covering the whole hatch changes nothing either.
        let all = Bounds2::new(Vec2::new(-1.0, -1.0), Vec2::new(7.0, 5.0));
        let in_view = crate::hatch::pattern_lines(&cadcraft_doc::Drawing::new_imperial(), &h, &loops, px, Some(&all));
        assert_lines_close(&in_view, &full, pattern);
    }
}

#[test]
fn dash_repeat_under_two_pixels_is_one_run() {
    // ANSI33's dashed family repeats every 0.1875: at 0.1 per pixel it reads as a continuous line,
    // drawn as one run per span covering the same length as the full-detail span.
    let h = pattern_hatch("ANSI33", 1.0, (0.0, 0.0, 6.0, 4.0));
    let loops = loops_of(&h);
    let full = crate::hatch::pattern_lines(&cadcraft_doc::Drawing::new_imperial(), &h, &loops, 0.0, None);
    let lod = crate::hatch::pattern_lines(&cadcraft_doc::Drawing::new_imperial(), &h, &loops, 0.1, None);
    assert!(lod.len() < full.len(), "{} vs {}", lod.len(), full.len());
    assert!(lod.iter().all(|r| r.len() == 2));
    // The continuous family: identical runs in both.
    let solid_runs = |v: &[Vec<Vec2>]| v.iter().filter(|r| r.len() == 2).count();
    assert!(solid_runs(&lod) > 0 && solid_runs(&full) > solid_runs(&lod));
}

#[test]
fn hatch_pattern_only_inside_the_view() {
    // A 40x40 ANSI31 hatch looked at through a 2x2 view in a corner, at full pixel detail.
    let d = drawing_with(pattern_hatch("ANSI31", 1.0, (0.0, 0.0, 40.0, 40.0)));
    let full = build(&d, &Space::Model, &Options::default());
    let far = Some(Bounds2::new(Vec2::new(100.0, 100.0), Vec2::new(110.0, 110.0)));
    assert_eq!(build(&d, &Space::Model, &Options { view: far, ..Default::default() }).prims.len(), 0);
    let corner = Bounds2::new(Vec2::new(0.0, 0.0), Vec2::new(2.0, 2.0));
    let part = build(&d, &Space::Model, &Options { view: Some(corner), ..Default::default() });
    assert!(!part.prims.is_empty() && part.prims.len() * 10 < full.prims.len(), "{} of {}", part.prims.len(), full.prims.len());
    // Runs are cut in the family's rotated frame: a 2x2 view at 45° reaches 1 unit out, plus one
    // line spacing (0.125 × √2 along an axis) from rounding the line range outwards.
    let near = corner.expand(1.0 + 0.125 * 2f64.sqrt() + 1e-9);
    assert!(part.verts.iter().all(|p| near.contains(*p)));
    // Nothing is lost inside the view: the drawn length within an inner box is the same.
    let inner = Bounds2::new(Vec2::new(0.2, 0.2), Vec2::new(1.8, 1.8));
    let (a, b) = (length_inside(&full, &inner), length_inside(&part, &inner));
    assert!(a > 1.0 && (a - b).abs() < 1e-9, "{a} vs {b}");
}

/// Total length of a display list's polylines inside an axis-aligned box (Liang–Barsky).
fn length_inside(l: &DisplayList, bx: &Bounds2) -> f64 {
    let mut total = 0.0;
    for p in l.prims.iter().filter(|p| p.kind == Kind::Polyline) {
        for w in l.points(p).windows(2) {
            let (p0, d) = (w[0], w[1] - w[0]);
            let (mut t0, mut t1) = (0.0f64, 1.0f64);
            let mut ok = true;
            for (pp, q) in [(-d.x, p0.x - bx.min.x), (d.x, bx.max.x - p0.x), (-d.y, p0.y - bx.min.y), (d.y, bx.max.y - p0.y)] {
                if pp == 0.0 {
                    ok &= q >= 0.0;
                } else if pp < 0.0 {
                    t0 = t0.max(q / pp);
                } else {
                    t1 = t1.min(q / pp);
                }
            }
            if ok && t1 > t0 {
                total += d.len() * (t1 - t0);
            }
        }
    }
    total
}

#[test]
fn big_hatch_seen_through_a_wide_view_is_drawn() {
    // ANSI31 (0.125 apart) over ±1e5 seen through a 3000-unit view: about 34,000 lines in the
    // family's rotated frame, past the 20,000-line guard of a whole-hatch sweep, but still drawn
    // when the sweep is limited to the view.
    let d = drawing_with(pattern_hatch("ANSI31", 1.0, (-1e5, -1e5, 1e5, 1e5)));
    let view = Some(Bounds2::new(Vec2::new(-1500.0, -1500.0), Vec2::new(1500.0, 1500.0)));
    let l = build(&d, &Space::Model, &Options { view, ..Default::default() });
    assert!(l.prims.len() > 20_000, "{}", l.prims.len());
}

#[test]
fn hatch_in_a_squashed_block_keeps_lines_that_show() {
    // A block hatch inserted 100x wider than tall: along x its lines are spread far apart on
    // screen, so it is drawn with lines, not merged into a fill.
    let mut d = Drawing::new_imperial();
    let mut blk = cadcraft_doc::Block::new("B");
    let mut e = cadcraft_doc::Entity::new(cadcraft_doc::Handle(1), EntityKind::Hatch(pattern_hatch("ANSI31", 1.0, (0.0, 0.0, 4.0, 4.0))));
    e.common = Common::default();
    blk.entities.push(e);
    d.blocks.insert("B".into(), std::sync::Arc::new(blk));
    let ins = cadcraft_doc::Insert {
        block: "B".into(),
        insert: Vec3::new(0.0, 0.0, 0.0),
        scale: Vec3::new(100.0, 1.0, 1.0),
        rotation: 0.0,
        attribs: vec![],
        cols: 1,
        rows: 1,
        col_spacing: 0.0,
        row_spacing: 0.0,
        clip: None,
    };
    d.add(&Space::Model, Common::default(), EntityKind::Insert(ins)).unwrap();
    // One pixel = 1 unit: 0.125 spacing × 100 along x is far more than a pixel.
    let l = build(&d, &Space::Model, &screen(1.0, None));
    assert!(l.prims.iter().all(|p| p.kind != Kind::Tris), "merged into a fill");
    assert!(l.prims.len() > 10, "{}", l.prims.len());
}

#[test]
fn max_scale_is_the_most_stretched_axis() {
    let m = Mat3::scale(1.0, 0.1);
    assert!((max_scale(&m) - 1.0).abs() < 1e-12);
    let r = Mat3::rotate(0.7).then(Mat3::scale(2.0, 2.0));
    assert!((max_scale(&r) - 2.0).abs() < 1e-12);
    assert!((max_scale(&Mat3::IDENTITY) - 1.0).abs() < 1e-12);
}

// ---------- transparency ----------

fn line_common(c: Common) -> (Common, EntityKind) {
    (c, EntityKind::Line(cadcraft_doc::Line { a: Vec3::ZERO, b: Vec3::new(10.0, 0.0, 0.0) }))
}

fn with_transparency() -> Options {
    Options { transparency: true, ..Default::default() }
}

fn block_entity(handle: u64, common: Common, kind: EntityKind) -> cadcraft_doc::Entity {
    let mut e = cadcraft_doc::Entity::new(cadcraft_doc::Handle(handle), kind);
    e.common = common;
    e
}

fn insert_of(block: &str) -> EntityKind {
    EntityKind::Insert(cadcraft_doc::Insert {
        block: block.into(),
        insert: Vec3::ZERO,
        scale: Vec3::new(1.0, 1.0, 1.0),
        rotation: 0.0,
        attribs: vec![],
        cols: 1,
        rows: 1,
        col_spacing: 0.0,
        row_spacing: 0.0,
        clip: None,
    })
}

#[test]
fn transparency_resolves_by_object_layer_and_block() {
    use cadcraft_doc::Transparency::{ByBlock, ByLayer, Percent};
    let mut d = Drawing::new_imperial();
    d.layers.push(cadcraft_doc::Layer { name: "Walls".into(), transparency: 40, ..Default::default() });
    let add = |d: &mut Drawing, c: Common| {
        let (c, k) = line_common(c);
        d.add(&Space::Model, c, k).unwrap();
    };
    add(&mut d, Common { transparency: Percent(25), ..Default::default() });
    add(&mut d, Common { layer: "Walls".into(), transparency: ByLayer, ..Default::default() });
    // ByBlock outside a block: opaque.
    add(&mut d, Common { transparency: ByBlock, ..Default::default() });
    // Block "Inner": a ByBlock line and a ByLayer line on layer 0 (the reference's layer).
    let mut inner = cadcraft_doc::Block::new("Inner");
    let (c, k) = line_common(Common { transparency: ByBlock, ..Default::default() });
    inner.entities.push(block_entity(1, c, k));
    let (c, k) = line_common(Common::default());
    inner.entities.push(block_entity(2, c, k));
    d.blocks.insert("Inner".into(), std::sync::Arc::new(inner));
    // Block "Outer": a ByBlock reference to Inner, on layer Walls.
    let mut outer = cadcraft_doc::Block::new("Outer");
    outer.entities.push(block_entity(3, Common { layer: "Walls".into(), transparency: ByBlock, ..Default::default() }, insert_of("Inner")));
    d.blocks.insert("Outer".into(), std::sync::Arc::new(outer));
    d.add(&Space::Model, Common { transparency: Percent(70), ..Default::default() }, insert_of("Outer")).unwrap();
    let l = build(&d, &Space::Model, &with_transparency());
    let t: Vec<u8> = l.prims.iter().map(|p| p.transparency).collect();
    // Nested: Inner's ByBlock line takes Outer's reference (70, through the ByBlock reference to
    // Inner); its layer-0 line takes the reference's layer, Walls (40).
    assert_eq!(t, vec![25, 40, 0, 70, 40]);
    // Off (the default): everything is opaque, as before.
    assert!(build(&d, &Space::Model, &Options::default()).prims.iter().all(|p| p.transparency == 0 && p.alpha() == 255));
}

#[test]
fn hostile_transparency_values_are_clamped() {
    let mut d = Drawing::new_imperial();
    d.layers.push(cadcraft_doc::Layer { name: "Odd".into(), transparency: 250, ..Default::default() });
    let (c, k) = line_common(Common { transparency: cadcraft_doc::Transparency::Percent(u8::MAX), ..Default::default() });
    d.add(&Space::Model, c, k).unwrap();
    let (c, k) = line_common(Common { layer: "Odd".into(), ..Default::default() });
    d.add(&Space::Model, c, k).unwrap();
    // A ByLayer object on a layer that isn't in the table: opaque.
    let (c, k) = line_common(Common { layer: "Missing".into(), ..Default::default() });
    d.add(&Space::Model, c, k).unwrap();
    let l = build(&d, &Space::Model, &with_transparency());
    assert_eq!(l.prims.iter().map(|p| p.transparency).collect::<Vec<_>>(), vec![90, 90, 0]);
    assert_eq!((alpha(0), alpha(50), alpha(90), alpha(200)), (255, 128, 26, 26));
}

#[test]
fn transparent_solid_hatch_blends_with_the_line_under_it() {
    let mut d = Drawing::new_imperial();
    // The line runs mid-pixel (y = 2.025 is screen row 99.5) so it fills one row exactly.
    d.add(&Space::Model, Common::default(), EntityKind::Line(cadcraft_doc::Line { a: Vec3::new(-2.0, 2.025, 0.0), b: Vec3::new(6.0, 2.025, 0.0) }))
        .unwrap();
    let solid = Hatch { solid: true, pattern: "SOLID".into(), ..pattern_hatch("SOLID", 1.0, (0.0, 0.0, 4.0, 4.0)) };
    d.add(
        &Space::Model,
        Common { color: Color::Index(1), transparency: cadcraft_doc::Transparency::Percent(50), ..Default::default() },
        EntityKind::Hatch(solid),
    )
    .unwrap();
    let pixel = |o: &Options, x: f64, y: f64| {
        let l = build(&d, &Space::Model, o);
        let v = View { center: Vec2::new(2.0, 2.0), scale: 20.0, width: 200, height: 200 };
        let pm = render(&l, &v, &RasterOptions { background: Rgb(0, 0, 0), antialias: false, ..Default::default() }).unwrap();
        let (px, py) = v.to_screen(Vec2::new(x, y));
        let c = pm.pixel(px as u32, py as u32).unwrap();
        (c.red(), c.green(), c.blue())
    };
    let near = |a: (u8, u8, u8), b: (u8, u8, u8)| [(a.0, b.0), (a.1, b.1), (a.2, b.2)].iter().all(|(x, y)| x.abs_diff(*y) <= 2);
    // 50 %: half red over black, and half red over the white line, which shows through.
    let inside = pixel(&with_transparency(), 1.0, 1.0);
    assert!(near(inside, (128, 0, 0)), "{inside:?}");
    let on_line = pixel(&with_transparency(), 1.0, 2.025);
    assert!(near(on_line, (255, 127, 127)), "{on_line:?}");
    // Transparency off: the hatch hides the line, as before.
    assert_eq!(pixel(&Options::default(), 1.0, 2.025), (255, 0, 0));
}

fn attrib(tag: &str) -> cadcraft_doc::Attrib {
    cadcraft_doc::Attrib {
        tag: tag.into(),
        text: cadcraft_doc::Text {
            insert: Vec3::new(1.0, 1.0, 0.0),
            align_pt: None,
            height: 1.0,
            value: "A1".into(),
            rotation: 0.0,
            width_factor: 1.0,
            oblique: 0.0,
            style: "Standard".into(),
            halign: Default::default(),
            valign: Default::default(),
            backwards: false,
            upside_down: false,
        },
        invisible: false,
        constant: false,
        prompt: String::new(),
        props: Default::default(),
        multiline: None,
        modes: Default::default(),
    }
}

/// A block "B" with a line (layer 0, ByLayer) and an attribute definition with `def`'s
/// properties, and a reference to it with `reference`'s, carrying the attribute.
fn attributed(def: Common, reference: Common) -> Drawing {
    let mut d = Drawing::new_imperial();
    let mut blk = cadcraft_doc::Block::new("B");
    let (c, k) = line_common(Common::default());
    blk.entities.push(block_entity(1, c, k));
    blk.entities.push(block_entity(2, def, EntityKind::AttDef(attrib("TAG"))));
    d.blocks.insert("B".into(), std::sync::Arc::new(blk));
    let EntityKind::Insert(mut ins) = insert_of("B") else { panic!("an insert") };
    ins.attribs.push(attrib("TAG"));
    d.add(&Space::Model, reference, EntityKind::Insert(ins)).unwrap();
    d
}

/// The transparency of the block's line and of the attribute's text, from a list built with
/// transparency on (the line is drawn first, then the text).
fn line_and_text(d: &Drawing) -> (u8, Vec<u8>) {
    let l = build(d, &Space::Model, &with_transparency());
    let (first, rest) = l.prims.split_first().unwrap();
    assert!(!rest.is_empty(), "the attribute is drawn");
    (first.transparency, rest.iter().map(|p| p.transparency).collect())
}

#[test]
fn attributes_draw_with_their_own_transparency() {
    use cadcraft_doc::Transparency::{ByBlock, Percent};
    // A reference at 60 % on an opaque layer: layer-0 ByLayer contents (the line and the
    // attribute) take the reference's layer, so both are opaque.
    let d = attributed(Common::default(), Common { transparency: Percent(60), ..Default::default() });
    let (line, text) = line_and_text(&d);
    assert_eq!(line, 0);
    assert!(text.iter().all(|t| *t == 0), "{text:?}");
    // An attribute definition with its own 50 % in an opaque reference.
    let d = attributed(Common { transparency: Percent(50), ..Default::default() }, Common::default());
    let (line, text) = line_and_text(&d);
    assert_eq!(line, 0);
    assert!(text.iter().all(|t| *t == 50), "{text:?}");
    // ByBlock follows the reference.
    let d = attributed(Common { transparency: ByBlock, ..Default::default() }, Common { transparency: Percent(30), ..Default::default() });
    assert!(line_and_text(&d).1.iter().all(|t| *t == 30));
    // Off: everything opaque.
    assert!(build(&d, &Space::Model, &Options::default()).prims.iter().all(|p| p.transparency == 0));
}

/// A block "K" with a line along y = 0 and the definition `def` (its text at y = 1), referenced
/// at `at` with `attribs`, under ATTMODE `attmode`: the points drawn above the line.
fn drawn_above_line(def: cadcraft_doc::Attrib, attribs: Vec<cadcraft_doc::Attrib>, attmode: i64, at: Vec3) -> Vec<cadcraft_geom::Vec2> {
    let mut d = Drawing::new_imperial();
    d.header.set_i64("ATTMODE", attmode);
    let mut blk = cadcraft_doc::Block::new("K");
    let (c, k) = line_common(Common::default());
    blk.entities.push(block_entity(1, c, k));
    blk.entities.push(block_entity(2, Common::default(), EntityKind::AttDef(def)));
    d.blocks.insert("K".into(), std::sync::Arc::new(blk));
    let EntityKind::Insert(mut ins) = insert_of("K") else { panic!("an insert") };
    ins.insert = at;
    ins.attribs = attribs;
    d.add(&Space::Model, Common::default(), EntityKind::Insert(ins)).unwrap();
    let l = build(&d, &Space::Model, &Options::default());
    l.prims.iter().flat_map(|p| l.points(p).iter().copied()).filter(|p| p.y > at.y + 0.5).collect()
}

fn constant(invisible: bool) -> cadcraft_doc::Attrib {
    cadcraft_doc::Attrib { constant: true, invisible, ..attrib("C") }
}

#[test]
fn a_constant_attribute_definition_draws_its_value_with_the_reference() {
    // #3413: a constant value isn't copied into the reference's attributes; the block draws it.
    let at = Vec3::new(100.0, 200.0, 0.0);
    let pts = drawn_above_line(constant(false), vec![], 1, at);
    assert!(!pts.is_empty(), "the constant value is drawn");
    // Where the definition puts it, moved with the reference.
    assert!(pts.iter().all(|p| p.x > at.x && p.x < at.x + 10.0 && p.y < at.y + 3.0), "{pts:?}");
    // A variable definition draws nothing from the block (its attribute is drawn instead).
    assert!(drawn_above_line(attrib("C"), vec![], 1, at).is_empty());
    // A reference that carries an attribute for the constant (placed, as attributes are, in
    // drawing coordinates where the definition's text lands) draws it once, not twice.
    let mut own = attrib("c");
    own.text.insert = own.text.insert + at;
    assert_eq!(drawn_above_line(constant(false), vec![own], 1, at).len(), pts.len());
}

#[test]
fn many_constant_definitions_are_matched_to_the_attributes_without_comparing_every_pair() {
    // #1923: a reference with N attributes of a block with N constant definitions, the tags N long
    // ones alike up to their last characters, no attribute's a definition's. Asking for each
    // definition whether the reference carries its tag by comparing it with every attribute cost
    // N x N comparisons of whole tags for each copy drawn (many seconds here); gathering the
    // reference's tags once costs milliseconds. The values are empty and the attributes invisible,
    // so drawing them costs nothing.
    const N: usize = 4000;
    let tag = |kind: char, i: usize| format!("{}{kind}{i:05}", "T".repeat(1000));
    let mut d = Drawing::new_imperial();
    let mut blk = cadcraft_doc::Block::new("K");
    for (h, i) in (1..).zip(0..N) {
        let mut a = cadcraft_doc::Attrib { constant: true, ..attrib(&tag('D', i)) };
        a.text.value.clear();
        blk.entities.push(block_entity(h, Common::default(), EntityKind::AttDef(a)));
    }
    d.blocks.insert("K".into(), std::sync::Arc::new(blk));
    let EntityKind::Insert(mut ins) = insert_of("K") else { panic!("an insert") };
    ins.attribs = (0..N).map(|i| cadcraft_doc::Attrib { invisible: true, ..attrib(&tag('A', i)) }).collect();
    d.add(&Space::Model, Common::default(), EntityKind::Insert(ins)).unwrap();
    // Count the tag comparisons between the two sets rather than timing the build: a scan compares
    // every pair (N x N), the ordered lookup about log N per definition, and none means the
    // matching was bypassed.
    let (_, cross_probes) = cadcraft_doc::TagKey::with_cross_probes(1000, || build(&d, &Space::Model, &Options::default()));
    let probes = cross_probes[0] + cross_probes[1];
    assert!((N..N * N / 8).contains(&probes), "expected indexed cross-set work, got {cross_probes:?}");
    // Building the index once costs about N log N comparisons within a set; rebuilding it for each
    // item costs N times that.
    assert!(cross_probes[2] < N * N / 8, "expected the index to be built once, got {cross_probes:?}");
}

#[test]
fn constant_attribute_definitions_follow_attmode() {
    let at = Vec3::ZERO;
    // ATTMODE 0 hides every attribute; 1 the invisible ones; 2 shows them all.
    assert!(drawn_above_line(constant(false), vec![], 0, at).is_empty());
    assert!(drawn_above_line(constant(true), vec![], 1, at).is_empty());
    assert!(!drawn_above_line(constant(true), vec![], 2, at).is_empty());
}

#[test]
fn attributes_follow_the_reference_layer_and_have_no_definition() {
    use cadcraft_doc::Transparency::Percent;
    // A layer-0 ByLayer definition in a reference on a 40 % layer: the line and the attribute
    // both take the reference's layer.
    let mut d = attributed(Common::default(), Common { layer: "Glass".into(), ..Default::default() });
    // Adding the reference made the layer.
    d.layer_mut("Glass").unwrap().transparency = 40;
    let (line, text) = line_and_text(&d);
    assert_eq!(line, 40);
    assert!(text.iter().all(|t| *t == 40), "{text:?}");
    // No definition in the block: the attribute follows the reference (30 %), with or without
    // properties of its own.
    for props in [cadcraft_doc::AttribProps::default(), cadcraft_doc::AttribProps { color: Some(Color::Index(3)), ..Default::default() }] {
        let mut d = Drawing::new_imperial();
        let mut blk = cadcraft_doc::Block::new("B");
        let (c, k) = line_common(Common::default());
        blk.entities.push(block_entity(1, c, k));
        d.blocks.insert("B".into(), std::sync::Arc::new(blk));
        let EntityKind::Insert(mut ins) = insert_of("B") else { panic!("an insert") };
        ins.attribs.push(cadcraft_doc::Attrib { props: props.clone(), ..attrib("TAG") });
        d.add(&Space::Model, Common { transparency: Percent(30), ..Default::default() }, EntityKind::Insert(ins)).unwrap();
        let (line, text) = line_and_text(&d);
        assert_eq!(line, 0, "layer-0 ByLayer contents take the reference's opaque layer");
        assert!(text.iter().all(|t| *t == 30), "{props:?}: {text:?}");
    }
}

#[test]
fn attribute_set_on_layer_zero_does_not_take_the_reference_layer() {
    // #3492: a layer-0 definition in a reference on a 40 % layer. An attribute that takes layer 0
    // from its definition is drawn on the reference's layer, like the line; one set on layer 0
    // itself is drawn on the opaque layer 0.
    let drawn = |layer: Option<&str>| {
        let mut d = Drawing::new_imperial();
        let mut blk = cadcraft_doc::Block::new("B");
        let (c, k) = line_common(Common::default());
        blk.entities.push(block_entity(1, c, k));
        blk.entities.push(block_entity(2, Common::default(), EntityKind::AttDef(attrib("TAG"))));
        d.blocks.insert("B".into(), std::sync::Arc::new(blk));
        let EntityKind::Insert(mut ins) = insert_of("B") else { panic!("an insert") };
        let props = cadcraft_doc::AttribProps { layer: layer.map(Into::into), ..Default::default() };
        ins.attribs.push(cadcraft_doc::Attrib { props, ..attrib("TAG") });
        d.add(&Space::Model, Common { layer: "Glass".into(), ..Default::default() }, EntityKind::Insert(ins)).unwrap();
        d.layer_mut("Glass").unwrap().transparency = 40;
        line_and_text(&d)
    };
    let (inherited_line, inherited) = drawn(None);
    let (line, own) = drawn(Some("0"));
    assert_eq!(line, inherited_line, "the block's contents still take the reference's layer");
    assert!(inherited.iter().all(|t| *t == line), "{inherited:?}");
    assert!(own.iter().all(|t| *t < line), "{own:?}");
}

#[test]
fn attribute_on_layer_zero_of_a_nested_reference_follows_the_outer_reference() {
    // A reference on the opaque layer A, with an attribute set on layer 0, sits inside block
    // Outer beside a layer-0 line; Outer is placed on a 40 % layer. In Outer the attribute is
    // layer-0 content like that line, so both take the outer reference's layer: not layer 0
    // itself, and not layer A, which only the inner block's own line takes.
    let mut d = Drawing::new_imperial();
    d.layers.push(cadcraft_doc::Layer { name: "A".into(), ..Default::default() });
    let mut inner = cadcraft_doc::Block::new("B");
    let (c, k) = line_common(Common::default());
    inner.entities.push(block_entity(1, c, k));
    inner.entities.push(block_entity(2, Common::default(), EntityKind::AttDef(attrib("TAG"))));
    d.blocks.insert("B".into(), std::sync::Arc::new(inner));
    let EntityKind::Insert(mut ins) = insert_of("B") else { panic!("an insert") };
    let props = cadcraft_doc::AttribProps { layer: Some("0".into()), ..Default::default() };
    ins.attribs.push(cadcraft_doc::Attrib { props, ..attrib("TAG") });
    let mut outer = cadcraft_doc::Block::new("Outer");
    let (c, k) = line_common(Common::default());
    outer.entities.push(block_entity(3, c, k));
    outer.entities.push(block_entity(4, Common { layer: "A".into(), ..Default::default() }, EntityKind::Insert(ins)));
    d.blocks.insert("Outer".into(), std::sync::Arc::new(outer));
    d.add(&Space::Model, Common { layer: "Glass".into(), ..Default::default() }, insert_of("Outer")).unwrap();
    d.layer_mut("Glass").unwrap().transparency = 40;
    let l = build(&d, &Space::Model, &with_transparency());
    let [outer_line, inner_line, text @ ..] = l.prims.as_slice() else { panic!("two lines and the attribute") };
    assert!(!text.is_empty(), "the attribute is drawn");
    assert!(inner_line.transparency < outer_line.transparency, "the inner block's line is on layer A");
    assert!(text.iter().all(|p| p.transparency == outer_line.transparency), "the attribute follows the outer reference's layer");
}

#[test]
fn mtext_exact_spacing_ignores_taller_lines() {
    // #711: a doubled middle line pushes the next baseline down with At least, not with Exactly.
    let mtext = |contents: &str, line_spacing: f64, line_spacing_exact: bool| cadcraft_doc::MText {
        insert: Vec3::ZERO,
        height: 1.0,
        width: 10.0,
        attach: 1,
        rotation: 0.0,
        style: "Standard".into(),
        contents: contents.into(),
        line_spacing,
        line_spacing_exact,
        columns: None,
        background: None,
    };
    let d = Drawing::new_imperial();
    let height = |contents: &str, ls: f64, exact: bool| layout_mtext_entity(&d, &mtext(contents, ls, exact)).bounds.height();
    // The plain layout and the paragraph layout (`\p`) both honour the style.
    for mixed in ["A\\P{\\H2x;BB}\\PCC", "\\pxi1;A\\P{\\H2x;BB}\\PCC"] {
        assert!((height(mixed, 1.0, false) - (1.0 + 2.0 * 5.0 / 3.0 + 5.0 / 3.0)).abs() < 1e-9, "{mixed}: at least");
        assert!((height(mixed, 1.0, true) - (1.0 + 2.0 * 5.0 / 3.0)).abs() < 1e-9, "{mixed}: exactly");
        assert!((height(mixed, 2.0, true) - (1.0 + 2.0 * 5.0 / 3.0 * 2.0)).abs() < 1e-9, "{mixed}: exactly, factor 2");
    }
    for exact in [false, true] {
        assert!((height("A\\PBB\\PCC", 1.0, exact) - (1.0 + 2.0 * 5.0 / 3.0)).abs() < 1e-9, "uniform lines, exact {exact}");
    }
}

#[test]
fn table_cell_text_height_scales_with_the_table() {
    let height = |table_h: f64, own: Option<f64>| {
        let d = Drawing::new_imperial();
        let st = crate::table_style_of(&d, &cadcraft_doc::Table::default());
        let cell = cadcraft_doc::TableCell { text: "a".into(), text_height: own, ..Default::default() };
        let t = cadcraft_doc::Table {
            col_widths: vec![500.0],
            row_heights: vec![500.0],
            cells: vec![vec![cell]],
            text_height: table_h * st.text_height,
            ..Default::default()
        };
        crate::table_geometry(&d, &t).texts.first().map(|x| x.height)
    };
    let base = height(1.0, None).unwrap();
    assert_eq!(height(1.0, Some(150.0)), Some(150.0));
    assert_eq!(height(2.0, Some(150.0)), Some(300.0));
    assert_eq!(height(2.0, None), Some(base * 2.0));
}

#[test]
fn cancelled_build_stops_early() {
    use std::sync::Arc;
    use std::sync::atomic::AtomicBool;
    let d = sample();
    let set = Some(Arc::new(AtomicBool::new(true)));
    let full = build(&d, &Space::Model, &Options::default());
    assert!(!full.prims.is_empty());
    let opts = Options { cancel: set.clone(), ..Default::default() };
    assert!(opts.cancelled());
    assert!(build(&d, &Space::Model, &opts).prims.is_empty(), "no entity is drawn once cancelled");
    // A hatch sweep stops at its next pattern line.
    let h = pattern_hatch("ANSI31", 1.0, (0.0, 0.0, 6.0, 4.0));
    let loops = loops_of(&h);
    let drawing = cadcraft_doc::Drawing::new_imperial();
    assert!(!crate::hatch::pattern_lines_until(&drawing, &h, &loops, 0.0, None, None).runs.is_empty());
    assert!(crate::hatch::pattern_lines_until(&drawing, &h, &loops, 0.0, None, set.as_deref()).runs.is_empty());
}

// ---------- locked-layer fade ----------

/// A line on locked layer "Locked" (own transparency `own`) and a line on layer 0.
fn locked_lines(own: cadcraft_doc::Transparency) -> Drawing {
    let mut d = Drawing::new_imperial();
    d.layers.push(cadcraft_doc::Layer { name: "Locked".into(), locked: true, ..Default::default() });
    let (c, k) = line_common(Common { layer: "Locked".into(), transparency: own, ..Default::default() });
    d.add(&Space::Model, c, k).unwrap();
    let (c, k) = line_common(Common::default());
    d.add(&Space::Model, c, k).unwrap();
    d
}

fn faded(l: &DisplayList) -> Vec<u8> {
    l.prims.iter().map(|p| p.transparency).collect()
}

fn on_screen(o: Options) -> Options {
    Options { on_screen: true, ..o }
}

#[test]
fn objects_on_locked_layers_fade_on_screen() {
    use cadcraft_doc::Transparency::{ByLayer, Percent};
    let mut d = locked_lines(ByLayer);
    // Default 50, whether transparency display is on or off; the unlocked line is unchanged.
    for opts in [on_screen(Options::default()), on_screen(with_transparency())] {
        let l = build(&d, &Space::Model, &opts);
        assert_eq!(faded(&l), vec![50, 0]);
        assert!(l.prims[0].alpha() < 255);
        assert_eq!(l.prims[1].alpha(), 255);
    }
    // Builds without the on-screen flag (exports) and plots never fade.
    for opts in [Options::default(), with_transparency()] {
        assert_eq!(faded(&build(&d, &Space::Model, &opts)), vec![0, 0]);
    }
    assert_eq!(faded(&build_plot(&d, &Space::Model, &on_screen(Options::default()))), vec![0, 0]);
    for (v, want) in [(0, 0), (-30, 0), (70, 70)] {
        d.header.set_i64("LAYLOCKFADECTL", v);
        assert_eq!(faded(&build(&d, &Space::Model, &on_screen(Options::default()))), vec![want, 0], "LAYLOCKFADECTL {v}");
    }
    // An object more transparent than the fade keeps its own transparency.
    let d = locked_lines(Percent(80));
    assert_eq!(faded(&build(&d, &Space::Model, &on_screen(with_transparency()))), vec![80, 0]);
    assert_eq!(faded(&build(&d, &Space::Model, &on_screen(Options::default()))), vec![50, 0]);
    assert_eq!(faded(&build(&d, &Space::Model, &with_transparency())), vec![80, 0]);
}

#[test]
fn layer_zero_in_a_block_on_a_locked_layer_fades() {
    let mut d = Drawing::new_imperial();
    d.layers.push(cadcraft_doc::Layer { name: "Locked".into(), locked: true, ..Default::default() });
    let mut blk = cadcraft_doc::Block::new("B");
    let (c, k) = line_common(Common::default());
    blk.entities.push(block_entity(1, c, k));
    d.blocks.insert("B".into(), std::sync::Arc::new(blk));
    d.add(&Space::Model, Common { layer: "Locked".into(), ..Default::default() }, insert_of("B")).unwrap();
    assert_eq!(faded(&build(&d, &Space::Model, &on_screen(Options::default()))), vec![50]);
    assert_eq!(faded(&build(&d, &Space::Model, &Options::default())), vec![0]);
}
#[test]
fn byblock_child_on_an_unlocked_layer_does_not_inherit_the_fade() {
    use cadcraft_doc::Transparency::{ByBlock, ByLayer, Percent};
    // A ByBlock line on unlocked layer "Open" in a block inserted on locked layer "Locked".
    let drawing = |insert_transparency| {
        let mut d = Drawing::new_imperial();
        d.layers.push(cadcraft_doc::Layer { name: "Locked".into(), locked: true, ..Default::default() });
        d.layers.push(cadcraft_doc::Layer { name: "Open".into(), ..Default::default() });
        let mut blk = cadcraft_doc::Block::new("B");
        let (c, k) = line_common(Common { layer: "Open".into(), transparency: ByBlock, ..Default::default() });
        blk.entities.push(block_entity(1, c, k));
        d.blocks.insert("B".into(), std::sync::Arc::new(blk));
        let common = Common { layer: "Locked".into(), transparency: insert_transparency, ..Default::default() };
        d.add(&Space::Model, common, insert_of("B")).unwrap();
        d
    };
    // The child takes the reference's own transparency, not its display fade.
    assert_eq!(faded(&build(&drawing(ByLayer), &Space::Model, &on_screen(with_transparency()))), vec![0]);
    assert_eq!(faded(&build(&drawing(Percent(20)), &Space::Model, &on_screen(with_transparency()))), vec![20]);
}

#[test]
fn byblock_attribute_on_an_unlocked_layer_does_not_inherit_the_fade() {
    use cadcraft_doc::Transparency::{ByBlock, Percent};
    // A ByBlock attribute definition on unlocked layer "Open", in a reference on locked "Locked".
    for (reference, want) in [(cadcraft_doc::Transparency::ByLayer, 0), (Percent(20), 20)] {
        let mut d = attributed(
            Common { layer: "Open".into(), transparency: ByBlock, ..Default::default() },
            Common { layer: "Locked".into(), transparency: reference, ..Default::default() },
        );
        d.layers.push(cadcraft_doc::Layer { name: "Open".into(), ..Default::default() });
        d.layer_mut("Locked").unwrap().locked = true;
        let l = build(&d, &Space::Model, &on_screen(with_transparency()));
        let (line, text) = l.prims.split_first().unwrap();
        assert_eq!(line.transparency, 50, "the layer-0 line takes the locked reference layer's fade");
        assert!(!text.is_empty() && text.iter().all(|p| p.transparency == want), "{:?}", faded(&l));
    }
}

/// #1434: a closed polyline with a global width narrower than a pixel loses whole sides at
/// some zooms, while the same polyline with width 0 always shows every side.
#[test]
fn thin_wide_polyline_keeps_every_side_at_every_zoom() {
    let square = |const_width: f64| {
        let mut d = Drawing::new_imperial();
        let vertices = [(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)].map(|(x, y)| PolyVertex::new(Vec2::new(x, y))).to_vec();
        let p = cadcraft_doc::LwPolyline { vertices, closed: true, const_width, elevation: 0.0, plinegen: false };
        d.add(&Space::Model, Common::default(), EntityKind::LwPolyline(p)).unwrap();
        d
    };
    // Side midpoints and the direction across each side.
    let sides = [("bottom", Vec2::new(5.0, 0.0)), ("right", Vec2::new(10.0, 5.0)), ("top", Vec2::new(5.0, 10.0)), ("left", Vec2::new(0.0, 5.0))];
    let mut missing = Vec::new();
    for const_width in [0.0, 0.01, 0.05] {
        let d = square(const_width);
        for step in 0..40 {
            let scale = 20.0 + f64::from(step) * 0.37;
            let px = 1.0 / scale;
            let l = build(&d, &Space::Model, &screen(px, None));
            let v = View { center: Vec2::new(5.17, 4.62), scale, width: 400, height: 400 };
            // No anti-aliasing: pixel-centre coverage, as the GPU canvas rasterises (no MSAA).
            let pm = render(&l, &v, &RasterOptions { background: Rgb(0, 0, 0), antialias: false, ..Default::default() }).unwrap();
            for (name, mid) in sides {
                let (sx, sy) = v.to_screen(mid);
                let lit = (-2i32..=2)
                    .flat_map(|dy| (-2i32..=2).map(move |dx| (dx, dy)))
                    .any(|(dx, dy)| pm.pixel((sx as i32 + dx) as u32, (sy as i32 + dy) as u32).is_some_and(|c| c.red() > 0));
                if !lit {
                    missing.push(format!("width {const_width} scale {scale:.2} ({:.2} px wide): {name} side missing", const_width * scale));
                }
            }
        }
    }
    assert!(missing.is_empty(), "{} misses:\n{}", missing.len(), missing.join("\n"));
}

/// #1434: on screen a wide polyline also draws its centre line (a hairline in its colour, solid and
/// dashed alike); plots and exports (`min_dash` 0) draw the band alone.
#[test]
fn wide_polyline_centre_line_is_drawn_on_screen_only() {
    for lt in ["Continuous", "DASHED"] {
        let drawing = |transparency: u8| {
            let mut d = Drawing::new_imperial();
            d.linetypes.extend(cadcraft_doc::library::standard_linetypes().into_iter().filter(|l| l.name == "DASHED"));
            let vertices = [(0.0, 0.0), (3.0, 0.0), (3.0, 3.0)].map(|(x, y)| PolyVertex::new(Vec2::new(x, y))).to_vec();
            let p = cadcraft_doc::LwPolyline { vertices, closed: false, const_width: 0.2, elevation: 0.0, plinegen: false };
            let common = Common {
                color: Color::Index(1),
                linetype: lt.into(),
                lineweight: cadcraft_doc::Lineweight::Mm100(50),
                transparency: cadcraft_doc::Transparency::Percent(transparency),
                ..Default::default()
            };
            d.add(&Space::Model, common, EntityKind::LwPolyline(p)).unwrap();
            d
        };
        let d = drawing(0);
        let opts = Options { lineweights: true, transparency: true, ..screen(0.01, None) };
        let lines = |l: &DisplayList| l.prims.iter().filter(|p| p.kind == Kind::Polyline).count();
        let on_screen = build(&d, &Space::Model, &opts);
        assert!(on_screen.prims.iter().any(|p| p.kind == Kind::Tris), "{lt}: the band");
        let hair: Vec<&DPrim> = on_screen.prims.iter().filter(|p| p.kind == Kind::Polyline).collect();
        assert!(!hair.is_empty(), "{lt}: the centre line on screen");
        assert!(hair.iter().all(|p| p.color == Rgb(255, 0, 0) && p.lw == 0.0), "{lt}: hairline in the polyline's colour");
        assert!(on_screen.points(hair[0]).iter().all(|q| q.y.abs() < 1e-9 || (q.x - 3.0).abs() < 1e-9), "{lt}: on the centre line");
        assert_eq!(lines(&build(&d, &Space::Model, &Options { min_dash: 0.0, ..opts.clone() })), 0, "{lt}: exports draw the band alone");
        assert_eq!(lines(&build_plot(&d, &Space::Model, &opts)), 0, "{lt}: plots draw the band alone");
        // Its alpha would add up along the centre: a transparent band gets no hairline.
        let see_through = build(&drawing(50), &Space::Model, &opts);
        assert!(see_through.prims.iter().any(|p| p.kind == Kind::Tris && p.transparency == 50), "{lt}: the transparent band");
        assert_eq!(lines(&see_through), 0, "{lt}: a transparent band gets no hairline");
    }
}

/// Each primitive stroked or filled on its own, as `render` did before it batched hairlines.
fn render_one_by_one(list: &DisplayList, view: &View, o: &RasterOptions) -> tiny_skia::Pixmap {
    use tiny_skia::{FillRule, LineCap, LineJoin, Paint, PathBuilder, Pixmap, Stroke, Transform};
    let mut pm = Pixmap::new(view.width, view.height).unwrap();
    pm.fill(tiny_skia::Color::from_rgba8(o.background.0, o.background.1, o.background.2, 255));
    for p in &list.prims {
        let c = p.display_rgb(o.background);
        let mut paint = Paint::default();
        paint.set_color_rgba8(c.0, c.1, c.2, p.alpha());
        paint.anti_alias = o.antialias;
        let mut pb = PathBuilder::new();
        match p.kind {
            Kind::Polyline => {
                for (i, q) in list.points(p).iter().enumerate() {
                    let (x, y) = view.to_screen(*q);
                    if i == 0 {
                        pb.move_to(x, y);
                    } else {
                        pb.line_to(x, y);
                    }
                }
                if let Some(path) = pb.finish() {
                    let w = if o.px_per_mm > 0.0 && p.lw > 0.0 { (p.lw * o.px_per_mm).max(o.hairline) } else { o.hairline };
                    let stroke = Stroke { width: w, line_cap: LineCap::Round, line_join: LineJoin::Round, ..Default::default() };
                    pm.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
                }
            }
            Kind::Tris => {
                for t in list.points(p).chunks(3) {
                    let [a, b, c] = t else { continue };
                    let ((ax, ay), (bx, by), (cx, cy)) = (view.to_screen(*a), view.to_screen(*b), view.to_screen(*c));
                    pb.move_to(ax, ay);
                    pb.line_to(bx, by);
                    pb.line_to(cx, cy);
                    pb.close();
                }
                if let Some(path) = pb.finish() {
                    pm.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
                }
            }
            _ => panic!("not drawn by this reference"),
        }
    }
    pm
}

fn push_prim(l: &mut DisplayList, kind: Kind, color: Rgb, transparency: u8, lw: f32, pts: &[Vec2]) {
    let arr = if kind == Kind::Tris { &mut l.tris } else { &mut l.verts };
    let start = arr.len() as u32;
    arr.extend_from_slice(pts);
    for p in pts.iter().filter(|p| p.is_finite() && p.x.abs() < 1e6) {
        l.bounds.add(*p);
    }
    l.prims.push(DPrim { handle: VIEWPORT_CONTENT, color, aci7: false, lw, transparency, kind, start, len: pts.len() as u32 });
}

/// Hairline polylines with the same paint are stroked as one path; the pixels must be exactly
/// those of stroking each on its own, whatever breaks a run (colour, transparency, lineweight,
/// fills, unusable coordinates) and with overlaps, caps and dots.
#[test]
fn raster_hairline_batches_match_one_by_one() {
    let red = Rgb(255, 0, 0);
    let blue = Rgb(0, 0, 255);
    let mut l = DisplayList::default();
    // A hatch-like run of crossing, overlapping and touching lines in one colour.
    for i in 0..40 {
        let x = f64::from(i) * 0.37;
        push_prim(&mut l, Kind::Polyline, red, 0, 0.0, &[Vec2::new(x, 0.0), Vec2::new(x + 6.0, 9.0)]);
        push_prim(&mut l, Kind::Polyline, red, 0, 0.0, &[Vec2::new(x + 3.0, 0.0), Vec2::new(x - 2.0, 9.0), Vec2::new(x + 1.0, 4.0)]);
    }
    // Zero-length (a dot), single-point (nothing), and repeated lines.
    push_prim(&mut l, Kind::Polyline, red, 0, 0.0, &[Vec2::new(2.0, 2.0), Vec2::new(2.0, 2.0)]);
    push_prim(&mut l, Kind::Polyline, red, 0, 0.0, &[Vec2::new(3.0, 3.0)]);
    push_prim(&mut l, Kind::Polyline, red, 0, 0.0, &[Vec2::new(1.0, 1.0), Vec2::new(8.0, 2.0)]);
    push_prim(&mut l, Kind::Polyline, red, 0, 0.0, &[Vec2::new(1.0, 1.0), Vec2::new(8.0, 2.0)]);
    // Transparent lines build up where they overlap, within a run and across runs.
    for i in 0..10 {
        let y = f64::from(i) * 0.2;
        push_prim(&mut l, Kind::Polyline, blue, 50, 0.0, &[Vec2::new(0.0, y), Vec2::new(12.0, 8.0 - y)]);
    }
    push_prim(&mut l, Kind::Polyline, blue, 20, 0.0, &[Vec2::new(0.0, 5.0), Vec2::new(12.0, 5.0)]);
    // A lineweight (a filled outline when lineweights are shown), a fill, then the run again.
    push_prim(&mut l, Kind::Polyline, red, 0, 0.5, &[Vec2::new(0.0, 6.0), Vec2::new(12.0, 7.0), Vec2::new(5.0, 2.0)]);
    push_prim(&mut l, Kind::Tris, blue, 30, 0.0, &[Vec2::new(4.0, 4.0), Vec2::new(9.0, 4.0), Vec2::new(6.0, 8.0)]);
    push_prim(&mut l, Kind::Polyline, red, 0, 0.0, &[Vec2::new(0.0, 8.0), Vec2::new(12.0, 1.0)]);
    // Unusable or far-out coordinates are stroked on their own, as before.
    push_prim(&mut l, Kind::Polyline, red, 0, 0.0, &[Vec2::new(1.0, 1.0), Vec2::new(f64::NAN, 3.0), Vec2::new(9.0, 9.0)]);
    push_prim(&mut l, Kind::Polyline, red, 0, 0.0, &[Vec2::new(-1e12, 4.0), Vec2::new(1e12, 4.5)]);
    push_prim(&mut l, Kind::Polyline, red, 0, 0.0, &[Vec2::new(5.0, -1e7), Vec2::new(5.5, 1e7)]);
    push_prim(&mut l, Kind::Polyline, red, 0, 0.0, &[Vec2::new(0.0, 0.5), Vec2::new(12.0, 0.5)]);
    // Partly and wholly off screen.
    push_prim(&mut l, Kind::Polyline, red, 0, 0.0, &[Vec2::new(-30.0, -30.0), Vec2::new(40.0, 30.0)]);
    push_prim(&mut l, Kind::Polyline, red, 0, 0.0, &[Vec2::new(100.0, 100.0), Vec2::new(120.0, 101.0)]);
    let view = View::fit(&l.bounds, 160, 120, 0.05);
    let bg = Rgb(33, 40, 48);
    for o in [
        RasterOptions::default(),
        RasterOptions { antialias: false, ..Default::default() },
        RasterOptions { hairline: 0.5, ..Default::default() },
        RasterOptions { hairline: 0.0, antialias: false, ..Default::default() },
        RasterOptions { px_per_mm: 4.0, background: Rgb(255, 255, 255), ..Default::default() },
        RasterOptions { hairline: 1.5, background: bg, ..Default::default() },
    ] {
        let fast = render(&l, &view, &o).unwrap();
        let reference = render_one_by_one(&l, &view, &o);
        assert!(fast.data() == reference.data(), "pixels differ with {o:?}");
    }
}

/// A real hatch pattern (many parallel lines in one colour) renders exactly as stroked line by
/// line.
#[test]
fn raster_hatch_pattern_matches_one_by_one() {
    let mut d = sample();
    d.add(&Space::Model, Common::default(), EntityKind::Hatch(pattern_hatch("ANSI31", 0.2, (0.0, 0.0, 10.0, 10.0)))).unwrap();
    let l = build(&d, &Space::Model, &Options::default());
    assert!(l.prims.len() > 20);
    let view = View::fit(&l.bounds, 300, 200, 0.05);
    for o in [RasterOptions::default(), RasterOptions { background: Rgb(255, 255, 255), ..Default::default() }] {
        assert!(render(&l, &view, &o).unwrap().data() == render_one_by_one(&l, &view, &o).data());
    }
}

/// An OLE2FRAME draws its frame, the rectangle from its two corner points (#2422), and nothing
/// when a corner is missing.
#[test]
fn ole_frame_draws_its_outline() {
    let tag = |code: i32, value: &str| cadcraft_doc::RawTag { code, value: value.into() };
    let frame =
        |tags: Vec<cadcraft_doc::RawTag>| EntityKind::Unknown(cadcraft_doc::Unknown { dxf_type: "OLE2FRAME".into(), tags, graphics: Vec::new() });
    let mut d = Drawing::new_imperial();
    d.add(&Space::Model, Common::default(), frame(vec![tag(10, "30"), tag(20, "-19"), tag(11, "35"), tag(21, "-22")])).unwrap();
    d.add(&Space::Model, Common::default(), frame(vec![tag(10, "1"), tag(20, "2")])).unwrap();
    let l = build(&d, &Space::Model, &Options { tolerance: 0.01, ..Default::default() });
    assert_eq!(l.prims.len(), 1, "only the frame with both corners is drawn");
    assert_eq!(l.prims[0].len, 5, "a closed rectangle: five points");
}

/// `Options::linetypes` off draws a dashed line, a dashed wide polyline and a linetype on a layer
/// as the same whole line a Continuous one draws: what hit tests look at.
#[test]
fn without_linetypes_every_line_is_drawn_whole() {
    let drawing = |lt: &str| {
        let mut d = Drawing::new_imperial();
        d.linetypes.extend(cadcraft_doc::library::standard_linetypes().into_iter().filter(|l| l.name == "DASHED"));
        d.layer_mut("0").unwrap().linetype = lt.into();
        let line = EntityKind::Line(cadcraft_doc::Line { a: Vec3::new(0.0, 0.0, 0.0), b: Vec3::new(30.0, 0.0, 0.0) });
        d.add(&Space::Model, Common::default(), line).unwrap();
        let vertices = [(0.0, 5.0), (30.0, 5.0)].map(|(x, y)| PolyVertex::new(Vec2::new(x, y))).to_vec();
        let wide = cadcraft_doc::LwPolyline { vertices, closed: false, const_width: 0.2, elevation: 0.0, plinegen: false };
        d.add(&Space::Model, Common::default(), EntityKind::LwPolyline(wide)).unwrap();
        d
    };
    let whole = Options { linetypes: false, ..Options::default() };
    let continuous = build(&drawing("Continuous"), &Space::Model, &Options::default());
    let dashed = build(&drawing("DASHED"), &Space::Model, &whole);
    assert_eq!(dashed.prims.len(), continuous.prims.len());
    assert_eq!(dashed.verts, continuous.verts);
    assert_eq!(dashed.tris, continuous.tris);
    let drawn = build(&drawing("DASHED"), &Space::Model, &Options::default());
    assert!(drawn.prims.len() > 2 * continuous.prims.len(), "drawn with its linetype: {} primitives", drawn.prims.len());
}

/// A proxy draws its proxy graphics like block contents: layer 0 and ByBlock in the picture are
/// the proxy's own, and the proxy's layer hides all of it.
#[test]
fn proxy_graphics_draw_like_block_contents() {
    let mut d = Drawing::new_imperial();
    d.layers.push(cadcraft_doc::Layer { name: "Notes".into(), color: Color::Index(3), ..Default::default() });
    let byblock = Common { color: Color::ByBlock, ..Default::default() };
    let graphics = vec![
        block_entity(7, byblock, EntityKind::Line(cadcraft_doc::Line { a: Vec3::ZERO, b: Vec3::new(10.0, 0.0, 0.0) })),
        block_entity(
            7,
            Common { color: Color::Index(1), ..Default::default() },
            EntityKind::Circle(cadcraft_doc::Circle { center: Vec3::new(15.0, 0.0, 0.0), radius: 5.0 }),
        ),
    ];
    let proxy = EntityKind::Unknown(cadcraft_doc::Unknown { dxf_type: "ACAD_PROXY_ENTITY".into(), tags: Vec::new(), graphics });
    d.add(&Space::Model, Common { layer: "Notes".into(), ..Default::default() }, proxy).unwrap();
    let l = build(&d, &Space::Model, &Options::default());
    assert_eq!(l.prims.iter().map(|p| p.color).collect::<Vec<_>>(), [Rgb(0, 255, 0), Rgb(255, 0, 0)]);
    let b = d.extents(&Space::Model);
    assert!((b.min.x, b.max.x, b.max.y) == (0.0, 20.0, 5.0), "{b:?}");
    d.layer_mut("Notes").unwrap().frozen = true;
    assert!(build(&d, &Space::Model, &Options::default()).prims.is_empty());
}

/// On a locked layer, a proxy's graphics fade like a block's contents: layer 0 in the picture takes
/// the proxy's fade, a ByBlock part on an unlocked layer only the proxy's own transparency.
#[test]
fn proxy_graphics_on_a_locked_layer_fade_like_block_contents() {
    use cadcraft_doc::Transparency::{ByBlock, ByLayer, Percent};
    for (own, want) in [(ByLayer, 0), (Percent(20), 20)] {
        let mut d = Drawing::new_imperial();
        d.layers.push(cadcraft_doc::Layer { name: "Locked".into(), locked: true, ..Default::default() });
        d.layers.push(cadcraft_doc::Layer { name: "Open".into(), ..Default::default() });
        let line = |x: f64| EntityKind::Line(cadcraft_doc::Line { a: Vec3::new(x, 0.0, 0.0), b: Vec3::new(x + 1.0, 0.0, 0.0) });
        let graphics = vec![
            block_entity(7, Common::default(), line(0.0)),
            block_entity(7, Common { layer: "Open".into(), transparency: ByBlock, ..Default::default() }, line(2.0)),
        ];
        let proxy = EntityKind::Unknown(cadcraft_doc::Unknown { dxf_type: "ACAD_PROXY_ENTITY".into(), tags: Vec::new(), graphics });
        d.add(&Space::Model, Common { layer: "Locked".into(), transparency: own, ..Default::default() }, proxy).unwrap();
        assert_eq!(faded(&build(&d, &Space::Model, &on_screen(with_transparency()))), vec![50.max(want), want], "{own:?}");
    }
}

/// A broken table whose parts, with their repeated labels, together hold more cells than a table may
/// lay out is drawn as its outline, though the table's own cells are within the limit.
#[test]
fn broken_table_cells_count_across_its_parts() {
    let d = Drawing::new_imperial();
    let t = cadcraft_doc::Table {
        col_widths: vec![1.0; 600],
        row_heights: vec![1.0; 1000],
        title: true,
        header: true,
        breaks: Some(cadcraft_doc::TableBreak { enabled: true, height: 3.0, ..Default::default() }),
        ..Default::default()
    };
    assert!(t.parts().len() > 500 && 1000 * 600 <= crate::MAX_LAYOUT_CELLS);
    let g = crate::table_geometry(&d, &t);
    let parts = t.parts();
    assert_eq!((g.lines.len(), g.texts.len(), g.fills.len()), (4 * parts.len(), 0, 0));
    // Each part's box starts at its own origin.
    let top = |i: usize| g.lines[4 * i].a;
    assert!((0..parts.len()).all(|i| top(i) == parts[i].origin));
}

#[test]
fn rotated_and_reversed_copies_of_a_curved_loop_fill_once() {
    let ring = |rot: usize, rev: bool| {
        let mut v: Vec<PolyVertex> = [(0.0, 0.0, 0.5), (4.0, 0.0, -0.25), (4.0, 3.0, 0.0), (0.0, 3.0, 0.1)]
            .map(|(x, y, bulge)| PolyVertex { bulge, ..PolyVertex::new(Vec2::new(x, y)) })
            .to_vec();
        if rev {
            // The same boundary wound the other way: bulges move to the other end of their edge and flip.
            let b: Vec<f64> = v.iter().map(|q| q.bulge).collect();
            v.reverse();
            let n = v.len();
            for (j, q) in v.iter_mut().enumerate() {
                q.bulge = -b[(n - 1 - j + n - 1) % n];
            }
        }
        v.rotate_left(rot);
        HatchLoop { vertices: v, outer: true, boundary_flags: None, sources: Vec::new() }
    };
    let mut h = pattern_hatch("SOLID", 1.0, (0.0, 0.0, 1.0, 1.0));
    h.loops = vec![ring(0, false), ring(2, false), ring(1, true), ring(3, true)];
    assert_eq!(loops_of(&h).len(), 1);
    // A different boundary is kept.
    h.loops.push(HatchLoop {
        vertices: ring(0, false).vertices.into_iter().map(|q| PolyVertex { bulge: 0.0, ..q }).collect(),
        outer: true,
        boundary_flags: None,
        sources: Vec::new(),
    });
    assert_eq!(loops_of(&h).len(), 2);
}

#[test]
fn ar_conc_shows_stones_and_dots_on_a_small_object() {
    // #3140: AR-CONC at scale 1 drew a few strokes 2.4 long several units apart, so a 4x4 square
    // came out nearly blank. It now draws small closed stones (triangles) and dots.
    let h = pattern_hatch("AR-CONC", 1.0, (0.0, 0.0, 4.0, 4.0));
    let runs = crate::hatch::pattern_lines(&Drawing::new_imperial(), &h, &loops_of(&h), 0.0, None);
    let strokes: Vec<&Vec<Vec2>> = runs.iter().filter(|r| r.len() == 2).collect();
    let dots = runs.iter().filter(|r| r.len() == 1).count();
    assert!(strokes.len() >= 12 && dots >= 12, "{} strokes, {dots} dots", strokes.len());
    assert!(strokes.iter().all(|r| (r[1] - r[0]).len() < 0.8), "{strokes:?}");
    // Every stroke well inside the square meets two others end to end: each stone is closed.
    let inner = Bounds2::new(Vec2::new(1.0, 1.0), Vec2::new(3.0, 3.0));
    let ends: Vec<Vec2> = strokes.iter().flat_map(|r| [r[0], r[1]]).collect();
    let mut checked = 0;
    for r in strokes.iter().filter(|r| inner.contains(r[0]) && inner.contains(r[1])) {
        for p in [r[0], r[1]] {
            assert_eq!(ends.iter().filter(|q| (**q - p).len() < 1e-9).count(), 2, "{p:?}");
        }
        checked += 1;
    }
    assert!(checked >= 3, "{checked}");
}

#[test]
fn ar_conc_stones_do_not_cross() {
    // The stones sit side by side: no stroke crosses another at a point inside both.
    let h = pattern_hatch("AR-CONC", 1.0, (0.0, 0.0, 16.0, 16.0));
    let runs = crate::hatch::pattern_lines(&Drawing::new_imperial(), &h, &loops_of(&h), 0.0, None);
    let strokes: Vec<&Vec<Vec2>> = runs.iter().filter(|r| r.len() == 2).collect();
    assert!(strokes.len() >= 100, "{}", strokes.len());
    let side = |p: Vec2, q: Vec2, r: Vec2| (q.x - p.x) * (r.y - p.y) - (q.y - p.y) * (r.x - p.x);
    let crosses =
        |s: &[Vec2], t: &[Vec2]| side(s[0], s[1], t[0]) * side(s[0], s[1], t[1]) < -1e-12 && side(t[0], t[1], s[0]) * side(t[0], t[1], s[1]) < -1e-12;
    for (i, s) in strokes.iter().enumerate() {
        for t in &strokes[i + 1..] {
            assert!(!crosses(s, t), "{s:?} crosses {t:?}");
        }
    }
}

#[test]
fn mtext_background_mask_emits_mask_before_text() {
    let mut d = Drawing::new_metric();
    d.add(
        &Space::Model,
        Common::default(),
        EntityKind::MText(cadcraft_doc::MText {
            insert: Vec3::ZERO,
            height: 2.0,
            width: 0.0,
            attach: 1,
            rotation: 0.25,
            style: "Standard".into(),
            contents: "ANCHOR".into(),
            line_spacing: 1.0,
            line_spacing_exact: false,
            columns: None,
            background: Some(cadcraft_doc::MTextBackground { mask: 2, color: None, scale: 1.5 }),
        }),
    )
    .unwrap();
    let list = build(&d, &Space::Model, &Options::default());
    let mask_idx = list.prims.iter().position(|p| p.kind == Kind::Mask).expect("background mask");
    assert_eq!(mask_idx, 0, "mask must precede text primitives");

    let mut d2 = Drawing::new_metric();
    d2.add(
        &Space::Model,
        Common::default(),
        EntityKind::MText(cadcraft_doc::MText {
            insert: Vec3::ZERO,
            height: 2.0,
            width: 0.0,
            attach: 1,
            rotation: 0.0,
            style: "Standard".into(),
            contents: "COLORED".into(),
            line_spacing: 1.0,
            line_spacing_exact: false,
            columns: None,
            background: Some(cadcraft_doc::MTextBackground { mask: 1, color: Some(Color::Index(3)), scale: 1.5 }),
        }),
    )
    .unwrap();
    let list2 = build(&d2, &Space::Model, &Options::default());
    assert!(list2.prims.iter().any(|p| p.kind == Kind::Tris && p.color == Rgb(0, 255, 0)), "green background fill");
    assert!(!list2.prims.iter().any(|p| p.kind == Kind::Mask));
    // Border offset factor 1.5 with height 2.0 expands each side by (1.5 - 1.0) * 2.0 = 1.0.
    let mut d2_plain = Drawing::new_metric();
    d2_plain
        .add(
            &Space::Model,
            Common::default(),
            EntityKind::MText(cadcraft_doc::MText {
                insert: Vec3::ZERO,
                height: 2.0,
                width: 0.0,
                attach: 1,
                rotation: 0.0,
                style: "Standard".into(),
                contents: "COLORED".into(),
                line_spacing: 1.0,
                line_spacing_exact: false,
                columns: None,
                background: None,
            }),
        )
        .unwrap();
    let plain_list = build(&d2_plain, &Space::Model, &Options::default());
    // The mask box is the layout block grown by the border offset, so it covers the
    // drawn ink plus at least the offset on each side (the block can exceed the ink
    // where a glyph inks short of its advance).
    assert!(
        list2.bounds.width() - plain_list.bounds.width() >= 2.0 - 1e-6,
        "mask width margin: {} vs plain {}",
        list2.bounds.width(),
        plain_list.bounds.width()
    );
    assert!(
        list2.bounds.height() - plain_list.bounds.height() >= 2.0 - 1e-6,
        "mask height margin: {} vs plain {}",
        list2.bounds.height(),
        plain_list.bounds.height()
    );
}

#[test]
fn mtext_background_mask_stays_paper_mask_under_monochrome_ctb() {
    let mut d = Drawing::new_metric();
    d.add(
        &Space::Model,
        Common::default(),
        EntityKind::MText(cadcraft_doc::MText {
            insert: Vec3::new(5.0, 5.0, 0.0),
            height: 2.0,
            width: 0.0,
            attach: 1,
            rotation: 0.5,
            style: "Standard".into(),
            contents: "MASKED".into(),
            line_spacing: 1.0,
            line_spacing_exact: false,
            columns: None,
            background: Some(cadcraft_doc::MTextBackground { mask: 3, color: None, scale: 1.5 }),
        }),
    )
    .unwrap();
    let opts = Options {
        plot_style_table: Some(std::sync::Arc::new(cadcraft_doc::PlotStyleTable::builtin("monochrome.ctb").unwrap())),
        ..Default::default()
    };
    let list = build_plot(&d, &Space::Model, &opts);
    let mask_idx = list.prims.iter().position(|p| p.kind == Kind::Mask).expect("Kind::Mask must remain");
    let text_idx = list.prims.iter().position(|p| p.kind != Kind::Mask).expect("text prims");
    assert!(mask_idx < text_idx, "Kind::Mask must precede text under monochrome.ctb");
}

/// Through a colour-dependent plot style table that prints every index colour black, a line and
/// a solid hatch with a true colour keep that colour, white too and when the true colour is the
/// layer's, while the same objects in index colours print black.
#[test]
fn a_true_colour_keeps_its_colour_through_a_colour_dependent_table() {
    let (white, orange) = (Rgb(255, 255, 255), Rgb(200, 100, 50));
    let mut d = Drawing::new_metric();
    d.layers.push(cadcraft_doc::Layer { name: "Orange".into(), color: Color::True(orange), ..Default::default() });
    // One line and one solid hatch per row: true white, true orange, orange by the layer's true
    // colour, index 7, index 1.
    let rows = [
        Common { color: Color::True(white), ..Default::default() },
        Common { color: Color::True(orange), ..Default::default() },
        Common { layer: "Orange".into(), ..Default::default() },
        Common { color: Color::Index(7), ..Default::default() },
        Common { color: Color::Index(1), ..Default::default() },
    ];
    for (row, common) in rows.into_iter().enumerate() {
        let y = row as f64;
        let line = cadcraft_doc::Line { a: Vec3::new(0.0, y, 0.0), b: Vec3::new(10.0, y, 0.0) };
        d.add(&Space::Model, common.clone(), EntityKind::Line(line)).unwrap();
        let fill = Hatch { solid: true, pattern: "SOLID".into(), ..pattern_hatch("SOLID", 1.0, (20.0, y - 0.2, 30.0, y + 0.2)) };
        d.add(&Space::Model, common, EntityKind::Hatch(fill)).unwrap();
    }
    // The one colour of each row: its line and its hatch are drawn in the same colour.
    let colours = |l: &DisplayList| -> Vec<Rgb> {
        let row_of = |p: &DPrim| l.points(p).first().map(|q| q.y.round());
        (0..5)
            .map(|row| {
                let mut seen: Vec<Rgb> = l.prims.iter().filter(|p| row_of(p) == Some(f64::from(row))).map(|p| p.color).collect();
                assert!(seen.len() >= 2, "row {row}: a line and a fill");
                seen.dedup();
                assert_eq!(seen.len(), 1, "row {row}: {seen:?}");
                seen[0]
            })
            .collect()
    };
    let black = Rgb(0, 0, 0);
    let monochrome = Options {
        plot_style_table: Some(std::sync::Arc::new(cadcraft_doc::PlotStyleTable::builtin("monochrome.ctb").unwrap())),
        ..Default::default()
    };
    assert_eq!(colours(&build_plot(&d, &Space::Model, &monochrome)), vec![white, orange, orange, black, black]);
    // Without a table the true colours are the same, and index colour 1 is still red.
    let plain = colours(&build_plot(&d, &Space::Model, &Options::default()));
    assert_eq!((&plain[..3], plain[4]), (&[white, orange, orange][..], Rgb(255, 0, 0)));
}

#[test]
fn mtext_background_mask_resolves_bylayer_byblock_and_nonfinite_rotation() {
    let mut d = Drawing::new_metric();
    d.layers.push(cadcraft_doc::Layer { name: "RED_LAYER".into(), color: Color::Index(1), ..Default::default() });
    d.add(
        &Space::Model,
        Common { layer: "RED_LAYER".into(), ..Default::default() },
        EntityKind::MText(cadcraft_doc::MText {
            insert: Vec3::ZERO,
            height: 2.0,
            width: 0.0,
            attach: 1,
            rotation: f64::NAN,
            style: "Standard".into(),
            contents: "BYLAYER".into(),
            line_spacing: 1.0,
            line_spacing_exact: false,
            columns: None,
            background: Some(cadcraft_doc::MTextBackground { mask: 1, color: Some(Color::ByLayer), scale: 1.5 }),
        }),
    )
    .unwrap();
    let mut blk = cadcraft_doc::Block::new("BG_BLK");
    blk.entities.push(block_entity(
        8001,
        Common { layer: "0".into(), ..Default::default() },
        EntityKind::MText(cadcraft_doc::MText {
            insert: Vec3::new(0.0, 20.0, 0.0),
            height: 2.0,
            width: 0.0,
            attach: 1,
            rotation: 0.0,
            style: "Standard".into(),
            contents: "BYBLOCK".into(),
            line_spacing: 1.0,
            line_spacing_exact: false,
            columns: None,
            background: Some(cadcraft_doc::MTextBackground { mask: 1, color: Some(Color::ByBlock), scale: 1.5 }),
        }),
    ));
    d.blocks.insert("BG_BLK".into(), std::sync::Arc::new(blk));
    let mut ins = insert_of("BG_BLK");
    if let EntityKind::Insert(ref mut i) = ins {
        i.insert = Vec3::new(0.0, 20.0, 0.0);
    }
    d.add(&Space::Model, Common { color: Color::Index(5), ..Default::default() }, ins).unwrap();

    let list = build(&d, &Space::Model, &Options::default());
    assert!(list.prims.iter().any(|p| p.kind == Kind::Tris && p.color == Rgb(255, 0, 0)), "ByLayer red background fill");
    assert!(list.prims.iter().any(|p| p.kind == Kind::Tris && p.color == Rgb(0, 0, 255)), "ByBlock blue background fill");
    assert!(list.tris.iter().all(|v| v.x.is_finite() && v.y.is_finite()), "non-finite rotation must yield finite background tris");

    // Multiline ATTRIB without ATTDEF and with empty props inherits INSERT block_color for ByBlock background mask.
    let mut d_attr = Drawing::new_metric();
    d_attr.blocks.insert("EMPTY_BLK".into(), std::sync::Arc::new(cadcraft_doc::Block::new("EMPTY_BLK")));
    let mut ins_attr = insert_of("EMPTY_BLK");
    if let EntityKind::Insert(ref mut i) = ins_attr {
        i.attribs.push(cadcraft_doc::Attrib {
            tag: "TAG".into(),
            text: cadcraft_doc::Text {
                insert: Vec3::ZERO,
                align_pt: None,
                height: 2.0,
                value: "ATTR".into(),
                rotation: 0.0,
                width_factor: 1.0,
                oblique: 0.0,
                style: "Standard".into(),
                halign: Default::default(),
                valign: Default::default(),
                backwards: false,
                upside_down: false,
            },
            multiline: Some(cadcraft_doc::MultilineAttrib {
                mtext: cadcraft_doc::MText {
                    insert: Vec3::ZERO,
                    height: 2.0,
                    width: 0.0,
                    attach: 1,
                    rotation: 0.0,
                    style: "Standard".into(),
                    contents: "ATTR".into(),
                    line_spacing: 1.0,
                    line_spacing_exact: false,
                    columns: None,
                    background: Some(cadcraft_doc::MTextBackground { mask: 1, color: Some(Color::ByBlock), scale: 1.5 }),
                },
                read_as: "ATTR".into(),
            }),
            invisible: false,
            constant: false,
            prompt: String::new(),
            props: cadcraft_doc::AttribProps::default(),
            modes: cadcraft_doc::AttribModes::default(),
        });
    }
    d_attr.add(&Space::Model, Common { color: Color::Index(3), ..Default::default() }, ins_attr).unwrap();
    let attr_list = build(&d_attr, &Space::Model, &Options::default());
    assert!(attr_list.prims.iter().any(|p| p.kind == Kind::Tris && p.color == Rgb(0, 255, 0)), "Attrib ByBlock green background fill");

    // MLeader with opts.text == false must not emit MText background mask triangles.
    let mut d_ml = Drawing::new_metric();
    d_ml.add(
        &Space::Model,
        Common::default(),
        EntityKind::MLeader(cadcraft_doc::MLeader {
            leaders: Vec::new(),
            landing: Vec3::ZERO,
            dogleg: 1.0,
            style: "Standard".into(),
            arrow_size: 1.0,
            spline: false,
            text: Some(cadcraft_doc::MText {
                insert: Vec3::new(2.0, 0.0, 0.0),
                height: 2.0,
                width: 0.0,
                attach: 1,
                rotation: 0.0,
                style: "Standard".into(),
                contents: "ML".into(),
                line_spacing: 1.0,
                line_spacing_exact: false,
                columns: None,
                background: Some(cadcraft_doc::MTextBackground { mask: 3, color: None, scale: 1.5 }),
            }),
            block: None,
        }),
    )
    .unwrap();
    let ml_no_text = build(&d_ml, &Space::Model, &Options { text: false, ..Default::default() });
    assert!(!ml_no_text.prims.iter().any(|p| p.kind == Kind::Mask), "MLeader background mask must not draw when opts.text is false");

    // Unbreakable word overflowing narrow reference width expands background quad beyond reference width.
    let mut d_ovf = Drawing::new_metric();
    d_ovf
        .add(
            &Space::Model,
            Common::default(),
            EntityKind::MText(cadcraft_doc::MText {
                insert: Vec3::ZERO,
                height: 2.0,
                width: 1.0,
                attach: 1,
                rotation: 0.0,
                style: "Standard".into(),
                contents: "WWWWWW".into(),
                line_spacing: 1.0,
                line_spacing_exact: false,
                columns: None,
                background: Some(cadcraft_doc::MTextBackground { mask: 3, color: None, scale: 1.5 }),
            }),
        )
        .unwrap();
    let ovf_list = build(&d_ovf, &Space::Model, &Options::default());
    let min_x = ovf_list.tris.iter().map(|v| v.x).fold(f64::INFINITY, f64::min);
    let max_x = ovf_list.tris.iter().map(|v| v.x).fold(f64::NEG_INFINITY, f64::max);
    assert!(max_x - min_x > 8.0, "overflowing word background quad width ({}) must cover actual glyph strokes", max_x - min_x);
}

/// The background mask's triangle corners, and whether `p` lies in one of its triangles.
fn mask_tris(list: &DisplayList) -> Vec<cadcraft_geom::Vec2> {
    let p = list.prims.iter().find(|p| p.kind == Kind::Mask).expect("background mask");
    list.tris[p.start as usize..(p.start + p.len) as usize].to_vec()
}

fn masked(tris: &[cadcraft_geom::Vec2], p: cadcraft_geom::Vec2) -> bool {
    tris.chunks(3).any(|t| {
        let side = |a: cadcraft_geom::Vec2, b: cadcraft_geom::Vec2| (b - a).cross(p - a);
        let s = [side(t[0], t[1]), side(t[1], t[2]), side(t[2], t[0])];
        s.iter().all(|v| *v >= 0.0) || s.iter().all(|v| *v <= 0.0)
    })
}

fn masked_mtext(contents: &str, width: f64, rotation: f64, columns: Option<cadcraft_doc::MTextColumns>) -> cadcraft_doc::MText {
    cadcraft_doc::MText {
        insert: Vec3::new(3.0, 4.0, 0.0),
        height: 1.0,
        width,
        attach: 1,
        rotation,
        style: "Standard".into(),
        contents: contents.into(),
        line_spacing: 1.0,
        line_spacing_exact: false,
        columns,
        background: Some(cadcraft_doc::MTextBackground { mask: 3, color: None, scale: 1.5 }),
    }
}

#[test]
fn mtext_background_mask_leaves_the_gutter_between_columns_bare() {
    let columns = cadcraft_doc::MTextColumns { count: 2, gutter: 4.0, height: 6.0, ..Default::default() };
    for rotation in [0.0, 0.6] {
        let t = masked_mtext(&"word ".repeat(12), 10.0, rotation, Some(columns.clone()));
        let mut d = Drawing::new_metric();
        d.add(&Space::Model, Common::default(), EntityKind::MText(t.clone())).unwrap();
        let tris = mask_tris(&build(&d, &Space::Model, &Options::default()));
        let at = t.insert.xy();
        let world = |x: f64, y: f64| at + cadcraft_geom::Vec2::new(x, y).rotate(rotation);
        // Columns 0..10 and 14..24, from the insertion point down to -6.
        assert!(masked(&tris, world(5.0, -3.0)) && masked(&tris, world(19.0, -1.0)), "{rotation}: each column is masked");
        assert!(!masked(&tris, world(12.0, -3.0)), "{rotation}: the gutter is not");
        let l = layout_mtext_entity(&d, &t);
        assert!(l.strokes.iter().flatten().all(|p| masked(&tris, *p)), "{rotation}: every stroke is behind the mask");
    }
}

/// Text too wide for its column is drawn across the gutter: a stroke that starts in one column
/// and ends in the next is behind the mask along its whole length, not only at its two ends.
#[test]
fn mtext_background_mask_holds_a_stroke_that_runs_across_the_gutter() {
    let columns = cadcraft_doc::MTextColumns { count: 2, gutter: 4.0, height: 6.0, ..Default::default() };
    for rotation in [0.0, 0.6] {
        // One underscore forty times its width: a single stroke far longer than the column.
        let t = masked_mtext("{\\W40;_}", 10.0, rotation, Some(columns.clone()));
        let mut d = Drawing::new_metric();
        d.add(&Space::Model, Common::default(), EntityKind::MText(t.clone())).unwrap();
        let tris = mask_tris(&build(&d, &Space::Model, &Options::default()));
        let l = layout_mtext_entity(&d, &t);
        let segments: Vec<[cadcraft_geom::Vec2; 2]> = l.strokes.iter().flat_map(|s| s.windows(2).map(|w| [w[0], w[1]])).collect();
        // Columns 0..10 and 14..24 from the insertion point, before the rotation.
        let across = |p: cadcraft_geom::Vec2| (p - t.insert.xy()).rotate(-rotation).x;
        assert!(segments.iter().any(|[a, b]| across(*a) < 10.0 && across(*b) > 14.0), "{rotation}: a stroke crosses the gutter: {segments:?}");
        for [a, b] in segments {
            for i in 0..=16 {
                let p = a + (b - a) * (f64::from(i) / 16.0);
                assert!(masked(&tris, p), "{rotation}: {p:?} of the stroke {a:?} to {b:?} is not behind the mask");
            }
        }
    }
}

#[test]
fn mtext_background_mask_quads_of_columns_turn_with_the_text() {
    let columns = cadcraft_doc::MTextColumns { count: 2, gutter: 4.0, height: 6.0, ..Default::default() };
    let tris_of = |rotation: f64| {
        let t = masked_mtext(&"word ".repeat(12), 10.0, rotation, Some(columns.clone()));
        let mut d = Drawing::new_metric();
        d.add(&Space::Model, Common::default(), EntityKind::MText(t)).unwrap();
        mask_tris(&build(&d, &Space::Model, &Options::default()))
    };
    let (flat, turned) = (tris_of(0.0), tris_of(0.9));
    assert!(flat.len() >= 12, "one quad per column");
    assert_eq!(flat.len(), turned.len());
    let at = cadcraft_geom::Vec2::new(3.0, 4.0);
    for (a, b) in flat.iter().zip(&turned) {
        let want = at + (*a - at).rotate(0.9);
        assert!((want - *b).len() < 1e-6, "{a:?} turned about the insertion point is {want:?}, not {b:?}");
    }
}

#[test]
fn mtext_background_mask_of_one_column_is_one_quad_as_before() {
    // The quad the mask had before columns got their own: the layout's box, grown by the text
    // drawn past it and by the border offset, turned by the rotation about the insertion point.
    let one_quad = |d: &Drawing, t: &cadcraft_doc::MText| {
        let u = layout_mtext_entity(d, &cadcraft_doc::MText { rotation: 0.0, ..t.clone() });
        let mut bounds = u.bounds;
        u.strokes.iter().flatten().for_each(|q| bounds.add(*q));
        let gap = 0.5 * t.height;
        let (lo, hi) = (bounds.min - cadcraft_geom::Vec2::new(gap, gap), bounds.max + cadcraft_geom::Vec2::new(gap, gap));
        let (at, x) = (t.insert.xy(), cadcraft_geom::Vec2::from_angle(t.rotation));
        let turn = |p: cadcraft_geom::Vec2| at + x * (p.x - at.x) + x.perp() * (p.y - at.y);
        let [p0, p1, p2, p3] = [lo, cadcraft_geom::Vec2::new(hi.x, lo.y), hi, cadcraft_geom::Vec2::new(lo.x, hi.y)].map(turn);
        vec![p0, p1, p2, p0, p2, p3]
    };
    let one_column = cadcraft_doc::MTextColumns { count: 1, gutter: 4.0, height: 3.0, ..Default::default() };
    for t in [
        masked_mtext("Typography, quickly jumping", 0.0, 0.0, None),
        masked_mtext("Typography wraps, quickly jumping\\Pover lazy dogs", 6.0, 0.4, None),
        masked_mtext(&"jumpy word ".repeat(9), 8.0, -0.3, Some(one_column.clone())),
    ] {
        let mut d = Drawing::new_metric();
        d.add(&Space::Model, Common::default(), EntityKind::MText(t.clone())).unwrap();
        assert_eq!(mask_tris(&build(&d, &Space::Model, &Options::default())), one_quad(&d, &t), "{}", t.contents);
    }
}

// ---------- point and primitive budgets (#1922, #1603) ----------

fn circle() -> EntityKind {
    EntityKind::Circle(cadcraft_doc::Circle { center: Vec3::ZERO, radius: 100.0 })
}

/// A block of one circle referenced as 1,000 copies in place: every copy is cheap to the
/// block-expansion budget but costs hundreds of points.
fn arrayed_circles() -> Drawing {
    let mut d = Drawing::new_imperial();
    let mut blk = cadcraft_doc::Block::new("B");
    blk.entities.push(block_entity(1, Common::default(), circle()));
    d.blocks.insert("B".into(), std::sync::Arc::new(blk));
    let EntityKind::Insert(mut ins) = insert_of("B") else { panic!("an insert") };
    ins.cols = 1000;
    d.add(&Space::Model, Common::default(), EntityKind::Insert(ins)).unwrap();
    d
}

fn points(l: &DisplayList) -> usize {
    l.verts.len() + l.tris.len()
}

#[test]
fn block_copies_stop_at_the_point_budget_and_say_so() {
    let d = arrayed_circles();
    let full = build(&d, &Space::Model, &Options::default());
    assert!(!full.truncated && points(&full) > 100_000, "{}", points(&full));
    let l = crate::pipeline::build_space_within(
        &d,
        &Space::Model,
        &Options::default(),
        false,
        10_000,
        crate::MAX_DISPLAY_PRIMS,
        crate::MAX_DASH_ELEMENTS,
    );
    assert!(l.truncated);
    assert!(points(&l) > 0 && points(&l) <= 10_000, "{}", points(&l));
    assert!(l.prims.iter().all(|p| p.start as usize + p.len as usize <= l.verts.len()));
}

#[test]
fn objects_built_on_all_cores_stop_at_the_point_budget_and_say_so() {
    // Enough objects for the parallel build: the parts share one budget and report together.
    let mut d = Drawing::new_imperial();
    for _ in 0..600 {
        d.add(&Space::Model, Common::default(), circle()).unwrap();
    }
    let l = crate::pipeline::build_space_within(
        &d,
        &Space::Model,
        &Options::default(),
        false,
        10_000,
        crate::MAX_DISPLAY_PRIMS,
        crate::MAX_DASH_ELEMENTS,
    );
    assert!(l.truncated);
    assert!(points(&l) > 0 && points(&l) <= 10_000, "{}", points(&l));
}

fn point_at(x: f64) -> EntityKind {
    EntityKind::Point(cadcraft_doc::Point { p: Vec3::new(x, 0.0, 0.0), angle: 0.0 })
}

/// A block of one point referenced as 1,000 copies in place: every copy is one primitive of one
/// point, so the point budget holds far more of them than a 32-bit target's primitive vector
/// (#1603).
fn arrayed_points() -> Drawing {
    let mut d = Drawing::new_imperial();
    let mut blk = cadcraft_doc::Block::new("B");
    blk.entities.push(block_entity(1, Common::default(), point_at(0.0)));
    d.blocks.insert("B".into(), std::sync::Arc::new(blk));
    let EntityKind::Insert(mut ins) = insert_of("B") else { panic!("an insert") };
    ins.cols = 1000;
    d.add(&Space::Model, Common::default(), EntityKind::Insert(ins)).unwrap();
    d
}

#[test]
fn one_point_primitives_stop_at_the_primitive_budget_and_say_so() {
    let d = arrayed_points();
    let full = crate::pipeline::build_space_within(&d, &Space::Model, &Options::default(), false, 10_000, MAX_DISPLAY_PRIMS, MAX_DASH_ELEMENTS);
    assert!(!full.truncated && full.prims.len() >= 1000, "{}", full.prims.len());
    let l = crate::pipeline::build_space_within(&d, &Space::Model, &Options::default(), false, 10_000, 100, MAX_DASH_ELEMENTS);
    assert!(l.truncated);
    assert!(!l.prims.is_empty() && l.prims.len() <= 100, "{}", l.prims.len());
    // And the copies past it are not visited.
    assert!(l.expanded < full.expanded / 2, "{} of {}", l.expanded, full.expanded);
}

#[test]
fn primitives_built_on_all_cores_stop_at_the_primitive_budget_and_say_so() {
    // Enough references of a one-point block for the parallel build: the parts share one
    // primitive count, and stop visiting their blocks once it is spent.
    let mut d = Drawing::new_imperial();
    let mut blk = cadcraft_doc::Block::new("B");
    blk.entities.push(block_entity(1, Common::default(), point_at(0.0)));
    d.blocks.insert("B".into(), std::sync::Arc::new(blk));
    for i in 0..600 {
        let EntityKind::Insert(mut ins) = insert_of("B") else { panic!("an insert") };
        ins.insert = Vec3::new(f64::from(i), 0.0, 0.0);
        d.add(&Space::Model, Common::default(), EntityKind::Insert(ins)).unwrap();
    }
    let full = crate::pipeline::build_space_within(&d, &Space::Model, &Options::default(), false, 10_000, MAX_DISPLAY_PRIMS, MAX_DASH_ELEMENTS);
    assert_eq!(full.prims.len(), 600);
    let l = crate::pipeline::build_space_within(&d, &Space::Model, &Options::default(), false, 10_000, 100, MAX_DASH_ELEMENTS);
    assert!(l.truncated);
    assert!(!l.prims.is_empty() && l.prims.len() <= 100, "{}", l.prims.len());
    assert!(l.expanded < full.expanded / 2, "{} of {}", l.expanded, full.expanded);
    // A limit no one part reaches (parts of 256 objects): only the shared count stops the parts
    // at the limit together. Counted per part, each would build its whole chunk, and the join
    // would keep the first part alone.
    let l = crate::pipeline::build_space_within(&d, &Space::Model, &Options::default(), false, 10_000, 300, MAX_DASH_ELEMENTS);
    assert!(l.truncated);
    assert_eq!(l.prims.len(), 300);
}

/// A polyline of 200 points zigzagging across y = 1 between x = 1.5 and 8.5: a clip whose edge
/// is y = 1 cuts it into about 100 pieces of three points each.
fn zigzag() -> EntityKind {
    let vertices = (0..200).map(|i| PolyVertex::new(Vec2::new(1.5 + 7.0 * f64::from(i) / 199.0, if i % 2 == 0 { 0.0 } else { 2.0 }))).collect();
    EntityKind::LwPolyline(cadcraft_doc::LwPolyline { vertices, closed: false, const_width: 0.0, elevation: 0.0, plinegen: false })
}

#[test]
fn pieces_cut_by_a_clip_stop_at_the_list_limits_and_say_so() {
    // Seen through a viewport whose model window starts at y = 1, the zigzag and then a point
    // inside the window. Each drawing ends with a point the budgets alone would still take after
    // the pieces: a full list stops the build.
    let mut through_viewport = Drawing::new_imperial();
    through_viewport.add(&Space::Model, Common::default(), zigzag()).unwrap();
    through_viewport
        .add(&Space::Model, Common::default(), EntityKind::Point(cadcraft_doc::Point { p: Vec3::new(5.0, 5.0, 0.0), angle: 0.0 }))
        .unwrap();
    let paper = Space::Paper("Layout1".into());
    through_viewport.add(&paper, Common::default(), EntityKind::Viewport(vp(Vec2::new(5.0, 4.0), 4.0, 4.0, Vec2::new(5.0, 5.0), 8.0, 2))).unwrap();
    through_viewport.add(&paper, Common::default(), point_at(5.0)).unwrap();
    // In a block reference clipped (XCLIP) to a rectangle from y = 1 up, without its frame.
    let mut xclipped = Drawing::new_imperial();
    xclipped.header.set_i64("XCLIPFRAME", 0);
    let mut blk = cadcraft_doc::Block::new("Z");
    blk.entities.push(block_entity(1, Common::default(), zigzag()));
    blk.entities.push(block_entity(2, Common::default(), EntityKind::Point(cadcraft_doc::Point { p: Vec3::new(5.0, 5.0, 0.0), angle: 0.0 })));
    xclipped.blocks.insert("Z".into(), std::sync::Arc::new(blk));
    let EntityKind::Insert(mut ins) = insert_of("Z") else { panic!("an insert") };
    ins.clip = Some(cadcraft_doc::ClipBoundary::new(vec![Vec2::new(0.0, 1.0), Vec2::new(10.0, 10.0)]));
    xclipped.add(&Space::Model, Common::default(), EntityKind::Insert(ins)).unwrap();
    xclipped.add(&Space::Model, Common::default(), point_at(5.0)).unwrap();
    for (d, space) in [(&through_viewport, &paper), (&xclipped, &Space::Model)] {
        let build = |max_points, max_prims| {
            crate::pipeline::build_space_within(d, space, &Options::default(), false, max_points, max_prims, MAX_DASH_ELEMENTS)
        };
        // The one polyline the build charges becomes many pieces with more points.
        let full = build(MAX_DISPLAY_POINTS, MAX_DISPLAY_PRIMS);
        assert!(!full.truncated && full.prims.len() > 50 && points(&full) > 250, "{space:?}: {} prims, {} points", full.prims.len(), points(&full));
        let l = build(10_000, 20);
        assert!(l.truncated && !l.prims.is_empty() && l.prims.len() <= 20, "{space:?}: {}", l.prims.len());
        // The pieces stop at the first that doesn't fit: neither point comes after them.
        let l = build(220, MAX_DISPLAY_PRIMS);
        assert!(l.truncated && points(&l) > 0 && points(&l) <= 220, "{space:?}: {}", points(&l));
        assert!(full.prims.iter().any(|p| p.kind == Kind::Point) && l.prims.iter().all(|p| p.kind != Kind::Point), "{space:?}");
        // Pieces that fill the list exactly leave no room for the last point.
        for l in [build(MAX_DISPLAY_POINTS, full.prims.len() - 1), build(points(&full) - 1, MAX_DISPLAY_PRIMS)] {
            assert!(l.truncated && l.prims.len() == full.prims.len() - 1, "{space:?}: {} of {}", l.prims.len(), full.prims.len());
        }
    }
}

/// The zigzag drawn 0.2 wide: one primitive of triangles, seen through a viewport whose model
/// window starts at y = 1, and a point after it on the layout.
fn wide_zigzag_through_viewport() -> Drawing {
    let mut d = Drawing::new_imperial();
    let EntityKind::LwPolyline(mut wide) = zigzag() else { panic!("a polyline") };
    wide.const_width = 0.2;
    d.add(&Space::Model, Common::default(), EntityKind::LwPolyline(wide)).unwrap();
    let paper = Space::Paper("Layout1".into());
    d.add(&paper, Common::default(), EntityKind::Viewport(vp(Vec2::new(5.0, 4.0), 4.0, 4.0, Vec2::new(5.0, 5.0), 8.0, 2))).unwrap();
    d.add(&paper, Common::default(), point_at(5.0)).unwrap();
    d
}

#[test]
fn fills_cut_by_a_clip_stop_at_the_list_limits_and_say_so() {
    // Each triangle the window's edge crosses becomes a fan with more points. With room for part
    // of the clipped fill, the triangles that fit are drawn up to the limit, the rest is not built,
    // and the list says it was left out; the point after the viewport is not drawn either.
    let d = wide_zigzag_through_viewport();
    let paper = Space::Paper("Layout1".into());
    let build =
        |max_points| crate::pipeline::build_space_within(&d, &paper, &Options::default(), false, max_points, MAX_DISPLAY_PRIMS, MAX_DASH_ELEMENTS);
    let full = build(MAX_DISPLAY_POINTS);
    let fills = full.prims.iter().filter(|p| p.kind == Kind::Tris).count();
    // The build charges the fill's points before it is clipped: fewer than the clip makes.
    let charged =
        crate::pipeline::build_space_within(&d, &Space::Model, &Options::default(), false, MAX_DISPLAY_POINTS, MAX_DISPLAY_PRIMS, MAX_DASH_ELEMENTS);
    assert!(
        !full.truncated && fills == 1 && full.tris.len() > charged.tris.len() + 100,
        "{fills} fills, {} of {}",
        full.tris.len(),
        charged.tris.len()
    );
    // Limits the charge passes and the clipped fill does not fit.
    for limit in [points(&full) - (full.tris.len() - charged.tris.len()) / 2, full.verts.len() + charged.tris.len()] {
        let l = build(limit);
        assert!(l.truncated && !l.tris.is_empty() && full.tris.starts_with(&l.tris), "{limit}: {}", l.tris.len());
        // Whole triangles, up to the limit.
        assert!(l.tris.len() % 3 == 0 && points(&l) <= limit && points(&l) + 3 > limit, "{limit}: {}", points(&l));
        assert!(l.prims.iter().all(|p| p.kind != Kind::Point), "{limit}");
    }
    // Clipped into a list of its own (as a preview's clipped copy is, with no build to stop), the
    // cut fill marks that list truncated too.
    let mut list = DisplayList::default();
    let window = crate::viewports::Clip::Rect(Bounds2::new(Vec2::new(1.0, 1.0), Vec2::new(9.0, 9.0)));
    let fits = crate::viewports::append_clipped(&mut list, &charged, &window, crate::viewports::Limits { points: 300, prims: 10 }, None);
    assert!(!fits && list.truncated && list.tris.len() == 300, "{}", list.tris.len());
}

#[test]
fn a_clipped_preview_keeps_what_its_list_left_out() {
    // A point, then a zigzag the point budget leaves out: the list says so, and so does its copy
    // clipped to a viewport's outline (the preview of a command inside a clipped viewport).
    let mut d = Drawing::new_imperial();
    d.add(&Space::Model, Common::default(), point_at(5.0)).unwrap();
    d.add(&Space::Model, Common::default(), zigzag()).unwrap();
    let mut l = crate::pipeline::build_space_within(&d, &Space::Model, &Options::default(), false, 100, MAX_DISPLAY_PRIMS, MAX_DASH_ELEMENTS);
    assert!(l.truncated && l.prims.len() == 1, "{} prims", l.prims.len());
    (l.undashed, l.expanded) = (2, 3);
    let square = [Vec2::new(-100.0, -100.0), Vec2::new(100.0, -100.0), Vec2::new(100.0, 100.0), Vec2::new(-100.0, 100.0)];
    let c = crate::clip_list(&l, &crate::clip::PolyClip::new(&square).unwrap());
    assert_eq!(c.prims.len(), 1);
    assert!(c.truncated);
    assert_eq!((c.undashed, c.expanded), (2, 3));
}

#[test]
fn layout_plot_style_outlines_stop_at_the_list_limits_and_say_so() {
    // A plot style's line ends turn each wide line into a filled outline after the build, outside
    // its budgets (#1603). Drawn on a layout or inside one of its viewports, the outlines stop at
    // the build's point limit: every line is still drawn, those past it as plain lines.
    let round = cadcraft_doc::PlotStyleTable::color_dependent("round.ctb", "", |i| {
        (i == 1).then(|| cadcraft_doc::PlotStyle { lineweight: Some(100), end: cadcraft_doc::EndStyle::Round, ..Default::default() })
    });
    let opts = Options { plot_style_table: Some(std::sync::Arc::new(round)), lineweights: true, ..Default::default() };
    let paper = Space::Paper("Layout1".into());
    for space in [paper.clone(), Space::Model] {
        let mut d = Drawing::new_metric();
        for k in 0..20 {
            let y = 10.0 + 4.0 * f64::from(k);
            let line = EntityKind::Line(cadcraft_doc::Line { a: Vec3::new(10.0, y, 0.0), b: Vec3::new(90.0, y, 0.0) });
            d.add(&space, Common { color: Color::Index(1), ..Default::default() }, line).unwrap();
        }
        if space == Space::Model {
            d.add(&paper, Common::default(), EntityKind::Viewport(vp(Vec2::new(50.0, 50.0), 100.0, 100.0, Vec2::new(50.0, 50.0), 100.0, 2))).unwrap();
        }
        let build = |max_points| crate::pipeline::build_space_within(&d, &paper, &opts, false, max_points, MAX_DISPLAY_PRIMS, MAX_DASH_ELEMENTS);
        let full = build(MAX_DISPLAY_POINTS);
        let outlines = full.prims.iter().filter(|p| p.kind == Kind::Tris).count();
        assert!(!full.truncated && outlines == 20, "{space:?}: {outlines} outlines");
        let limit = points(&full) / 2;
        let l = build(limit);
        let plain = l.prims.iter().filter(|p| p.kind == Kind::Polyline).count();
        assert!(l.truncated && points(&l) <= limit, "{space:?}: {} of {limit}", points(&l));
        assert!(l.prims.len() == full.prims.len() && plain > 0 && plain < 20, "{space:?}: {plain} plain of {}", l.prims.len());
    }
}

#[test]
fn viewport_outlines_stop_at_the_room_the_layout_has_left() {
    // Viewport contents get their plot style outlines before they are clipped into the layout's
    // list, which already holds the objects drawn before the viewport. Outlines made within the
    // build's whole limit could fit the contents' own list but not the layout's: the append then
    // stopped part-way and spent the build, so the last line in the viewport and the layout
    // objects after it were left out, though their plain lines fit. Within the room the layout's
    // list has left, every object is drawn and only outlines are left out.
    let round = cadcraft_doc::PlotStyleTable::color_dependent("round.ctb", "", |i| {
        (i == 1).then(|| cadcraft_doc::PlotStyle { lineweight: Some(100), end: cadcraft_doc::EndStyle::Round, ..Default::default() })
    });
    let opts = Options { plot_style_table: Some(std::sync::Arc::new(round)), lineweights: true, ..Default::default() };
    let paper = Space::Paper("Layout1".into());
    let line = |y: f64| EntityKind::Line(cadcraft_doc::Line { a: Vec3::new(10.0, y, 0.0), b: Vec3::new(90.0, y, 0.0) });
    let plain = || Common { color: Color::Index(2), ..Default::default() };
    let mut d = Drawing::new_metric();
    // Before the viewport: 40 plain lines and 10 solids on the layout.
    for k in 0..40 {
        d.add(&paper, plain(), line(150.0 + f64::from(k))).unwrap();
    }
    for k in 0..10 {
        let x = 120.0 + 5.0 * f64::from(k);
        let corners = [Vec3::new(x, 0.0, 0.0), Vec3::new(x + 4.0, 0.0, 0.0), Vec3::new(x, 4.0, 0.0), Vec3::new(x + 4.0, 4.0, 0.0)];
        d.add(&paper, plain(), EntityKind::Solid(cadcraft_doc::Solid { corners })).unwrap();
    }
    // 20 round-ended lines seen through the viewport, and 5 plain lines on the layout after it.
    for k in 0..20 {
        d.add(&Space::Model, Common { color: Color::Index(1), ..Default::default() }, line(10.0 + 4.0 * f64::from(k))).unwrap();
    }
    d.add(&paper, Common::default(), EntityKind::Viewport(vp(Vec2::new(50.0, 50.0), 100.0, 100.0, Vec2::new(50.0, 50.0), 100.0, 2))).unwrap();
    let after = [200.0, 201.0, 202.0, 203.0, 204.0];
    for y in after {
        d.add(&paper, plain(), line(y)).unwrap();
    }
    let build = |max_points| crate::pipeline::build_space_within(&d, &paper, &opts, false, max_points, MAX_DISPLAY_PRIMS, MAX_DASH_ELEMENTS);
    let plain_lines = |l: &DisplayList| l.prims.iter().filter(|p| p.kind == Kind::Polyline).count();
    let full = build(MAX_DISPLAY_POINTS);
    assert!(!full.truncated && full.prims.iter().filter(|p| p.kind == Kind::Tris).count() == 30);
    // Room for every object but the last outline. The contents' own list (their plain lines'
    // vertices and every outline) fits that limit; after the objects before the viewport it
    // doesn't.
    let tail: usize = full.prims.iter().rev().take(after.len()).map(|p| full.points(p).len()).sum();
    let limit = points(&full) - tail - 1;
    let l = build(limit);
    assert!(l.truncated && points(&l) <= limit, "{} of {limit}", points(&l));
    assert_eq!(l.prims.len(), full.prims.len(), "every object is drawn");
    assert!(plain_lines(&l) > plain_lines(&full), "some lines in the viewport keep their plain line");
}

/// A block reference clipped (XCLIP, frame off) to a large rectangle, of block "Z" holding `kind`.
fn xclipped_ref(d: &mut Drawing, kind: EntityKind, at: Vec3) -> EntityKind {
    if d.block("Z").is_none() {
        let mut blk = cadcraft_doc::Block::new("Z");
        blk.entities.push(block_entity(1, Common::default(), kind));
        d.blocks.insert("Z".into(), std::sync::Arc::new(blk));
    }
    let EntityKind::Insert(mut ins) = insert_of("Z") else { panic!("an insert") };
    ins.insert = at;
    ins.clip = Some(cadcraft_doc::ClipBoundary::new(vec![Vec2::new(-100.0, 1.0), Vec2::new(100.0, 100.0)]));
    EntityKind::Insert(ins)
}

#[test]
fn attributes_cut_by_a_clip_say_what_the_budget_left_out() {
    // The last object of the drawing: a clipped reference whose attribute text runs out of points.
    let mut d = Drawing::new_imperial();
    d.header.set_i64("XCLIPFRAME", 0);
    let kind = xclipped_ref(&mut d, line_common(Common::default()).1, Vec3::ZERO);
    let EntityKind::Insert(mut ins) = kind else { panic!("an insert") };
    let mut a = attrib("TAG");
    a.text.insert = Vec3::new(1.0, 2.0, 0.0);
    a.text.value = "ABCDEFGHIJKLMNOP".into();
    ins.attribs.push(a);
    d.add(&Space::Model, Common::default(), EntityKind::Insert(ins)).unwrap();
    let build = |max_points| {
        crate::pipeline::build_space_within(&d, &Space::Model, &Options::default(), false, max_points, MAX_DISPLAY_PRIMS, MAX_DASH_ELEMENTS)
    };
    let full = build(MAX_DISPLAY_POINTS);
    assert!(!full.truncated && points(&full) > 20, "{}", points(&full));
    let l = build(points(&full) - 1);
    assert!(l.truncated && points(&l) < points(&full), "{} of {}", points(&l), points(&full));
}

#[test]
fn parts_built_on_all_cores_are_joined_within_the_list_limits() {
    // Two clipped zigzags in different parts of the parallel build: each part fits the list's
    // limits and the build's counts, which hold the zigzags and not their pieces; together they
    // don't fit.
    let mut d = Drawing::new_imperial();
    d.header.set_i64("XCLIPFRAME", 0);
    for i in 0..600 {
        let kind = if i == 0 || i == 300 { xclipped_ref(&mut d, zigzag(), Vec3::ZERO) } else { point_at(f64::from(i)) };
        d.add(&Space::Model, Common::default(), kind).unwrap();
    }
    let build = |max_points, max_prims| {
        crate::pipeline::build_space_within(&d, &Space::Model, &Options::default(), false, max_points, max_prims, MAX_DASH_ELEMENTS)
    };
    let full = build(MAX_DISPLAY_POINTS, MAX_DISPLAY_PRIMS);
    assert!(!full.truncated && full.prims.len() > 700 && points(&full) > 1000, "{} prims, {} points", full.prims.len(), points(&full));
    let max = full.prims.len() - 50;
    let l = build(MAX_DISPLAY_POINTS, max);
    assert!(l.truncated && l.prims.len() <= max, "{} of {max}", l.prims.len());
    let max = points(&full) - 50;
    let l = build(max, MAX_DISPLAY_PRIMS);
    assert!(l.truncated && points(&l) <= max, "{} of {max}", points(&l));
    // Exactly as much as the parts hold is joined whole.
    for l in [build(MAX_DISPLAY_POINTS, full.prims.len()), build(points(&full), MAX_DISPLAY_PRIMS)] {
        assert!(!l.truncated && l.prims.len() == full.prims.len(), "{} of {}", l.prims.len(), full.prims.len());
    }
}

// ---------- dash budget (#1069, #1923) ----------

/// A drawing of lines on DASHED (0.5, -0.25), one per entry of `periods` and that many periods
/// long, on rows 1 apart.
fn dashed_lines(periods: &[f64]) -> Drawing {
    let mut d = Drawing::new_imperial();
    d.linetypes.push(cadcraft_doc::Linetype::simple("DASHED", "", &[0.5, -0.25]));
    for (row, n) in periods.iter().enumerate() {
        let y = row as f64;
        let line = EntityKind::Line(cadcraft_doc::Line { a: Vec3::new(0.0, y, 0.0), b: Vec3::new(n * 0.75, y, 0.0) });
        d.add(&Space::Model, Common { linetype: "DASHED".into(), ..Default::default() }, line).unwrap();
    }
    d
}

/// The primitives drawn for each top-level entity, in drawing order.
fn prims_per_entity(l: &DisplayList) -> Vec<usize> {
    let mut out: Vec<(Handle, usize)> = Vec::new();
    for p in &l.prims {
        match out.last_mut() {
            Some((h, n)) if *h == p.handle => *n += 1,
            _ => out.push((p.handle, 1)),
        }
    }
    out.into_iter().map(|(_, n)| n).collect()
}

/// A run whose pattern repeats past [`MAX_RUN_DASH_ELEMENTS`] is drawn continuous, and the list
/// says so: 1,000,001 DASHED periods are (n + 2) × 2 elements, past two million (#1069). A plot
/// keeps the dashes of 50,001 periods and says nothing.
#[test]
fn a_run_past_its_dash_limit_is_drawn_continuous_and_says_so() {
    let l = build_plot(&dashed_lines(&[1_000_001.0]), &Space::Model, &Options::default());
    assert_eq!(l.prims.len(), 1);
    assert!(l.truncated);
    let l = build_plot(&dashed_lines(&[50_001.0]), &Space::Model, &Options::default());
    assert!(l.prims.len() > 50_001 && !l.truncated, "{}", l.prims.len());
    // The band of a wide polyline as well.
    let mut d = dashed_lines(&[]);
    let vertices = vec![PolyVertex::new(Vec2::ZERO), PolyVertex::new(Vec2::new(1_000_001.0 * 0.75, 0.0))];
    let band = cadcraft_doc::LwPolyline { vertices, closed: false, const_width: 0.1, elevation: 0.0, plinegen: false };
    d.add(&Space::Model, Common { linetype: "DASHED".into(), ..Default::default() }, EntityKind::LwPolyline(band)).unwrap();
    assert!(build_plot(&d, &Space::Model, &Options::default()).truncated);
}

/// Past the build's dash budget the rest of the dashed runs are drawn continuous and counted
/// (#1923): 40 lines of 1,000 periods, 2,004 elements each, against a budget of 40,000.
#[test]
fn dashed_runs_past_the_build_dash_budget_are_drawn_continuous_and_counted() {
    let d = dashed_lines(&[1000.0; 40]);
    let full =
        crate::pipeline::build_space_within(&d, &Space::Model, &Options::default(), true, MAX_DISPLAY_POINTS, MAX_DISPLAY_PRIMS, MAX_DASH_ELEMENTS);
    assert!(!full.truncated && full.undashed == 0);
    let each = prims_per_entity(&full);
    assert!(each.len() == 40 && each.iter().all(|n| *n > 1000), "{each:?}");
    let l = crate::pipeline::build_space_within(&d, &Space::Model, &Options::default(), true, MAX_DISPLAY_POINTS, MAX_DISPLAY_PRIMS, 40_000);
    let dashed = 40 - l.undashed;
    assert!(l.truncated && l.undashed > 0 && dashed > 0, "{}", l.undashed);
    assert!(dashed * 2004 <= 40_000, "{dashed} lines dashed");
    // The first lines keep their dashes; from the first that does not fit, each is one stroke.
    let got = prims_per_entity(&l);
    assert_eq!(got[..dashed], each[..dashed]);
    assert!(got[dashed..].iter().all(|n| *n == 1), "{got:?}");
}

/// Parts built on all cores spend one dash budget, and their counts add up.
#[test]
fn dashed_runs_built_on_all_cores_share_the_dash_budget() {
    // 600 lines of 100 periods (204 elements each): enough for the parallel build.
    let d = dashed_lines(&[100.0; 600]);
    let l = crate::pipeline::build_space_within(&d, &Space::Model, &Options::default(), false, MAX_DISPLAY_POINTS, MAX_DISPLAY_PRIMS, 20_000);
    let dashed = 600 - l.undashed;
    assert!(l.truncated && l.undashed > 0 && dashed > 0, "{}", l.undashed);
    assert!(dashed * 204 <= 20_000, "{dashed} lines dashed");
    let each = prims_per_entity(&l);
    assert_eq!(each.iter().filter(|n| **n == 1).count(), l.undashed, "{each:?}");
}

/// Model space seen through a layout viewport reports a run it draws continuous on the layout's
/// list too, and spends the layout's dash budget.
#[test]
fn runs_seen_through_a_viewport_are_counted_and_spend_the_layout_dash_budget() {
    let mut d = dashed_lines(&[]);
    // 3,000,000 periods, past the limit also at the viewport's linetype scale (PSLTSCALE); and
    // 1,000 periods, within it.
    for (y, len) in [(5.0, 2_250_000.0), (6.0, 750.0)] {
        let line = EntityKind::Line(cadcraft_doc::Line { a: Vec3::new(0.0, y, 0.0), b: Vec3::new(len, y, 0.0) });
        d.add(&Space::Model, Common { linetype: "DASHED".into(), ..Default::default() }, line).unwrap();
    }
    let paper = Space::Paper("Layout1".into());
    d.add(&paper, Common::default(), EntityKind::Viewport(vp(Vec2::new(5.0, 4.0), 4.0, 4.0, Vec2::new(5.0, 5.0), 8.0, 2))).unwrap();
    let l = build_plot(&d, &paper, &Options::default());
    assert!(l.prims.iter().any(|p| p.handle == VIEWPORT_CONTENT), "the lines show in the viewport");
    assert!(l.truncated && l.undashed == 1, "{}", l.undashed);
    let l = crate::pipeline::build_space_within(&d, &paper, &Options::default(), true, MAX_DISPLAY_POINTS, MAX_DISPLAY_PRIMS, 100);
    assert_eq!(l.undashed, 2);
}

/// Viewports after a spent layout build draw nothing, and the list says what they leave out: also
/// when the build was spent by a list filled exactly, before anything was left out. A list that
/// left out only dashes still draws them.
#[test]
fn viewports_after_a_spent_layout_build_say_what_they_leave_out() {
    // A point seen through a rectangular viewport and then through a clipped one (which has no
    // border), on a layout with a dashed line and the clip outline first: nothing on the layout
    // after the viewports marks the list.
    let paper = Space::Paper("Layout1".into());
    let layout = |second_on: bool| {
        let mut d = dashed_lines(&[]);
        let point = EntityKind::Point(cadcraft_doc::Point { p: Vec3::new(5.0, 5.0, 0.0), angle: 0.0 });
        d.add(&Space::Model, Common::default(), point).unwrap();
        let line = EntityKind::Line(cadcraft_doc::Line { a: Vec3::new(0.0, 12.0, 0.0), b: Vec3::new(750.0, 12.0, 0.0) });
        d.add(&paper, Common { linetype: "DASHED".into(), ..Default::default() }, line).unwrap();
        let vertices = [(20.0, 0.0), (30.0, 0.0), (30.0, 10.0), (20.0, 10.0)].map(|(x, y)| PolyVertex::new(Vec2::new(x, y))).to_vec();
        let square = cadcraft_doc::LwPolyline { vertices, closed: true, const_width: 0.0, elevation: 0.0, plinegen: false };
        let outline = d.add(&paper, Common::default(), EntityKind::LwPolyline(square)).unwrap();
        d.add(&paper, Common::default(), EntityKind::Viewport(vp(Vec2::new(5.0, 5.0), 10.0, 10.0, Vec2::new(5.0, 5.0), 10.0, 2))).unwrap();
        let mut clipped = vp(Vec2::new(25.0, 5.0), 10.0, 10.0, Vec2::new(5.0, 5.0), 10.0, 3);
        clipped.clip = Some(outline);
        clipped.on = second_on;
        d.add(&paper, Common::default(), EntityKind::Viewport(clipped)).unwrap();
        d
    };
    let build = |d: &Drawing, max_points, max_dashes| {
        crate::pipeline::build_space_within(d, &paper, &Options::default(), false, max_points, MAX_DISPLAY_PRIMS, max_dashes)
    };
    let shown = |l: &DisplayList| l.prims.iter().filter(|p| p.handle == VIEWPORT_CONTENT).count();
    let (both, first) = (layout(true), layout(false));
    let full = build(&both, MAX_DISPLAY_POINTS, MAX_DASH_ELEMENTS);
    assert!(!full.truncated && shown(&full) == 2, "{}", shown(&full));
    // The layout up to the first viewport's point fills the list exactly: whole when the second
    // viewport is off, and its point said to be left out when it is on.
    let exact = points(&build(&first, MAX_DISPLAY_POINTS, MAX_DASH_ELEMENTS));
    let l = build(&first, exact, MAX_DASH_ELEMENTS);
    assert!(!l.truncated && shown(&l) == 1, "{}", shown(&l));
    let l = build(&both, exact, MAX_DASH_ELEMENTS);
    assert!(l.truncated && shown(&l) == 1, "{}", shown(&l));
    let l = build(&both, exact - 1, MAX_DASH_ELEMENTS);
    assert!(l.truncated && shown(&l) == 0, "{}", shown(&l));
    // The dashed line past the dash budget: drawn continuous, and both viewports drawn.
    let l = build(&both, MAX_DISPLAY_POINTS, 100);
    assert!(l.truncated && l.undashed == 1 && shown(&l) == 2, "{} {}", l.undashed, shown(&l));
}

/// A block reference cut by an XCLIP boundary is drawn apart and then joined: a run in it drawn
/// continuous is still counted.
#[test]
fn a_run_past_its_dash_limit_in_a_clipped_block_reference_is_counted() {
    let mut d = dashed_lines(&[]);
    let mut blk = cadcraft_doc::Block::new("B");
    let line = EntityKind::Line(cadcraft_doc::Line { a: Vec3::ZERO, b: Vec3::new(1_000_001.0 * 0.75, 0.0, 0.0) });
    blk.entities.push(block_entity(1, Common { linetype: "DASHED".into(), ..Default::default() }, line));
    d.blocks.insert("B".into(), std::sync::Arc::new(blk));
    let EntityKind::Insert(mut ins) = insert_of("B") else { panic!("an insert") };
    ins.clip = Some(cadcraft_doc::ClipBoundary::new(vec![Vec2::new(-1.0, -1.0), Vec2::new(10.0, 1.0)]));
    d.add(&Space::Model, Common::default(), EntityKind::Insert(ins)).unwrap();
    let l = build_plot(&d, &Space::Model, &Options::default());
    assert!(!l.prims.is_empty() && l.truncated && l.undashed == 1, "{}", l.undashed);
}

/// Text in a linetype is placed only on a run whose dashes were laid out: a line past the build's
/// dash budget is one stroke, without its texts.
#[test]
fn linetype_text_is_left_off_a_run_past_the_dash_budget() {
    use cadcraft_doc::DashElement;
    let mut d = Drawing::new_imperial();
    let text = DashElement { text: Some("GAS".into()), style: Some("Standard".into()), scale: 0.1, ..DashElement::dash(-0.2) };
    let pattern = vec![DashElement::dash(0.5), text, DashElement::dash(-0.25)];
    d.linetypes.push(cadcraft_doc::Linetype { name: "GAS".into(), description: String::new(), pattern });
    // Two lines of 100 periods, 306 elements each: the budget fits the first.
    for y in [0.0, 1.0] {
        let line = EntityKind::Line(cadcraft_doc::Line { a: Vec3::new(0.0, y, 0.0), b: Vec3::new(95.0, y, 0.0) });
        d.add(&Space::Model, Common { linetype: "GAS".into(), ..Default::default() }, line).unwrap();
    }
    let l = crate::pipeline::build_space_within(&d, &Space::Model, &Options::default(), true, MAX_DISPLAY_POINTS, MAX_DISPLAY_PRIMS, 400);
    let each = prims_per_entity(&l);
    assert!(matches!(each.as_slice(), [first, 1] if *first > 101), "{each:?}");
    assert_eq!(l.undashed, 1);
}

// ---------- fills past the even-odd fill cap (#3636) ----------

fn star(n: usize) -> Vec<Vec2> {
    crate::fill::tests::star(n)
}

/// An outline whose fill still passes the fill cap: 512 strips leaning each way, all crossing.
fn past_the_cap() -> Vec<Vec2> {
    crate::fill::tests::lattice(512)
}

/// A solid HATCH bounded by `outline`.
fn solid_hatch(outline: Vec<Vec2>) -> Hatch {
    let vertices = outline.into_iter().map(PolyVertex::new).collect();
    let loops = vec![HatchLoop { vertices, outer: true, boundary_flags: None, sources: Vec::new() }];
    Hatch { solid: true, pattern: "SOLID".into(), loops, ..pattern_hatch("SOLID", 1.0, (0.0, 0.0, 1.0, 1.0)) }
}

fn drawing_of(kind: EntityKind) -> Drawing {
    let mut d = Drawing::new_imperial();
    d.add(&Space::Model, Common::default(), kind).unwrap();
    d
}

fn built(d: &Drawing) -> DisplayList {
    build(d, &Space::Model, &Options::default())
}

fn top(l: &DisplayList) -> f64 {
    l.tris.iter().map(|p| p.y).fold(f64::MIN, f64::max)
}

/// The 251-point star of #3636 is filled whole: up to its top point, with nothing left out. A
/// solid fill whose triangles still pass the fill cap is drawn up to it, and the list says the
/// rest is left out.
#[test]
fn a_solid_fill_past_the_fill_cap_marks_the_list_truncated() {
    let whole = built(&drawing_with(solid_hatch(star(251))));
    let star_top = star(251).iter().map(|p| p.y).fold(f64::MIN, f64::max);
    assert!(!whole.truncated && (top(&whole) - star_top).abs() < 1e-9, "{} points up to y = {}", whole.tris.len(), top(&whole));
    let cut = built(&drawing_with(solid_hatch(past_the_cap())));
    // Its strips cross below y = 512, where the pairing changes; it stops there.
    assert!(cut.truncated && cut.tris.len() > 6_000_000 && top(&cut) < 512.0, "{} points up to y = {}", cut.tris.len(), top(&cut));
}

/// A hatch's background past the fill cap marks the list too; its pattern lines are drawn.
#[test]
fn hatch_backgrounds_past_the_fill_cap_mark_the_list_truncated() {
    let hatch = |outline| Hatch { solid: false, pattern: "ANSI31".into(), scale: 2000.0, background: Some(Color::Index(5)), ..solid_hatch(outline) };
    let whole = built(&drawing_with(hatch(star(251))));
    assert!(!whole.truncated && whole.prims.iter().any(|p| p.kind == Kind::Tris));
    let cut = built(&drawing_with(hatch(past_the_cap())));
    assert!(cut.truncated && cut.prims.iter().any(|p| p.kind == Kind::Polyline));
}

/// A multiline's fill past the fill cap marks the list.
#[test]
fn multiline_fills_past_the_fill_cap_mark_the_list_truncated() {
    let def = cadcraft_doc::MLineStyle { fill: Some(Color::Index(3)), ..Default::default() };
    let mline = |outline: Vec<Vec2>| EntityKind::MLine(cadcraft_doc::MLine::new(&def, &outline, true, cadcraft_doc::MLineJust::Zero, 1.0));
    let whole = built(&drawing_of(mline(star(251))));
    assert!(!whole.truncated && whole.prims.iter().any(|p| p.kind == Kind::Tris));
    assert!(built(&drawing_of(mline(past_the_cap()))).truncated);
}

/// A wipeout's mask past the fill cap marks the list: it hides less than its outline.
#[test]
fn wipeouts_past_the_fill_cap_mark_the_list_truncated() {
    let wipeout = |boundary| EntityKind::Wipeout(cadcraft_doc::Wipeout { boundary });
    assert!(!built(&drawing_of(wipeout(star(251)))).truncated);
    let cut = built(&drawing_of(wipeout(past_the_cap())));
    assert!(cut.truncated && cut.prims.iter().any(|p| p.kind == Kind::Mask));
}

/// A block of one solid square, `(x0, y0, x1, y1)`, drawn through an XCLIP boundary `outline`.
fn clipped_square(outline: Vec<Vec2>, (x0, y0, x1, y1): (f64, f64, f64, f64)) -> Drawing {
    let mut d = Drawing::new_imperial();
    let mut blk = cadcraft_doc::Block::new("B");
    let corners = [(x0, y0), (x1, y0), (x0, y1), (x1, y1)].map(|(x, y)| Vec3::new(x, y, 0.0));
    blk.entities.push(block_entity(1, Common::default(), EntityKind::Solid(cadcraft_doc::Solid { corners })));
    d.blocks.insert("B".into(), std::sync::Arc::new(blk));
    let EntityKind::Insert(mut ins) = insert_of("B") else { panic!("an insert") };
    ins.clip = Some(cadcraft_doc::ClipBoundary::new(outline));
    d.add(&Space::Model, Common::default(), EntityKind::Insert(ins)).unwrap();
    d
}

fn fill_area(l: &DisplayList) -> f64 {
    l.tris.as_chunks::<3>().0.iter().map(|t| cadcraft_geom::shoelace(t).abs()).sum()
}

/// A clip region is cut into triangles to cut fills to it, and those triangles have the fill cap
/// too (#3636). The 251-point star's are whole: a square across its outline near the top is cut
/// to the part inside. Where a region's triangles stop short, a fill the outline crosses is left
/// out rather than drawn past the outline, and the list says so: a square across the outline
/// near the top of the strips, above where their triangles stop, is not drawn.
#[test]
fn fills_cut_to_a_clip_region_past_the_fill_cap_are_left_out_and_mark_the_list() {
    let whole = built(&clipped_square(star(251), (-20.0, 900.0, 20.0, 940.0)));
    assert!(!whole.truncated && fill_area(&whole) > 0.0 && fill_area(&whole) < 1600.0, "{}", fill_area(&whole));
    // Across the left edge of the first strip leaning right, x = y.
    let cut = built(&clipped_square(past_the_cap(), (999.9, 1000.0, 1000.1, 1000.2)));
    assert!(cut.truncated && fill_area(&cut) == 0.0, "{}", fill_area(&cut));
}

// ---------- the exact-selection allowance (image-position lock F3) ----------

/// A synthetic dense outline of `n` points: the clip the exact-selection array tests build once
/// per array cell. Own work, no drawing or AutoCAD data.
fn dense_ring(center: Vec2, radius: f64, n: usize) -> Vec<Vec2> {
    (0..n).map(|i| Vec2::polar(center, radius, std::f64::consts::TAU * i as f64 / n as f64)).collect()
}

/// A locked picture `size` at `at` with its own clip, so a build draws an image primitive whose
/// shown triangles are a real cut, and its pixels need no raster file.
fn locked_picture(handle: u64, at: Vec3, size: Vec2) -> cadcraft_doc::Entity {
    let mut common = Common::default();
    common.set_image_position_locked(true);
    block_entity(
        handle,
        common,
        EntityKind::Image(cadcraft_doc::Image {
            insert: at,
            u: Vec3::new(1.0, 0.0, 0.0),
            v: Vec3::new(0.0, 1.0, 0.0),
            size,
            path: "exact/picture.png".into(),
            ..Default::default()
        }),
    )
}

/// One block with a locked picture and `references` top-level INSERTs of it, every one an array of
/// `cell` x `cell` copies at the origin and clipped to a dense ring far from the picture. A cell
/// that is built emits no point (the clip hides the picture and IMAGEFRAME/XCLIPFRAME are 0), so
/// only the clip construction and the visits can charge the allowance.
fn dense_clipped_array(references: u32, cell: u32) -> Drawing {
    let mut d = Drawing::new_metric();
    d.header.set_i64("IMAGEFRAME", 0);
    d.header.set_i64("XCLIPFRAME", 0);
    let mut blk = cadcraft_doc::Block::new("EXACT_ARRAY");
    blk.entities.push(locked_picture(1, Vec3::new(0.0, 0.0, 0.0), Vec2::new(8.0, 4.0)));
    d.blocks.insert("EXACT_ARRAY".into(), std::sync::Arc::new(blk));
    let clip = cadcraft_doc::ClipBoundary::new(dense_ring(Vec2::new(1000.0, 1000.0), 5.0, 2_000));
    for i in 0..references {
        let EntityKind::Insert(mut ins) = insert_of("EXACT_ARRAY") else { panic!("an insert") };
        ins.insert = Vec3::new(f64::from(i) * 100.0, 0.0, 0.0);
        ins.rows = cell;
        ins.cols = cell;
        ins.clip = Some(clip.clone());
        d.add(&Space::Model, Common::default(), EntityKind::Insert(ins)).unwrap();
    }
    d
}

fn build_within(d: &Drawing, remaining: &mut usize) -> DisplayList {
    build_entities_in_viewport_within(d, d.model.iter().map(|e| &**e), &Options::default(), &[], remaining)
}

#[test]
fn bounded_hatch_distinguishes_refused_rows_from_an_empty_pattern() {
    let family = cadcraft_doc::library::PatternLine { angle: 0.0, origin: (0.0, 0.0), delta: (0.0, 1.0), dashes: Vec::new() };
    let hatch = |height, dashes| Hatch {
        pattern_lines: vec![cadcraft_doc::library::PatternLine { dashes, ..family.clone() }],
        ..pattern_hatch("TEST", 1.0, (0.0, 0.0, 4.0, height))
    };

    let bounded = |h| {
        let mut remaining = EXACT_PROBE_WORK;
        build_within(&drawing_with(h), &mut remaining)
    };
    let drawn = bounded(hatch(4.0, Vec::new()));
    assert!(!drawn.prims.is_empty() && !drawn.truncated);
    let blank = bounded(hatch(30_000.0, vec![-1.0]));
    assert!(blank.prims.is_empty() && !blank.truncated);
    let refused = bounded(hatch(30_000.0, Vec::new()));
    assert!(refused.prims.is_empty() && refused.truncated);
    let mut mixed = hatch(30_000.0, Vec::new());
    mixed.pattern_lines.push(cadcraft_doc::library::PatternLine { delta: (0.0, 10_000.0), ..family });
    let partial = bounded(mixed);
    assert!(!partial.prims.is_empty() && partial.truncated);
}

/// The engine's exact-selection allowance (its `EXACT_PROBE_WORK`): a render test must fund
/// the same figure the selecting probe starts with.
const EXACT_PROBE_WORK: usize = 64 * cadcraft_doc::MAX_ANNO_WORK;

#[test]
fn exact_image_placement_pays_before_mapping_its_clip() {
    let rect = vec![Vec2::ZERO, Vec2::new(2.0, 2.0)];
    let ring = dense_ring(Vec2::new(4.0, 2.0), 1.5, 1_024);
    let mut prior = None;
    for (clip, expected) in [(rect, 4), (ring, 1_024)] {
        let mut d = Drawing::new_metric();
        d.header.set_i64("IMAGEFRAME", 0);
        d.rasters.insert("exact/picture.png", std::sync::Arc::new(cadcraft_doc::Raster::new(2, 2, vec![255; 16]).unwrap()));
        let mut picture = locked_picture(1, Vec3::ZERO, Vec2::new(8.0, 4.0));
        picture.common.set_image_position_locked(false);
        let EntityKind::Image(i) = &mut picture.kind else { panic!("the synthetic picture is an image") };
        i.clipping = true;
        i.clip = clip;
        let mut block = cadcraft_doc::Block::new("EXACT_IMAGE_CLIP");
        block.entities.push(picture);
        block.entities.push(locked_picture(2, Vec3::new(10.0, 0.0, 0.0), Vec2::new(8.0, 4.0)));
        d.blocks.insert("EXACT_IMAGE_CLIP".into(), std::sync::Arc::new(block));
        d.add(&Space::Model, Common::default(), insert_of("EXACT_IMAGE_CLIP")).unwrap();
        let opts = Options { skip_locked_images: true, linetypes: false, ..Default::default() };
        let mapped = || crate::IMAGE_CLIP_POINTS_MAPPED.with(std::cell::Cell::get);
        let build = |left: &mut usize| build_entities_in_viewport_within(&d, d.model.iter().map(|e| &**e), &opts, &[], left);

        let mut remaining = crate::WORK_PER_OBJECT + 2 * crate::WORK_PER_EXPANSION;
        let before = mapped();
        let refused = build(&mut remaining);
        assert!(refused.truncated && refused.images.is_empty());
        assert_eq!(remaining, 0);
        assert_eq!(mapped(), before, "refusing the image placement must precede its clip mapping");

        let mut remaining = EXACT_PROBE_WORK;
        let funded = build(&mut remaining);
        assert!(!funded.truncated && funded.images.len() == 1);
        assert_eq!(mapped() - before, expected, "the funded image maps its actual clip outline");
        let cost = EXACT_PROBE_WORK - remaining;
        if let Some((prior_cost, prior_points)) = prior {
            assert_eq!(cost - prior_cost, expected - prior_points, "the extra clip points use the same balance");
        }
        prior = Some((cost, expected));
    }
}

/// An exhausted small allowance stops a dense array of clipped copies before it can build the
/// rest: the build is truncated, the balance is spent, and it emitted no point. The fixed point
/// and expansion limits do not stop this work (the array emits nothing), so only the exact
/// allowance can.
#[test]
fn a_small_exact_allowance_stops_a_dense_clipped_array_with_no_output() {
    let d = dense_clipped_array(20, 100);
    let mut remaining = 200_000;
    let list = build_within(&d, &mut remaining);
    assert!(list.truncated, "the allowance refused part of the array");
    assert_eq!(remaining, 0, "the build wrote its debit back");
    assert_eq!(points(&list), 0, "a clipped-away picture emits no point");
    assert!(list.expanded < 20 * 10_000, "the array stopped early: {} cells", list.expanded);

    // Several full references share the one balance: the total spent never passes it, and later
    // references meet a spent allowance instead of a fresh one.
    let mut total = 300_000;
    let list = build_within(&d, &mut total);
    assert_eq!(total, 0);
    assert!(list.truncated);
    assert_eq!(points(&list), 0);
    assert!(list.expanded <= 300_000 / crate::WORK_PER_EXPANSION, "the cells that ran are bounded by the starting balance: {}", list.expanded);
}

/// The funded control spends part of a larger allowance and runs the precharged operations: the
/// cells are visited, one region per cell is built, and the balance comes back smaller without
/// being spent.
#[test]
fn a_funded_exact_build_pays_part_of_its_allowance() {
    let d = dense_clipped_array(1, 5);
    let mut remaining = 20_000_000;
    let list = build_within(&d, &mut remaining);
    assert!(!list.truncated, "the allowance funded the small array");
    assert_eq!(list.expanded, 25 * 2, "every array cell and its picture was visited and charged");
    assert!(remaining < 20_000_000, "the build paid for its regions and visits");
    assert!(remaining > 0, "the build did not spend the whole allowance");
    assert_eq!(points(&list), 0, "the clip hides every picture");

    // Separate calls get the same balance, as they do for separate references in a probe.
    let cost = 20_000_000 - remaining;
    let mut shared = cost + cost / 2;
    let first = build_within(&d, &mut shared);
    assert!(!first.truncated && first.expanded == list.expanded);
    assert_eq!(shared, cost / 2, "the next reference gets only the unspent balance");
    let second = build_within(&d, &mut shared);
    assert!(second.truncated && second.expanded < first.expanded);
    assert_eq!(shared, 0);
    let third = build_within(&d, &mut shared);
    assert!(third.truncated && third.expanded == 0, "the third reference visits no copy");
}

/// A clipped copy whose cut the allowance refuses appends nothing and marks the list truncated:
/// no point of the source is ever written without its clip. With enough allowance the same source
/// is cut, and the line outside the region is left out; a huge allowance gives the same visible
/// answer, so the refusal cannot have fallen back to the unclipped copy.
#[test]
fn a_refused_clip_never_appends_the_unclipped_copy() {
    let mut d = Drawing::new_metric();
    d.header.set_i64("XCLIPFRAME", 0);
    let mut blk = cadcraft_doc::Block::new("EXACT_LINE");
    let mut pts = Vec::new();
    for i in 0..200 {
        pts.push(PolyVertex::new(Vec2::new(100.0 + f64::from(i) * 0.1, 100.0)));
    }
    blk.entities.push(block_entity(
        1,
        Common::default(),
        EntityKind::LwPolyline(cadcraft_doc::LwPolyline { vertices: pts, closed: false, const_width: 0.0, elevation: 0.0, plinegen: false }),
    ));
    let block = std::sync::Arc::new(blk);
    d.blocks.insert("EXACT_LINE".into(), std::sync::Arc::clone(&block));
    let EntityKind::Insert(mut ins) = insert_of("EXACT_LINE") else { panic!("an insert") };
    ins.clip = Some(cadcraft_doc::ClipBoundary::new(vec![Vec2::new(0.0, 0.0), Vec2::new(10.0, 10.0)]));
    let unclipped = cadcraft_doc::Insert { clip: None, ..ins.clone() };
    d.add(&Space::Model, Common::default(), EntityKind::Insert(ins)).unwrap();

    let inside = Bounds2::new(Vec2::new(0.0, 0.0), Vec2::new(10.0, 10.0));
    for allowance in [400usize, 700, 1_000, 2_000, 8_000, EXACT_PROBE_WORK] {
        let mut remaining = allowance;
        let list = build_within(&d, &mut remaining);
        for q in list.verts.iter().chain(list.tris.iter()) {
            assert!(inside.contains(*q), "allowance {allowance} appended an unclipped point {q:?}");
        }
        if allowance >= 8_000 {
            assert!(!list.truncated, "allowance {allowance} funds the whole copy");
        }
    }
    // The source is real: unclipped, the same reference draws its line.
    let mut open = Drawing::new_metric();
    open.blocks.insert("EXACT_LINE".into(), block);
    open.add(&Space::Model, Common::default(), EntityKind::Insert(unclipped)).unwrap();
    let ordinary = build_entities_in_viewport(&open, open.model.iter().map(|e| &**e), &Options::default(), &[]);
    assert!(points(&ordinary) >= 200, "the unclipped control draws the line");
}

/// A block reference with nested and inverted clips, visible text and a locked clipped picture:
/// with enough allowance the bounded entry point returns exactly the ordinary display list.
#[test]
fn the_bounded_and_ordinary_renderers_agree_with_enough_allowance() {
    let mut d = Drawing::new_metric();
    d.header.set_i64("IMAGEFRAME", 1);
    d.rasters.insert("exact/picture.png", std::sync::Arc::new(cadcraft_doc::Raster::new(2, 2, vec![255; 16]).unwrap()));
    let mut inner = cadcraft_doc::Block::new("EXACT_INNER");
    inner.entities.push(block_entity(10, Common::default(), EntityKind::Line(cadcraft_doc::Line { a: Vec3::ZERO, b: Vec3::new(4.0, 4.0, 0.0) })));
    inner.entities.push(block_entity(
        11,
        Common::default(),
        EntityKind::Text(cadcraft_doc::Text {
            insert: Vec3::new(1.0, 5.0, 0.0),
            align_pt: None,
            height: 1.0,
            value: "NEST".into(),
            rotation: 0.0,
            width_factor: 1.0,
            oblique: 0.0,
            style: "Standard".into(),
            halign: cadcraft_doc::HAlign::Left,
            valign: cadcraft_doc::VAlign::Baseline,
            backwards: false,
            upside_down: false,
        }),
    ));
    d.blocks.insert("EXACT_INNER".into(), std::sync::Arc::new(inner));
    let mut outer = cadcraft_doc::Block::new("EXACT_OUTER");
    outer.entities.push(block_entity(
        20,
        Common::default(),
        EntityKind::Line(cadcraft_doc::Line { a: Vec3::new(-5.0, 2.0, 0.0), b: Vec3::new(15.0, 2.0, 0.0) }),
    ));
    outer.entities.push(block_entity(
        21,
        Common::default(),
        EntityKind::MText(cadcraft_doc::MText {
            contents: "VISIBLE".into(),
            insert: Vec3::new(2.0, 7.0, 0.0),
            height: 1.0,
            width: 0.0,
            attach: 1,
            rotation: 0.0,
            style: "Standard".into(),
            line_spacing: 1.0,
            line_spacing_exact: false,
            columns: None,
            background: None,
        }),
    ));
    outer.entities.push(locked_picture(22, Vec3::new(3.0, 1.0, 0.0), Vec2::new(4.0, 2.0)));
    let EntityKind::Insert(mut nested) = insert_of("EXACT_INNER") else { panic!("an insert") };
    nested.clip =
        Some(cadcraft_doc::ClipBoundary { inverted: true, ..cadcraft_doc::ClipBoundary::new(vec![Vec2::new(0.0, 4.0), Vec2::new(6.0, 8.0)]) });
    outer.entities.push(block_entity(23, Common::default(), EntityKind::Insert(nested)));
    d.blocks.insert("EXACT_OUTER".into(), std::sync::Arc::new(outer));
    let EntityKind::Insert(mut ins) = insert_of("EXACT_OUTER") else { panic!("an insert") };
    ins.clip = Some(cadcraft_doc::ClipBoundary::new(vec![Vec2::new(-2.0, -2.0), Vec2::new(12.0, 10.0)]));
    d.add(&Space::Model, Common::default(), EntityKind::Insert(ins)).unwrap();

    let ordinary = build_entities_in_viewport(&d, d.model.iter().map(|e| &**e), &Options::default(), &[]);
    let mut remaining = EXACT_PROBE_WORK;
    let bounded = build_entities_in_viewport_within(&d, d.model.iter().map(|e| &**e), &Options::default(), &[], &mut remaining);
    assert!(!bounded.truncated, "the whole exact allowance funds this build");
    assert!(remaining < EXACT_PROBE_WORK && remaining > 0, "the funded build pays part of it");
    assert_eq!(bounded.truncated, ordinary.truncated);
    assert_eq!(bounded.may_use_fonts, ordinary.may_use_fonts);
    assert_eq!(bounded.expanded, ordinary.expanded);
    assert_eq!(bounded.prims, ordinary.prims);
    assert_eq!(bounded.verts, ordinary.verts);
    assert_eq!(bounded.tris, ordinary.tris);
    assert_eq!(bounded.images, ordinary.images);
    assert_eq!(bounded.texts, ordinary.texts);
    assert_eq!(bounded.bounds, ordinary.bounds);
    assert!(!ordinary.prims.is_empty() && !ordinary.images.is_empty(), "the fixture draws content and a picture");
}

// ---------- F3.a/F3.b: drawing-owned payloads charged before their copies ----------

/// The exact-build starts F3 charges, read as deltas around one build: the carried-attribute map,
/// a constant value's copy, a dimension layout, a tolerance layout, a table-style clone and a
/// DIMTFILL stored-text measurement. Test-only witnesses of work that must not start when its
/// charge is refused.
fn exact_starts() -> (usize, usize, usize, usize, usize, usize) {
    (
        crate::blocks::CONSTANT_TAG_MAPS.with(std::cell::Cell::get),
        crate::blocks::CONSTANT_VALUES.with(std::cell::Cell::get),
        crate::dim_draw::DIMENSION_LAYOUTS.with(std::cell::Cell::get),
        crate::tolerance::TOLERANCE_LAYOUTS.with(std::cell::Cell::get),
        crate::table::TABLE_STYLE_CLONES.with(std::cell::Cell::get),
        crate::draw::BLOCK_TEXT_BOXES.with(std::cell::Cell::get),
    )
}

fn exact_options() -> Options {
    Options { skip_locked_images: true, ..Default::default() }
}

/// Build the model space through the bounded entry point with `allowance` units.
fn build_exact(d: &Drawing, allowance: usize) -> (DisplayList, usize) {
    let mut remaining = allowance;
    let list = build_entities_in_viewport_within(d, d.model.iter().map(|e| &**e), &exact_options(), &[], &mut remaining);
    (list, remaining)
}

/// A block "EXACT_ATTDEF" with a visible constant attribute definition first (value `value`,
/// properties `def`, optional multiline text) and a locked picture second, referenced once. The
/// reference carries an attribute of `carried`'s tag, if any.
fn constant_definition_drawing(value: &str, def: Common, multiline: Option<cadcraft_doc::MultilineAttrib>, carried: Option<&str>) -> Drawing {
    let mut d = Drawing::new_metric();
    d.header.set_i64("ATTMODE", 1);
    let mut a = attrib("C");
    a.constant = true;
    a.text.value = value.into();
    a.multiline = multiline;
    let mut blk = cadcraft_doc::Block::new("EXACT_ATTDEF");
    blk.entities.push(block_entity(1, def, EntityKind::AttDef(a)));
    blk.entities.push(locked_picture(2, Vec3::new(4.0, 0.0, 0.0), Vec2::new(2.0, 1.0)));
    d.blocks.insert("EXACT_ATTDEF".into(), std::sync::Arc::new(blk));
    let EntityKind::Insert(mut ins) = insert_of("EXACT_ATTDEF") else { panic!("an insert") };
    if let Some(tag) = carried {
        ins.attribs.push(attrib(tag));
    }
    d.add(&Space::Model, Common::default(), EntityKind::Insert(ins)).unwrap();
    d
}

fn multiline_value(contents: String, read_as: &str) -> cadcraft_doc::MultilineAttrib {
    cadcraft_doc::MultilineAttrib {
        mtext: cadcraft_doc::MText {
            insert: Vec3::ZERO,
            height: 1.0,
            width: 0.0,
            attach: 1,
            rotation: 0.0,
            style: "Standard".into(),
            contents,
            line_spacing: 1.0,
            line_spacing_exact: false,
            columns: None,
            background: None,
        },
        read_as: read_as.into(),
    }
}

/// One reference carrying another attribute. The visits cost 64 each (top-level object, block
/// cell, definition visit); the tag lookup costs its length; the carried map costs one node per
/// attribute plus its tag.
#[test]
fn a_refused_constant_value_starts_neither_the_tag_map_nor_its_copy() {
    let d = constant_definition_drawing("VALUE", Common::default(), None, Some("OTHER"));
    let visit = 3 * crate::WORK_PER_OBJECT;
    let lookup = "C".len();
    let map = 32 + "OTHER".len();

    // The tag lookup is refused: neither the map nor the value copy starts.
    let before = exact_starts();
    let (refused, left) = build_exact(&d, visit);
    assert!(refused.truncated && left == 0 && points(&refused) == 0, "the visits spend the allowance");
    assert_eq!(exact_starts(), before, "a refused lookup precedes the carried map and the value copy");

    // Enough for the lookup, not for the map: the map build is refused before it starts.
    let (refused, left) = build_exact(&d, visit + lookup);
    assert!(refused.truncated && left == 0);
    assert_eq!(exact_starts(), before, "a refused map charge precedes the map build");

    // Enough for the lookup and the map, not for the value: the map is built, the copy is not.
    let (refused, _) = build_exact(&d, visit + lookup + map);
    assert!(refused.truncated && points(&refused) == 0);
    let after_map = exact_starts();
    assert_eq!(after_map.0, before.0 + 1, "the funded map charge builds the map once");
    assert_eq!(after_map.1, before.1, "the refused value charge precedes its copy");

    // A funded build copies the value once, after building the map once.
    let (funded, left) = build_exact(&d, EXACT_PROBE_WORK);
    assert!(!funded.truncated && left > 0 && points(&funded) > 0, "the constant value draws");
    let after = exact_starts();
    assert_eq!(after.0, after_map.0 + 1, "the map is built once per reference");
    assert_eq!(after.1, before.1 + 1, "the funded value is copied once");
}

/// A reference that carries the definition's own tag draws that attribute instead: the map is
/// still built to learn the tag is carried, and the constant value is never copied.
#[test]
fn a_reference_attribute_suppresses_the_constant_value() {
    let carried = constant_definition_drawing("VALUE", Common::default(), None, Some("c"));
    let before = exact_starts();
    let (list, left) = build_exact(&carried, EXACT_PROBE_WORK);
    assert!(!list.truncated && left > 0);
    assert!(points(&list) > 0, "the reference's own attribute draws");
    let after = exact_starts();
    assert_eq!(after.0, before.0 + 1, "the tag is looked up in the built map");
    assert_eq!(after.1, before.1, "the constant definition's value is suppressed, not copied");

    // The funded control: without the carried tag, the same definition's value draws.
    let plain = constant_definition_drawing("VALUE", Common::default(), None, None);
    let (list, _) = build_exact(&plain, EXACT_PROBE_WORK);
    assert!(points(&list) > 0);
    assert_eq!(exact_starts().1, after.1 + 1, "the uncarried value is copied and drawn");
}

/// The same entity with a small and a large drawing-owned common payload: the large one pays
/// more before its copy, and a balance that funds the small one refuses the large one before it
/// starts the copy. Multiline values are charged the same way.
#[test]
fn a_constant_value_pays_its_common_and_multiline_payload_before_copying() {
    let plain = constant_definition_drawing("VALUE", Common::default(), None, None);
    let heavy = Common { plot_style: "P".repeat(4096), ..Default::default() };
    let heavy_common = constant_definition_drawing("VALUE", heavy, None, None);
    let (plain_list, plain_left) = build_exact(&plain, EXACT_PROBE_WORK);
    let (heavy_list, heavy_left) = build_exact(&heavy_common, EXACT_PROBE_WORK);
    assert!(!plain_list.truncated && !heavy_list.truncated, "the whole allowance funds both");
    let (plain_cost, heavy_cost) = (EXACT_PROBE_WORK - plain_left, EXACT_PROBE_WORK - heavy_left);
    // The default plot style is 7 bytes; the charged common payload is the whole clone either way.
    assert!(heavy_cost >= plain_cost + 4089, "the common copy is charged: {heavy_cost} vs {plain_cost}");
    assert_eq!(points(&plain_list), points(&heavy_list), "the properties do not change the drawing");

    // A balance that funds the plain definition refuses the heavy one before its copy starts.
    let before = exact_starts();
    let (refused, _) = build_exact(&heavy_common, plain_cost);
    assert!(refused.truncated && points(&refused) == 0, "the larger common payload is refused");
    assert_eq!(exact_starts().1, before.1, "the refused common payload is never copied");
    let (funded, _) = build_exact(&plain, plain_cost);
    assert!(!funded.truncated && points(&funded) > 0, "the same balance funds the plain copy");

    // A multiline value's stored contents are charged before the multiline text is copied.
    let multiline = constant_definition_drawing("VALUE", Common::default(), Some(multiline_value("M".repeat(4096), "VALUE")), None);
    let (multi_list, multi_left) = build_exact(&multiline, EXACT_PROBE_WORK);
    let multi_cost = EXACT_PROBE_WORK - multi_left;
    assert!(!multi_list.truncated && points(&multi_list) > 0, "the multiline value draws");
    assert!(multi_cost >= plain_cost + 4096, "the multiline payload is charged: {multi_cost} vs {plain_cost}");
    let before = exact_starts();
    let (refused, _) = build_exact(&multiline, plain_cost);
    assert!(refused.truncated && points(&refused) == 0, "the multiline payload is refused at the plain balance");
    assert_eq!(exact_starts().1, before.1, "the refused multiline value is never copied");
}

/// An attribute matching an ATTDEF pays for the definition's whole Common payload (including
/// its XData) before `attribute_common` clones it; a balance that funds the plain definition
/// refuses the heavy one before any attribute is drawn.
#[test]
fn a_matched_attribute_definition_pays_its_common_payload_before_copying() {
    fn drawing(xdata: &str) -> Drawing {
        let mut d = Drawing::new_metric();
        d.header.set_i64("ATTMODE", 1);
        let mut blk = cadcraft_doc::Block::new("ATTR_DEF");
        let def = Common { xdata: vec![cadcraft_doc::RawTag { code: 1000, value: xdata.to_string() }], ..Default::default() };
        blk.entities.push(block_entity(1, def, EntityKind::AttDef(attrib("TAG"))));
        d.blocks.insert("ATTR_DEF".into(), std::sync::Arc::new(blk));
        let EntityKind::Insert(mut ins) = insert_of("ATTR_DEF") else { panic!("an insert") };
        ins.attribs.push(attrib("TAG"));
        d.add(&Space::Model, Common::default(), EntityKind::Insert(ins)).unwrap();
        d
    }
    let plain = drawing("small");
    let heavy = drawing(&"X".repeat(4096));
    let (plain_list, plain_left) = build_exact(&plain, EXACT_PROBE_WORK);
    let (heavy_list, heavy_left) = build_exact(&heavy, EXACT_PROBE_WORK);
    assert!(!plain_list.truncated && !heavy_list.truncated);
    assert!(!plain_list.prims.is_empty() && !heavy_list.prims.is_empty(), "the attributed value draws under both definitions");
    let (plain_cost, heavy_cost) = (EXACT_PROBE_WORK - plain_left, EXACT_PROBE_WORK - heavy_left);
    assert!(heavy_cost >= plain_cost + 4080, "the matched definition's common payload is charged: {heavy_cost} vs {plain_cost}");
    let (refused, _) = build_exact(&heavy, plain_cost);
    assert!(refused.truncated && refused.prims.is_empty(), "the heavy definition is refused before the attribute copy");
    let (funded, _) = build_exact(&plain, plain_cost);
    assert!(!funded.truncated && !funded.prims.is_empty(), "the same balance funds the plain attribute copy");
}

/// One aligned dimension naming `style`, with `payload` bytes in a dimension-style field neither
/// the geometry nor the generated label uses.
fn dimension_with_payload(payload: usize) -> Drawing {
    let mut d = Drawing::new_metric();
    d.dim_styles.push(cadcraft_doc::DimStyle {
        name: "SAMPLE_BIG".into(),
        arrow_block1: "X".repeat(payload),
        text_height: 1.0,
        ..Default::default()
    });
    let dm = cadcraft_doc::Dimension {
        kind: cadcraft_doc::DimKind::Aligned,
        defpt: Vec3::new(8.0, 6.0, 0.0),
        text_mid: Vec3::new(4.0, 6.0, 0.0),
        p13: Vec3::ZERO,
        p14: Vec3::new(8.0, 0.0, 0.0),
        p15: Vec3::ZERO,
        p16: Vec3::ZERO,
        text: "LABEL".into(),
        style: "SAMPLE_BIG".into(),
        measurement: 8.0,
        text_rotation: 0.0,
        user_text_pos: false,
        block: None,
        insertion_point: Vec3::ZERO,
        overrides: serde_json::Map::new(),
        assoc: Vec::new(),
        marks: Default::default(),
    };
    d.add(&Space::Model, Common::default(), EntityKind::Dimension(dm)).unwrap();
    d
}

#[test]
fn a_stored_dimension_pays_for_the_whole_block_graph_before_layout() {
    let drawing = |links: u64| {
        let mut d = dimension_with_payload(0);
        let handle = d.model.iter().next().unwrap().handle;
        let mut dim = (*d.remove_entity(handle).unwrap()).clone();
        let EntityKind::Dimension(dm) = &mut dim.kind else { panic!("fixture must be a dimension") };
        dm.block = Some("*D0".into());
        let outer = "DIM_LOOP";
        let mut carrier = cadcraft_doc::Block::new(outer);
        carrier.entities.push(dim);
        d.blocks.insert(outer.into(), std::sync::Arc::new(carrier));
        for n in 0..links {
            let name = format!("*D{n}");
            let next = if n + 1 == links { outer.into() } else { format!("*D{}", n + 1) };
            let mut b = cadcraft_doc::Block::new(&name);
            b.entities.push(block_entity(n + 1000, Common::default(), insert_of(&next)));
            d.blocks.insert(name, std::sync::Arc::new(b));
        }
        d.add(&Space::Model, Common::default(), insert_of(outer)).unwrap();
        d
    };
    let short = drawing(1);
    let (nearby, left) = build_exact(&short, EXACT_PROBE_WORK);
    assert!(!nearby.truncated && !nearby.prims.is_empty());
    let allowance = EXACT_PROBE_WORK - left;

    let mut long = drawing(24);
    // Unreferenced definitions cost work only when the search visits the whole graph.
    for n in 0..=allowance {
        let name = format!("UNREFERENCED{n}");
        let block = cadcraft_doc::Block::new(&name);
        long.blocks.insert(name, std::sync::Arc::new(block));
    }
    let layouts = exact_starts().2;
    let estimates = crate::loops::estimate_count();
    let (refused, _) = build_exact(&long, allowance);
    assert_eq!(crate::loops::estimate_count(), estimates + 1);
    assert!(refused.truncated && refused.prims.is_empty(), "the nearby budget cannot pay for the whole graph");
    assert_eq!(exact_starts().2, layouts, "an unsettled lookup does not enter the generated dimension path");

    let (funded, _) = build_exact(&long, EXACT_PROBE_WORK);
    assert!(!funded.truncated);
    assert_eq!(funded.verts, nearby.verts, "both confirmed loops draw the dimension from its definition points");
}

/// The same dimension with a small and a large drawing-owned style: the large one pays more
/// before the style is cloned, and a balance that funds the small one refuses it before
/// `dimension_in` starts the clone, the override resolution or the generated label's shaping.
#[test]
fn an_exact_dimension_pays_its_drawing_owned_style_before_layout() {
    let short = dimension_with_payload(16);
    let long = dimension_with_payload(4096);
    let (short_list, short_left) = build_exact(&short, EXACT_PROBE_WORK);
    let (long_list, long_left) = build_exact(&long, EXACT_PROBE_WORK);
    assert!(!short_list.truncated && !long_list.truncated);
    let (short_cost, long_cost) = (EXACT_PROBE_WORK - short_left, EXACT_PROBE_WORK - long_left);
    assert!(long_cost >= short_cost + 4080, "the style clone is charged: {long_cost} vs {short_cost}");
    assert_eq!(short_list.prims, long_list.prims, "the unused style field does not change the drawing");

    let before = exact_starts();
    let (refused, _) = build_exact(&long, short_cost);
    assert!(refused.truncated && points(&refused) == 0, "the larger style is refused");
    assert_eq!(exact_starts(), before, "a refused style charge precedes the dimension layout");
    let (funded, _) = build_exact(&short, short_cost);
    assert!(!funded.truncated && points(&funded) > 0, "the same balance funds the small style");
    assert_eq!(exact_starts().2, before.2 + 1, "the funded dimension lays its generated geometry out once");
}

/// One feature control frame naming `style`, with `payload` bytes in a dimension-style field the
/// frame's layout copies (through the style clone) but its geometry never reads.
fn tolerance_with_payload(payload: usize) -> Drawing {
    let mut d = Drawing::new_metric();
    d.dim_styles.push(cadcraft_doc::DimStyle {
        name: "SAMPLE_TOL".into(),
        arrow_block1: "X".repeat(payload),
        text_height: 1.0,
        ..Default::default()
    });
    d.add(
        &Space::Model,
        Common::default(),
        EntityKind::Tolerance(cadcraft_doc::Tolerance {
            insert: Vec3::ZERO,
            dir: Vec3::new(1.0, 0.0, 0.0),
            style: "SAMPLE_TOL".into(),
            text: "E".into(),
        }),
    )
    .unwrap();
    d
}

/// The frame's style and text accounting is the content scan's, applied before the renderer's
/// layout: the large payload pays more, and a small balance refuses it before `layout_for`.
#[test]
fn an_exact_frame_pays_its_drawing_owned_style_before_layout() {
    let short = tolerance_with_payload(16);
    let long = tolerance_with_payload(4096);
    let (short_list, short_left) = build_exact(&short, EXACT_PROBE_WORK);
    let (long_list, long_left) = build_exact(&long, EXACT_PROBE_WORK);
    assert!(!short_list.truncated && !long_list.truncated);
    let (short_cost, long_cost) = (EXACT_PROBE_WORK - short_left, EXACT_PROBE_WORK - long_left);
    assert!(long_cost >= short_cost + 4080, "the copied style payload is charged: {long_cost} vs {short_cost}");
    assert_eq!(short_list.prims, long_list.prims, "the unused style field does not change the drawing");

    let before = exact_starts();
    let (refused, _) = build_exact(&long, short_cost);
    assert!(refused.truncated && points(&refused) == 0);
    assert_eq!(exact_starts(), before, "a refused style charge precedes the frame layout");
    let (funded, _) = build_exact(&short, short_cost);
    assert!(!funded.truncated && points(&funded) > 0);
    assert_eq!(exact_starts().3, before.3 + 1, "the funded frame lays its runs out once");
}

#[test]
fn exact_dimension_styles_after_a_large_name_still_pay_before_layout() {
    for (mut short, mut long) in
        [(dimension_with_payload(16), dimension_with_payload(32_768)), (tolerance_with_payload(16), tolerance_with_payload(32_768))]
    {
        // The first name alone exceeds the text scan's limit. The exact renderer has its own
        // shared allowance and must still find and pay for the style that follows this name.
        let unrelated = cadcraft_doc::DimStyle { name: "X".repeat(cadcraft_doc::MAX_ANNO_WORK / 2), ..Default::default() };
        short.dim_styles.insert(0, unrelated.clone());
        long.dim_styles.insert(0, unrelated);
        let (funded, left) = build_exact(&short, EXACT_PROBE_WORK);
        assert!(!funded.truncated && points(&funded) > 0);
        let before = exact_starts();
        let (refused, _) = build_exact(&long, EXACT_PROBE_WORK - left);
        assert!(refused.truncated && points(&refused) == 0);
        assert_eq!(exact_starts(), before, "a large preceding name must not hide an unpaid style");
    }
}

/// An empty table naming `style`, whose single unused cell style carries a `payload`-byte text
/// style name: the layout copies the whole style before it returns without drawing anything.
fn empty_table_with_payload(payload: usize) -> Drawing {
    let mut d = Drawing::new_metric();
    d.table_styles.push(cadcraft_doc::TableStyle {
        name: "SAMPLE_TABLE_BIG".into(),
        text_height: 1.0,
        cell_styles: vec![cadcraft_doc::CellStyle { name: "UNUSED".into(), text_style: "T".repeat(payload), ..Default::default() }],
        ..Default::default()
    });
    d.add(&Space::Model, Common::default(), EntityKind::Table(cadcraft_doc::Table { style: "SAMPLE_TABLE_BIG".into(), ..Default::default() }))
        .unwrap();
    d
}

#[test]
fn an_exact_table_rejects_an_incomplete_payload_measurement() {
    let mut d = Drawing::new_metric();
    let t = cadcraft_doc::Table {
        col_widths: vec![5.0],
        row_heights: vec![5.0],
        cells: vec![vec![cadcraft_doc::TableCell { style: "X".repeat(cadcraft_doc::MAX_ANNO_WORK), ..Default::default() }]],
        ..Default::default()
    };
    d.add(&Space::Model, Common::default(), EntityKind::Table(t)).unwrap();
    let before = exact_starts();
    let (refused, _) = build_exact(&d, EXACT_PROBE_WORK);
    assert!(refused.truncated && points(&refused) == 0);
    assert_eq!(exact_starts(), before, "a partial estimate cannot authorize any of the table copies");
}

/// The table preflight charges the unused cell styles and the drawing-owned table style before
/// `table_geometry` clones them: an empty table can copy a large style and draw nothing, so a
/// small balance must refuse it before the clone.
#[test]
fn an_exact_empty_table_pays_its_unused_style_before_the_clone() {
    let short = empty_table_with_payload(16);
    let long = empty_table_with_payload(4096);
    let (short_list, short_left) = build_exact(&short, EXACT_PROBE_WORK);
    let (long_list, long_left) = build_exact(&long, EXACT_PROBE_WORK);
    assert!(!short_list.truncated && !long_list.truncated);
    assert_eq!(points(&short_list), 0, "an empty table draws no point");
    assert_eq!(points(&long_list), 0);
    let (short_cost, long_cost) = (EXACT_PROBE_WORK - short_left, EXACT_PROBE_WORK - long_left);
    assert!(long_cost >= short_cost + 4096, "the unused cell style payload is charged: {long_cost} vs {short_cost}");

    let before = exact_starts();
    let (refused, _) = build_exact(&long, short_cost);
    assert!(refused.truncated, "the larger unused style is refused");
    assert_eq!(exact_starts(), before, "a refused preflight precedes the table-style clone");
    let (funded, _) = build_exact(&short, short_cost);
    assert!(!funded.truncated);
    assert_eq!(exact_starts().4, before.4 + 1, "the funded table resolves and clones its style once");
}

/// A dimension read with its `*D` block (one stored TEXT in text style `FILL_TEXT`) and DIMTFILL
/// 1: the stored text's background box is measured before the block is drawn. `payload` is the
/// drawing-owned big-font name of the text style.
fn dim_fill_with_payload(payload: usize) -> Drawing {
    let mut d = Drawing::new_metric();
    d.dim_styles.push(cadcraft_doc::DimStyle { name: "SAMPLE_FILL".into(), text_gap: 0.5, text_fill: 1, text_height: 1.0, ..Default::default() });
    d.text_styles.push(cadcraft_doc::TextStyle { name: "FILL_TEXT".into(), big_font: "X".repeat(payload), ..Default::default() });
    let mut blk = cadcraft_doc::Block::new("*D_FILL");
    blk.entities.push(block_entity(
        1,
        Common::default(),
        EntityKind::Text(cadcraft_doc::Text {
            insert: Vec3::new(20.0, 20.0, 0.0),
            align_pt: None,
            height: 0.18,
            value: "STORED".into(),
            rotation: 0.0,
            width_factor: 1.0,
            oblique: 0.0,
            style: "FILL_TEXT".into(),
            halign: Default::default(),
            valign: Default::default(),
            backwards: false,
            upside_down: false,
        }),
    ));
    d.blocks.insert("*D_FILL".into(), std::sync::Arc::new(blk));
    let dm = cadcraft_doc::Dimension {
        kind: cadcraft_doc::DimKind::Linear { rotation: 0.0 },
        defpt: Vec3::new(0.0, 5.0, 0.0),
        text_mid: Vec3::ZERO,
        p13: Vec3::ZERO,
        p14: Vec3::new(10.0, 0.0, 0.0),
        p15: Vec3::ZERO,
        p16: Vec3::ZERO,
        text: String::new(),
        style: "SAMPLE_FILL".into(),
        measurement: 0.0,
        text_rotation: 0.0,
        user_text_pos: false,
        block: Some("*D_FILL".into()),
        overrides: Default::default(),
        assoc: Vec::new(),
        marks: Default::default(),
        insertion_point: Vec3::ZERO,
    };
    d.add(&Space::Model, Common::default(), EntityKind::Dimension(dm)).unwrap();
    d
}

/// The bounded entity builder charges each candidate before retaining or inspecting it: with no
/// allowance it stops at the first one instead of consuming the whole iterator. Relative point
/// sizing also pays for the model extents before measuring them.
#[test]
fn a_bounded_entity_build_prepares_nothing_past_its_allowance() {
    let mut d = Drawing::new_metric();
    for i in 0..64 {
        d.add(
            &Space::Model,
            Common::default(),
            EntityKind::Line(cadcraft_doc::Line { a: Vec3::new(i as f64, 0.0, 0.0), b: Vec3::new(i as f64, 1.0, 0.0) }),
        )
        .unwrap();
    }
    let pulled = std::cell::Cell::new(0usize);
    let mut remaining = 0usize;
    let iter = d.model.iter().map(|e| {
        pulled.set(pulled.get() + 1);
        &**e
    });
    let list = build_entities_in_viewport_within(&d, iter, &Options::default(), &[], &mut remaining);
    assert!(list.truncated && list.prims.is_empty(), "no candidates are built with an empty allowance");
    assert_eq!(pulled.get(), 1, "the iterator stops at the first refused candidate, not after collecting the space");

    // A point with relative sizing needs the model extents; a balance that cannot pay for them
    // refuses before measuring the model, while a funded build draws the point as before.
    let mut d = Drawing::new_metric();
    d.header.set_i64("PDMODE", 3);
    d.header.set_f64("PDSIZE", -5.0);
    for i in 0..200 {
        d.add(
            &Space::Model,
            Common::default(),
            EntityKind::Line(cadcraft_doc::Line { a: Vec3::new(i as f64, 0.0, 0.0), b: Vec3::new(i as f64, 1.0, 0.0) }),
        )
        .unwrap();
    }
    let point = cadcraft_doc::Entity::new(Handle(9999), EntityKind::Point(cadcraft_doc::Point { p: Vec3::new(5.0, 5.0, 0.0), angle: 0.0 }));
    let mut remaining = 4 * crate::WORK_PER_OBJECT;
    let refused = build_entities_in_viewport_within(&d, std::iter::once(&point), &Options::default(), &[], &mut remaining);
    assert!(refused.truncated && refused.prims.is_empty(), "an unpaid extents measurement draws no point");
    let mut remaining = EXACT_PROBE_WORK;
    let funded = build_entities_in_viewport_within(&d, std::iter::once(&point), &Options::default(), &[], &mut remaining);
    assert!(!funded.truncated && !funded.prims.is_empty(), "a funded extents measurement draws the point figure");
}

/// Relative point sizing measures the model extents. That measurement must pay for the geometry
/// it scans: a huge polyline is refused under a small allowance, while a tiny model still draws
/// its relative point.
#[test]
fn relative_point_sizing_charges_the_extents_geometry_it_scans() {
    let point = cadcraft_doc::Entity::new(Handle(9999), EntityKind::Point(cadcraft_doc::Point { p: Vec3::new(5.0, 5.0, 0.0), angle: 0.0 }));
    let build = |vertices: Vec<PolyVertex>| {
        let mut d = Drawing::new_metric();
        d.header.set_i64("PDMODE", 3);
        d.header.set_f64("PDSIZE", -5.0);
        d.add(
            &Space::Model,
            Common::default(),
            EntityKind::LwPolyline(cadcraft_doc::LwPolyline { vertices, closed: false, const_width: 0.0, elevation: 0.0, plinegen: false }),
        )
        .unwrap();
        let mut remaining = 8_192;
        build_entities_in_viewport_within(&d, std::iter::once(&point), &Options::default(), &[], &mut remaining)
    };
    let small = build(vec![PolyVertex::new(Vec2::new(0.0, 0.0)), PolyVertex::new(Vec2::new(10.0, 0.0))]);
    assert!(!small.truncated && !small.prims.is_empty(), "a tiny extents model fits the allowance and draws the point");
    let mut vertices: Vec<PolyVertex> = (0..100_000).map(|i| PolyVertex::new(Vec2::new(i as f64, 0.0))).collect();
    vertices.push(PolyVertex::new(Vec2::new(10.0, 10.0)));
    let large = build(vertices);
    assert!(large.truncated && large.prims.is_empty(), "measuring 100,000 vertices must be refused before the extents scan");
}

/// An exact tolerance draw charges each symbol/frame preparation before tessellating it, and once
/// a primitive's allowance is refused it stops instead of shaping every remaining symbol. The
/// ordinary draw still prepares the same full frame.
#[test]
fn an_exact_tolerance_stops_preparing_symbols_after_a_refusal() {
    let mut d = Drawing::new_metric();
    let text = r"{\Fgdt;e}".repeat(48);
    d.add(
        &Space::Model,
        Common::default(),
        EntityKind::Tolerance(cadcraft_doc::Tolerance {
            insert: Vec3::ZERO,
            dir: Vec3::new(1.0, 0.0, 0.0),
            style: "Standard".into(),
            text: text.clone(),
        }),
    )
    .unwrap();
    let before = crate::tolerance::points_prepared();
    let (full, left) = build_exact(&d, EXACT_PROBE_WORK);
    let full_prepared = crate::tolerance::points_prepared() - before;
    assert!(!full.truncated && !full.prims.is_empty(), "the funded frame draws");
    assert!(full_prepared >= 48, "the funded frame prepares all its symbols: {full_prepared}");
    let full_cost = EXACT_PROBE_WORK - left;
    let mut partial = false;
    for k in 1..=32 {
        let allowance = full_cost.saturating_mul(k) / 32;
        let before = crate::tolerance::points_prepared();
        let (list, _) = build_exact(&d, allowance);
        let prepared = crate::tolerance::points_prepared() - before;
        if prepared > 0 && prepared < full_prepared {
            assert!(list.truncated, "a stopped preparation marks the list incomplete");
            partial = true;
            break;
        }
    }
    assert!(partial, "some allowance stops before tessellating every symbol");
    // The ordinary build has no allowance and still prepares the whole frame.
    let ordinary_before = crate::tolerance::points_prepared();
    let ordinary = build_entities_in_viewport(&d, d.model.iter().map(|e| &**e), &Options::default(), &[]);
    assert!(!ordinary.truncated && !ordinary.prims.is_empty());
    assert!(crate::tolerance::points_prepared() - ordinary_before >= 48, "the ordinary draw prepares all symbols");
}

/// An annotative object whose view scale is unsupported and hidden still charges the lookup that
/// scanned its stored scale list (and the drawing's scale table); only a short balance truncates,
/// while an affordable Hidden result draws nothing and is not marked incomplete.
#[test]
fn a_hidden_annotation_lookup_is_charged_before_returning() {
    let mut d = Drawing::new_metric();
    d.header.set_i64("ANNOALLVISIBLE", 0);
    d.header.set_str("CANNOSCALE", "2:1");
    let mut b = cadcraft_doc::Block::new("ANNO");
    b.entities.push(block_entity(1, Common::default(), EntityKind::Line(cadcraft_doc::Line { a: Vec3::ZERO, b: Vec3::new(1.0, 0.0, 0.0) })));
    d.blocks.insert("ANNO".into(), std::sync::Arc::new(b));
    let scales = vec![cadcraft_doc::AnnoScale::unit(); 500];
    d.add(
        &Space::Model,
        Common { anno_scales: scales.clone(), ..Common::default() },
        EntityKind::Insert(cadcraft_doc::Insert { block: "ANNO".into(), ..Default::default() }),
    )
    .unwrap();
    let e = d.model.iter().next().unwrap();
    let lookup = cadcraft_doc::anno_lookup_work(e.as_ref());
    let (full, left) = build_exact(&d, EXACT_PROBE_WORK);
    assert!(!full.truncated && full.prims.is_empty(), "an unsupported scale with ANNOALLVISIBLE 0 hides the whole reference");
    let spent = EXACT_PROBE_WORK - left;
    assert!(spent >= lookup, "the hidden lookup is charged: {spent} < {lookup}");
    let (refused, _) = build_exact(&d, spent - 1);
    assert!(refused.truncated && refused.prims.is_empty(), "a short balance refuses the lookup instead of returning Hidden for free");
    let _ = scales;
}

/// DIMTFILL measures each stored block text before the block traversal draws it. The text's
/// drawing-owned style is charged before the measurement, so a small balance refuses the large
/// style before `block_text_box` starts, and never after the copy.
#[test]
fn a_dim_tfill_measurement_pays_the_stored_text_style_before_measuring() {
    let short = dim_fill_with_payload(16);
    let long = dim_fill_with_payload(65_536);
    let (short_list, short_left) = build_exact(&short, EXACT_PROBE_WORK);
    let (long_list, long_left) = build_exact(&long, EXACT_PROBE_WORK);
    assert!(!short_list.truncated && !long_list.truncated);
    let (short_cost, long_cost) = (EXACT_PROBE_WORK - short_left, EXACT_PROBE_WORK - long_left);
    // The text is measured twice for its background and placed once by the traversal; each of the
    // three copies of the style's payload must be paid for.
    let per_copy = 65_536 - 16;
    assert!(long_cost >= short_cost + 3 * per_copy, "the stored text's style is charged per copy: {long_cost} vs {short_cost}");
    assert!(points(&short_list) > 0 && points(&long_list) > 0, "the block text draws under both styles");

    let before = exact_starts();
    let (refused, _) = build_exact(&long, short_cost);
    assert!(refused.truncated && points(&refused) == 0, "the larger stored-text style is refused");
    // The generated geometry's layout is charged before this point and may run; the stored text's
    // style charge refuses the measurement itself, after that layout and before `block_text_box`.
    let after = exact_starts();
    assert_eq!(after.5, before.5, "a refused text style charge precedes the block-text measurement");
    let (funded, _) = build_exact(&short, short_cost);
    assert!(!funded.truncated && points(&funded) > 0);
    assert!(exact_starts().5 > before.5, "the funded measurement runs");
}

/// One dimension, one feature control frame, one table with a cell, and one block holding a
/// constant attribute and a locked picture: every drawing-owned style F3.b charges.
fn drawing_owned_styles_drawing() -> Drawing {
    let mut d = Drawing::new_metric();
    d.header.set_i64("ATTMODE", 1);
    d.dim_styles.push(cadcraft_doc::DimStyle { name: "SAMPLE_MIX".into(), text_height: 1.0, ..Default::default() });
    d.table_styles.push(cadcraft_doc::TableStyle { name: "SAMPLE_MIX_TABLE".into(), text_height: 1.0, ..Default::default() });
    let dm = cadcraft_doc::Dimension {
        kind: cadcraft_doc::DimKind::Aligned,
        defpt: Vec3::new(8.0, 6.0, 0.0),
        text_mid: Vec3::new(4.0, 6.0, 0.0),
        p13: Vec3::ZERO,
        p14: Vec3::new(8.0, 0.0, 0.0),
        p15: Vec3::ZERO,
        p16: Vec3::ZERO,
        text: "LABEL".into(),
        style: "SAMPLE_MIX".into(),
        measurement: 8.0,
        text_rotation: 0.0,
        user_text_pos: false,
        block: None,
        insertion_point: Vec3::ZERO,
        overrides: serde_json::Map::new(),
        assoc: Vec::new(),
        marks: Default::default(),
    };
    d.add(&Space::Model, Common::default(), EntityKind::Dimension(dm)).unwrap();
    d.add(
        &Space::Model,
        Common::default(),
        EntityKind::Tolerance(cadcraft_doc::Tolerance {
            insert: Vec3::new(0.0, 20.0, 0.0),
            dir: Vec3::new(1.0, 0.0, 0.0),
            style: "SAMPLE_MIX".into(),
            text: "E".into(),
        }),
    )
    .unwrap();
    let mut table = cadcraft_doc::Table { col_widths: vec![4.0], row_heights: vec![2.0], style: "SAMPLE_MIX_TABLE".into(), ..Default::default() };
    table.cells = vec![vec![cadcraft_doc::TableCell { text: "CELL".into(), ..Default::default() }]];
    d.add(&Space::Model, Common::default(), EntityKind::Table(table)).unwrap();
    let mut blk = cadcraft_doc::Block::new("EXACT_CONST_MIX");
    let mut a = attrib("C");
    a.constant = true;
    a.text.value = "VALUE".into();
    blk.entities.push(block_entity(1, Common::default(), EntityKind::AttDef(a)));
    blk.entities.push(locked_picture(2, Vec3::new(30.0, 0.0, 0.0), Vec2::new(2.0, 1.0)));
    d.blocks.insert("EXACT_CONST_MIX".into(), std::sync::Arc::new(blk));
    d.add(&Space::Model, Common::default(), insert_of("EXACT_CONST_MIX")).unwrap();
    d
}

/// With enough allowance the bounded renderer returns the ordinary display list for a dimension,
/// a frame, a table with a cell and a constant attribute: the new charges change no output.
#[test]
fn the_bounded_renderer_agrees_with_the_ordinary_one_for_drawing_owned_styles() {
    let d = drawing_owned_styles_drawing();
    let ordinary = build_entities_in_viewport(&d, d.model.iter().map(|e| &**e), &Options::default(), &[]);
    let mut remaining = EXACT_PROBE_WORK;
    let bounded = build_entities_in_viewport_within(&d, d.model.iter().map(|e| &**e), &Options::default(), &[], &mut remaining);
    assert!(!bounded.truncated, "the whole exact allowance funds every copied style");
    assert!(remaining < EXACT_PROBE_WORK && remaining > 0, "the funded build pays part of it");
    assert!(!ordinary.truncated && points(&ordinary) > 0, "the fixture draws content");
    assert_eq!(bounded.prims, ordinary.prims);
    assert_eq!(bounded.verts, ordinary.verts);
    assert_eq!(bounded.tris, ordinary.tris);
    assert_eq!(bounded.texts, ordinary.texts);
    assert_eq!(bounded.images, ordinary.images);
    assert_eq!(bounded.bounds, ordinary.bounds);
}

// ---------- a leader's own dimension style overrides (#3721) ----------

/// A drawing with dimension style `BIG` (a large arrow) and one leader along x that uses it,
/// with the given overrides (DimStyle fields or DIM* names, as its DSTYLE xdata is read).
fn leader_drawing(overrides: serde_json::Value) -> Drawing {
    let mut d = Drawing::new_imperial();
    d.dim_styles.push(cadcraft_doc::DimStyle { name: "BIG".into(), arrow_size: 4.0, ..Default::default() });
    let leader = cadcraft_doc::Leader {
        vertices: vec![Vec3::ZERO, Vec3::new(20.0, 0.0, 0.0)],
        arrow: true,
        spline: false,
        style: "BIG".into(),
        overrides: overrides.as_object().cloned().unwrap_or_default(),
    };
    d.add(&Space::Model, Common::default(), EntityKind::Leader(leader)).unwrap();
    d
}

/// The filled triangles a drawing's leader arrowhead draws.
fn leader_fill(d: &Drawing) -> Vec<Vec2> {
    let l = build(d, &Space::Model, &Options::default());
    l.prims.iter().filter(|p| p.kind == Kind::Tris).flat_map(|p| l.points(p).to_vec()).collect()
}

/// How far a drawing's filled leader arrowhead reaches along the leader.
fn leader_arrow_length(d: &Drawing) -> f64 {
    cadcraft_geom::Bounds2::from_points(leader_fill(d)).width()
}

/// A leader's own DIMASZ and DIMSCALE overrides size its arrowhead, over its style's values.
#[test]
fn leader_arrow_size_and_scale_overrides_shrink_the_arrowhead() {
    let plain = leader_arrow_length(&leader_drawing(serde_json::json!({})));
    assert!(plain > 0.0);
    let small = leader_arrow_length(&leader_drawing(serde_json::json!({ "arrowSize": 1.0 })));
    assert!(small > 0.0 && small < plain, "DIMASZ override: {small} < {plain}");
    // The file's spelling (a DIM* name) is the same override.
    assert_eq!(leader_arrow_length(&leader_drawing(serde_json::json!({ "DIMASZ": 1.0 }))), small);
    let scaled = leader_arrow_length(&leader_drawing(serde_json::json!({ "scale": 0.5 })));
    assert!(scaled > 0.0 && scaled < plain, "DIMSCALE override: {scaled} < {plain}");
    let both = leader_arrow_length(&leader_drawing(serde_json::json!({ "arrowSize": 1.0, "scale": 0.5 })));
    assert!(both < small && both < scaled, "both overrides: {both} < {small}, {scaled}");
}

/// A leader's own DIMLDRBLK override picks its arrowhead, over its style's.
#[test]
fn leader_arrowhead_block_override_changes_the_arrowhead() {
    let plain = leader_drawing(serde_json::json!({}));
    let tick = leader_drawing(serde_json::json!({ "leaderArrowBlock": "_ArchTick" }));
    assert!(!leader_fill(&plain).is_empty(), "the style's closed filled arrowhead");
    assert_ne!(leader_fill(&tick), leader_fill(&plain), "another arrowhead is drawn");
    // The closed arrowhead lies along the leader from its tip (x = 0); the tick crosses the tip.
    let reach = |d: &Drawing| cadcraft_geom::Bounds2::from_points(leader_fill(d));
    assert!(reach(&plain).min.x > -1e-9, "{:?}", reach(&plain));
    assert!(reach(&tick).min.x < -1e-9 && reach(&tick).max.x > 1e-9, "{:?}", reach(&tick));
    // The same arrowhead named by the style draws the same: the override stands in for it.
    let mut styled = leader_drawing(serde_json::json!({}));
    styled.dim_styles.iter_mut().filter(|s| s.name == "BIG").for_each(|s| s.leader_arrow_block = "_ArchTick".into());
    assert_eq!(leader_fill(&tick), leader_fill(&styled));
}

/// A leader's own DIMCLRD override colours its line and arrowhead; ByBlock is its own colour.
#[test]
fn leader_line_colour_override_colours_the_line_and_arrowhead() {
    let colours = |d: &Drawing| {
        let l = build(d, &Space::Model, &Options::default());
        let mut c: Vec<Rgb> = l.prims.iter().map(|p| p.color).collect();
        c.dedup();
        (c, l.prims.len())
    };
    let (plain, n) = colours(&leader_drawing(serde_json::json!({})));
    assert!(n >= 2 && plain.len() == 1, "the line and the arrowhead in the leader's one colour: {plain:?}");
    let red = serde_json::to_value(Color::Index(1)).unwrap();
    let (over, m) = colours(&leader_drawing(serde_json::json!({ "dimLineColor": red })));
    assert_eq!(m, n, "the same parts are drawn");
    assert_eq!(over.len(), 1, "line and arrowhead share the override's colour: {over:?}");
    assert_ne!(over, plain, "DIMCLRD override changes the colour");
    let by_block = serde_json::to_value(Color::ByBlock).unwrap();
    assert_eq!(colours(&leader_drawing(serde_json::json!({ "dimLineColor": by_block }))).0, plain, "ByBlock: the leader's own colour");
}

/// A mask draws with the object's own transparency, never with its locked layer's fade: on
/// screen, a wipeout on a locked layer still hides what is under it.
#[test]
fn masks_on_locked_layers_keep_their_own_transparency() {
    use cadcraft_doc::Transparency::{ByLayer, Percent};
    let wipeout_on_locked = |own| {
        let mut d = Drawing::new_imperial();
        d.layers.push(cadcraft_doc::Layer { name: "Locked".into(), locked: true, ..Default::default() });
        let common = Common { layer: "Locked".into(), transparency: own, ..Default::default() };
        d.add(&Space::Model, common, EntityKind::Wipeout(cadcraft_doc::Wipeout { boundary: star(5) })).unwrap();
        d
    };
    let mask = |l: &DisplayList| l.prims.iter().find(|p| p.kind == Kind::Mask).expect("a mask").transparency;
    let frame = |l: &DisplayList| l.prims.iter().find(|p| p.kind != Kind::Mask).expect("a frame").transparency;
    // The frame fades by LAYLOCKFADECTL (50); the opaque mask stays opaque, with transparency
    // display off or on.
    for opts in [on_screen(Options::default()), on_screen(with_transparency())] {
        let l = build(&wipeout_on_locked(ByLayer), &Space::Model, &opts);
        assert_eq!((mask(&l), frame(&l)), (0, 50));
    }
    // A 30 % wipeout keeps its own 30 % under the fade (opaque with transparency display off).
    let d = wipeout_on_locked(Percent(30));
    let l = build(&d, &Space::Model, &on_screen(with_transparency()));
    assert_eq!((mask(&l), frame(&l)), (30, 50));
    assert_eq!(mask(&build(&d, &Space::Model, &on_screen(Options::default()))), 0);
}

/// An MTEXT background mask draws with the text's own transparency, as a wipeout does.
#[test]
fn mtext_background_mask_takes_the_text_transparency() {
    let mut d = Drawing::new_metric();
    let common = Common { transparency: cadcraft_doc::Transparency::Percent(50), ..Default::default() };
    d.add(
        &Space::Model,
        common,
        EntityKind::MText(cadcraft_doc::MText {
            insert: Vec3::ZERO,
            height: 2.0,
            width: 0.0,
            attach: 1,
            rotation: 0.0,
            style: "Standard".into(),
            contents: "ANCHOR".into(),
            line_spacing: 1.0,
            line_spacing_exact: false,
            columns: None,
            background: Some(cadcraft_doc::MTextBackground { mask: 2, color: None, scale: 1.5 }),
        }),
    )
    .unwrap();
    let mask = |o: &Options| build(&d, &Space::Model, o).prims.iter().find(|p| p.kind == Kind::Mask).expect("background mask").transparency;
    assert_eq!(mask(&with_transparency()), 50);
    assert_eq!(mask(&Options::default()), 0);
}
