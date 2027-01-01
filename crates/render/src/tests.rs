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
        from_below: false,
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

/// AutoCAD keeps dynamic dimensional constraints on its internal layer
/// `*LayerNameForDynamicConstraint`: they are drawn on screen and left out of a plot, as the
/// objects beside them on other layers are not.
#[test]
fn dynamic_constraints_are_drawn_on_screen_and_not_plotted() {
    let mut d = Drawing::new_imperial();
    d.ensure_layer("*LayerNameForDynamicConstraint");
    let line = |a: f64| EntityKind::Line(cadcraft_doc::Line { a: Vec3::new(0.0, a, 0.0), b: Vec3::new(10.0, a, 0.0) });
    d.add(&Space::Model, Common::default(), line(0.0)).unwrap();
    let on = Common { layer: "*LayerNameForDynamicConstraint".into(), ..Default::default() };
    let c = d.add(&Space::Model, on, line(5.0)).unwrap();
    let screen = build(&d, &Space::Model, &Options::default());
    let plot = build_plot(&d, &Space::Model, &Options::default());
    assert!(screen.prims.iter().any(|p| p.handle == c), "drawn on screen");
    assert!(plot.prims.iter().all(|p| p.handle != c), "left out of the plot");
    assert!(!plot.prims.is_empty(), "the other objects still plot");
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

/// Width on paper of a POINT drawn directly in the layout, not inside a viewport.
fn plotted_paper_space_point_width(pdsize: f64, upper_y: f64) -> f64 {
    let mut d = Drawing::new_metric();
    let paper = Space::Paper("Layout1".into());
    d.header.set_i64("PDMODE", 65); // Square without the centre dot.
    d.header.set_f64("PDSIZE", pdsize);
    let point = EntityKind::Point(cadcraft_doc::Point { p: Vec3::new(25.0, 75.0, 0.0), angle: 0.0 });
    let handle = d.add(&paper, Common::default(), point).unwrap();
    for (id, y) in [(2, 75.0), (3, upper_y)] {
        let viewport = vp(Vec2::new(100.0, y), 120.0, 60.0, Vec2::ZERO, 60.0, id);
        d.add(&paper, Common::default(), EntityKind::Viewport(viewport)).unwrap();
    }
    let list = build_plot(&d, &paper, &Options::default());
    let mut marks = list.prims.iter().filter(|p| p.handle == handle);
    let mark = marks.next().expect("paper-space POINT square");
    assert_eq!(list.points(mark).len(), 5);
    assert!(marks.next().is_none());
    Bounds2::from_points(list.points(mark).iter().copied()).width()
}

#[test]
fn plotted_paper_space_point_relative_size_does_not_follow_viewport_movement() {
    for pdsize in [-10.0, 0.0] {
        let first = plotted_paper_space_point_width(pdsize, 145.0);
        let second = plotted_paper_space_point_width(pdsize, 225.0);
        assert!(first > 0.0 && second > 0.0);
        assert!((first - second).abs() < 1e-9, "moving a viewport changed paper-space PDSIZE={pdsize} from {first} to {second}");
    }
}

#[test]
fn plotted_paper_space_point_fixed_size_is_unchanged() {
    for upper_y in [145.0, 225.0] {
        let width = plotted_paper_space_point_width(10.0, upper_y);
        assert!((width - 10.0).abs() < 1e-9, "fixed paper-space PDSIZE width: {width}");
    }
}

/// Diameter on paper of a model POINT's circle in the lower layout viewport.
fn plotted_lower_viewport_point_diameter(pdsize: f64, upper_y: f64, lower_view_height: f64) -> f64 {
    let mut d = Drawing::new_metric();
    let paper = Space::Paper("Layout1".into());
    d.header.set_i64("PDMODE", 32);
    d.header.set_f64("PDSIZE", pdsize);
    d.add(&Space::Model, Common::default(), EntityKind::Point(cadcraft_doc::Point { p: Vec3::ZERO, angle: 0.0 })).unwrap();
    for (id, y) in [(2, 75.0), (3, upper_y)] {
        let view_height = if id == 2 { lower_view_height } else { 60.0 };
        let viewport = vp(Vec2::new(100.0, y), 120.0, 60.0, Vec2::ZERO, view_height, id);
        d.add(&paper, Common::default(), EntityKind::Viewport(viewport)).unwrap();
    }
    let list = build_plot(&d, &paper, &Options { tolerance: 0.001, ..Options::default() });
    // The dot and circle are separate primitives; only the lower viewport's circle is measured.
    let rings: Vec<_> = viewport_points(&list).into_iter().filter(|pts| pts.len() > 2 && pts.iter().all(|p| p.y < 105.0)).collect();
    assert_eq!(rings.len(), 1, "one circle in the lower viewport");
    Bounds2::from_points(rings[0].iter().copied()).width()
}

#[test]
fn plotted_viewport_point_relative_size_does_not_follow_layout_extents() {
    // Reported AutoCAD diameters in a 60 mm viewport: 3 mm at -10, 1.5 mm at 0.
    for (pdsize, expected) in [(-10.0, 3.0), (0.0, 1.5)] {
        let before = plotted_lower_viewport_point_diameter(pdsize, 145.0, 60.0);
        let after = plotted_lower_viewport_point_diameter(pdsize, 225.0, 60.0);
        assert!((before - after).abs() < 0.01, "moving only the upper viewport changed PDSIZE={pdsize} diameter from {before} to {after}");
        assert!((before - expected).abs() < 0.01, "PDSIZE={pdsize}: diameter {before}, expected {expected}");
    }
}

#[test]
fn plotted_viewport_point_fixed_size_is_unchanged() {
    for upper_y in [145.0, 225.0] {
        let diameter = plotted_lower_viewport_point_diameter(10.0, upper_y, 60.0);
        assert!((diameter - 10.0).abs() < 0.01, "fixed PDSIZE diameter {diameter}");
    }
}

#[test]
fn plotted_viewport_point_relative_size_is_in_paper_units() {
    // A 60 mm viewport at 1:2: relative marks keep their paper diameter, while a
    // fixed 10-unit marker is scaled with the model geometry to 5 mm on paper.
    for (pdsize, expected) in [(-10.0, 3.0), (0.0, 1.5), (10.0, 5.0)] {
        let diameter = plotted_lower_viewport_point_diameter(pdsize, 145.0, 120.0);
        assert!((diameter - expected).abs() < 0.01, "PDSIZE={pdsize} at 1:2: diameter {diameter}, expected {expected}");
    }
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
    let loops = std::sync::OnceLock::new();
    let mut b = Builder {
        list: DisplayList::default(),
        opts,
        plotting: false,
        straight: false,
        styles: None,
        named: None,
        shared_budget: shared,
        transparency: 0,
        own_transparency: 0,
        points: &points,
        thinned: &std::sync::atomic::AtomicUsize::new(0),
        max_points: MAX_DISPLAY_POINTS,
        prims: &prims,
        max_prims,
        dashes: &dashes,
        max_dashes: MAX_DASH_ELEMENTS,
        loops: &loops,
        fade: None,
        ole_keys: Default::default(),
        bounds_context: None,
    };
    let window = Bounds2::from_points([Vec2::new(0.0, 0.0), Vec2::new(10.0, 10.0)]);
    let mut cull = Cull::new(d, window, &Mat3::IDENTITY);
    cull.reach_hook = on_reach;
    let ctx = Ctx { cull: Some(&cull), ..crate::pipeline::top_ctx(d, Mat3::IDENTITY, cadcraft_doc::Handle(99), &[], &[]) };
    let ink = Ink { rgb: cadcraft_color::Rgb(255, 255, 255), aci7: true, aci: 7 };
    crate::blocks::insert(&mut b, &ctx, e, ins, ink, 0, true);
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
    // The copy, three drawn objects, the fourth object (visited in a list filled exactly and
    // refused when it is charged, which marks the list) and the fifth object, refused when it is
    // visited: the stop ends the copy loop, so a second copy would make it 7.
    assert_eq!(expanded, 6, "the stop ends the copies");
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

/// A TrueType font whose "O" and "0" share a 128-point ring: the outline a real font's
/// curve gives, at the same scale, with plenty of detail to simplify. It is built in code so the
/// level-of-detail test needs no installed font and no font file in the repository (#651).
pub(crate) fn fixture_font() -> &'static str {
    const NAME: &str = "cadcraft-render-lod.ttf";
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| cadcraft_fonts::ttf::register(NAME, fixture_font_bytes()));
    NAME
}

fn fixture_font_bytes() -> Vec<u8> {
    let outer = ring(500.0, 350.0, 128, false);
    sfnt::bytes(&sfnt::Sfnt {
        // The zero has an oppositely wound hole. The dot repeats its outer contour.
        glyphs: &[sfnt::notdef(), sfnt::glyph(&[outer.clone(), ring(250.0, 150.0, 128, true)]), sfnt::glyph(&[outer.clone(), outer])],
        cmap: &[(0x30, 0x30, 1 - 0x30), (0x4F, 0x4F, 1 - 0x4F), (0x25CF, 0x25CF, 2 - 0x25CF)],
        advance: 1000, // one em wide
        lsb: 0,
        metrics: 3,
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

/// A plot draws small stroke-font text with fewer points, within its chord tolerance of the whole
/// strokes, and is fitted to the same extents, turned with the view or not: small text has no use
/// for the points the font's round letters have, and enough of it spent the point budget, so the
/// rest was left out. Wide slanted text brings the ends of an open stroke within the tolerance.
#[test]
fn small_stroke_text_plots_with_the_points_its_tolerance_needs() {
    let mut slanted = text_doc("CADCraft Stroke", "S");
    let h = slanted.model.iter().next().unwrap().handle;
    slanted.model.modify(h, |e| {
        if let EntityKind::Text(t) = &mut e.kind {
            (t.width_factor, t.oblique) = (2.0, -std::f64::consts::FRAC_PI_4);
        }
    });
    let strokes = |l: &DisplayList| l.prims.iter().map(|p| l.points(p).to_vec()).collect::<Vec<_>>();
    let points = |l: &DisplayList| l.prims.iter().map(|p| l.points(p).len()).sum::<usize>();
    for (d, view_twist) in [(text_doc("CADCraft Stroke", "BOa8."), 0.0), (text_doc("CADCraft Stroke", "O"), 0.8), (slanted, 0.0)] {
        let plot = |thin_text| build_plot(&d, &Space::Model, &Options { thin_text, view_twist, ..Options::default() });
        let whole = plot(None);
        // The text is one unit high.
        for tolerance in [1.0e-6, 0.02, 0.1, 0.9, 10.0] {
            let plot = plot(Some(tolerance));
            assert_eq!((plot.bounds.min, plot.bounds.max), (whole.bounds.min, whole.bounds.max), "at {tolerance}");
            assert_eq!(plot.prims.len(), whole.prims.len(), "at {tolerance}: every stroke is drawn");
            for (kept, stroke) in strokes(&plot).iter().zip(strokes(&whole)) {
                let off = |q: Vec2| kept.windows(2).map(|w| cadcraft_geom::Line::new(w[0], w[1]).dist(q)).fold(f64::INFINITY, f64::min);
                assert!(stroke.iter().all(|q| off(*q) <= tolerance * (1.0 + 1e-9)), "at {tolerance}: {stroke:?} drawn as {kept:?}");
                let size = |v: &[Vec2]| v.iter().map(|q| q.dist(v[0])).fold(0.0, f64::max);
                assert!(size(kept) > 0.0 || size(&stroke) == 0.0, "at {tolerance}: a stroke became a dot");
            }
            if tolerance >= 0.02 {
                assert!(points(&plot) < points(&whole), "at {tolerance}: {} points of {}", points(&plot), points(&whole));
            }
        }
    }
}

/// The points a plot reads to thin its text have a limit too: text that keeps few of its points
/// would otherwise be worked through long after the point budget meant the build to end. Past it
/// the build stops and says so; up to it all the text is drawn.
#[test]
fn text_read_for_a_plot_stops_at_a_limit_of_its_own_and_says_so() {
    // The stroke of the font with the most points for the two it keeps.
    let d = text_doc("CADCraft Stroke", &"&".repeat(200));
    let plot = |max_points, thin_text| {
        let opts = Options { thin_text, ..Options::default() };
        crate::pipeline::build_space_within(&d, &Space::Model, &opts, true, max_points, crate::MAX_DISPLAY_PRIMS, crate::MAX_DASH_ELEMENTS)
    };
    let whole = plot(crate::MAX_DISPLAY_POINTS, Some(10.0));
    let read = points(&plot(crate::MAX_DISPLAY_POINTS, None));
    let enough = read.div_ceil(crate::THINNED_PER_POINT);
    let few = points(&whole) + 1;
    assert!(few < enough, "{few} points hold the thinned text, {enough} allow reading it");
    let fits = plot(enough, Some(10.0));
    assert!(!fits.truncated && fits.prims.len() == whole.prims.len());
    let cut = plot(few, Some(10.0));
    assert!(cut.truncated && !cut.prims.is_empty() && cut.prims.len() < whole.prims.len(), "{} strokes", cut.prims.len());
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

/// Colours typed in a dimension's text show while it is edited as they do in its saved `*D` block
/// (#4970), for stroke fonts and for the filled glyphs of outline fonts, on screen and in a plot.
#[test]
fn a_dimension_draws_the_colours_typed_in_its_text() {
    let magenta = Color::Index(6);
    let drawing = |font: &str, text: &str| {
        let mut d = Drawing::new_imperial();
        d.layers.push(cadcraft_doc::Layer { name: "Yellow".into(), color: Color::Index(2), ..Default::default() });
        d.text_styles.iter_mut().for_each(|s| s.font = font.into());
        for s in d.dim_styles.iter_mut() {
            (s.dim_line_color, s.ext_line_color, s.text_color) = (magenta, magenta, Color::Index(4));
        }
        let EntityKind::Dimension(dm) = dimension_of_p() else { panic!("a dimension") };
        (d, cadcraft_doc::Dimension { text: text.into(), block: None, ..dm })
    };
    // The text's colour and points, in drawing order: all that isn't magenta.
    let drawn = |mut d: Drawing, dm: cadcraft_doc::Dimension, plot: bool| {
        d.add(&Space::Model, Common { layer: "Yellow".into(), ..Common::default() }, EntityKind::Dimension(dm)).unwrap();
        let l = if plot { build_plot(&d, &Space::Model, &Options::default()) } else { build(&d, &Space::Model, &Options::default()) };
        let text: Vec<(Rgb, Vec<Vec2>)> = l.prims.iter().filter(|p| p.color != Rgb(255, 0, 255)).map(|p| (p.color, l.points(p).to_vec())).collect();
        (text, l.texts.len())
    };
    // Red, the style's cyan, a true colour (green) and the layer's yellow.
    let text = "{\\C1;OO}O{\\c65280;O}{\\C256;O}";
    for (font, plot) in [("CADCraft Stroke", false), (fixture_font(), false), (fixture_font(), true)] {
        let (d, dm) = drawing(font, text);
        let live = drawn(d.clone(), dm.clone(), plot);
        let mut colours: Vec<Rgb> = live.0.iter().map(|(c, _)| *c).collect();
        colours.dedup();
        assert_eq!(colours, [Rgb(255, 0, 0), Rgb(0, 255, 255), Rgb(0, 255, 0), Rgb(255, 255, 0)], "{font}");

        let mut saved = d;
        let mut blk = cadcraft_doc::Block::new("*D1");
        for (e, i) in dim_block_entities(&saved, &dm, "Yellow", false).into_iter().zip(1..) {
            blk.entities.push(block_entity(i, e.common, e.kind));
        }
        saved.blocks.insert("*D1".into(), std::sync::Arc::new(blk));
        let reopened = drawn(saved, cadcraft_doc::Dimension { block: Some("*D1".into()), ..dm }, plot);
        assert!(live == reopened, "{font}, plot {plot}: drawn as in the block");
    }
    // The part below the dimension line has colours of its own.
    let (d, dm) = drawing("CADCraft Stroke", "{\\C1;O}\\X{\\C5;O}");
    let (text, _) = drawn(d, dm, false);
    let low = |colour: Rgb| text.iter().filter(|(c, _)| *c == colour).flat_map(|(_, p)| p).map(|p| p.y).fold(f64::INFINITY, f64::min);
    assert!(low(Rgb(0, 0, 255)) < 1.0 && low(Rgb(255, 0, 0)) > 1.0 && low(Rgb(255, 0, 0)).is_finite(), "red above the line, blue below");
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
    let fam = |dashes: &[f64]| cadcraft_doc::library::PatternLine {
        angle: 0.0,
        origin: (0.0, 0.0),
        delta: (0.0, 0.5),
        dashes: dashes.to_vec(),
        file: None,
    };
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

/// A view of no width (a pick with no aperture, on a stroke) keeps the strokes of the whole
/// build that reach it, as dots, for a continuous family and a dashed one.
#[test]
fn a_view_of_no_width_keeps_the_stroke_through_it() {
    for pattern in ["ANSI31", "ANSI33"] {
        let h = pattern_hatch(pattern, 1.0, (0.0, 0.0, 6.0, 4.0));
        let loops = loops_of(&h);
        let d = cadcraft_doc::Drawing::new_imperial();
        let full = crate::hatch::pattern_lines(&d, &h, &loops, 0.0, None);
        let strokes: Vec<&Vec<Vec2>> = full.iter().filter(|r| r.len() == 2 && (r[1] - r[0]).len() > 0.05).collect();
        assert!(strokes.len() > 3, "{pattern}");
        for r in strokes.iter().step_by(strokes.len() / 3) {
            let m = (r[0] + r[1]) * 0.5;
            let at = crate::hatch::pattern_lines(&d, &h, &loops, 0.0, Some(&Bounds2::new(m, m)));
            assert!(at.iter().any(|q| q.len() == 1 && (q[0] - m).len() < 1e-9), "{pattern}: a dot on the stroke at {m:?}");
        }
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
    // A view too large to be mapped back into a block at half size still shows the pattern.
    let d = {
        let mut d = cadcraft_doc::Drawing::new_imperial();
        let mut b = cadcraft_doc::Block::new("B");
        b.entities.push(cadcraft_doc::Entity::new(
            cadcraft_doc::Handle(1_000_000),
            EntityKind::Hatch(pattern_hatch("ANSI31", 1.0, (0.0, 0.0, 40.0, 40.0))),
        ));
        d.blocks.insert("B".into(), std::sync::Arc::new(b));
        let half = cadcraft_doc::Insert { block: "B".into(), scale: cadcraft_geom::Vec3::new(0.5, 0.5, 0.5), ..Default::default() };
        d.add(&Space::Model, Default::default(), EntityKind::Insert(half)).unwrap();
        d
    };
    let huge = Bounds2::new(Vec2::new(-1e308, 0.0), Vec2::new(10.0, 10.0));
    let shown = build(&d, &Space::Model, &Options { view: Some(huge), ..Default::default() });
    assert!(length_inside(&shown, &inner) > 1.0, "the pattern in a huge view");
}

/// A fine pattern, with too many lines to draw all of, shows where it is looked at in a block
/// however distorted.
#[test]
fn a_fine_hatch_pattern_shows_in_a_very_distorted_block() {
    let mut d = Drawing::new_imperial();
    let mut block = |name: &str, handle: u64, kind: EntityKind| {
        let mut b = cadcraft_doc::Block::new(name);
        b.entities.push(cadcraft_doc::Entity::new(Handle(handle), kind));
        d.blocks.insert(name.into(), std::sync::Arc::new(b));
    };
    let turned =
        |block: &str, scale: Vec3| cadcraft_doc::Insert { block: block.into(), scale, rotation: std::f64::consts::FRAC_PI_4, ..Default::default() };
    block("FINE", 1_000_000, EntityKind::Hatch(pattern_hatch("ANSI31", 0.008, (-50.0, -50.0, 50.0, 50.0))));
    block("TURNED", 1_000_001, EntityKind::Insert(turned("FINE", Vec3::new(1.0, 1.0, 1.0))));
    let mut stretched = turned("TURNED", Vec3::new(1e4, 1e-4, 1.0));
    stretched.rotation = 0.3;
    d.add(&Space::Model, Common::default(), EntityKind::Insert(stretched)).unwrap();
    let view = Some(Bounds2::new(Vec2::new(-1e-5, -1e-5), Vec2::new(1e-5, 1e-5)));
    assert!(!build(&d, &Space::Model, &Options { view, ..Default::default() }).prims.is_empty());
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
fn a_plot_view_keeps_the_whole_hatch_line_quota() {
    // A window plot limits hatch generation to the window, but keeps the whole-hatch family
    // bound: past it the family is left out as on a full plot rather than spending the list on
    // up to 100,000 on-screen lines and dropping entities after it (#4293).
    let mut d = drawing_with(pattern_hatch("ANSI31", 1.0, (-1e5, -1e5, 1e5, 1e5)));
    d.add(&Space::Model, Common::default(), EntityKind::Line(cadcraft_doc::Line { a: Vec3::new(-10.0, -10.0, 0.0), b: Vec3::new(10.0, 10.0, 0.0) }))
        .unwrap();
    let view = Some(Bounds2::new(Vec2::new(-1500.0, -1500.0), Vec2::new(1500.0, 1500.0)));
    let plot = build_plot(&d, &Space::Model, &Options { view, ..Default::default() });
    assert_eq!(plot.prims.len(), 1, "the dense hatch family is left out, the line after it stays: {}", plot.prims.len());
    assert!(!plot.truncated, "leaving the family out is not a truncation");
    // On screen the same view still draws the family with the higher view bound.
    let screen = build(&d, &Space::Model, &Options { view, on_screen: true, ..Default::default() });
    assert!(screen.prims.len() > 20_000, "{}", screen.prims.len());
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
    assert!(!crate::hatch::pattern_lines_until(&drawing, &h, &loops, 0.0, None, true, None).runs.is_empty());
    assert!(crate::hatch::pattern_lines_until(&drawing, &h, &loops, 0.0, None, true, set.as_deref()).runs.is_empty());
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
fn refedit_fades_objects_built_on_all_cores() {
    // Enough objects for model space, and model space seen through a viewport, to be built in
    // parallel chunks: while a reference is edited in place, every object but the working set's
    // one fades by XFADECTL, in every chunk.
    let mut d = Drawing::new_metric();
    let mut working = None;
    for k in 0..600 {
        let y = f64::from(k) / 10.0;
        let line = EntityKind::Line(cadcraft_doc::Line { a: Vec3::new(1.0, y, 0.0), b: Vec3::new(9.0, y, 0.0) });
        let h = d.add(&Space::Model, Common::default(), line).unwrap();
        if k == 300 {
            working = Some(h);
        }
    }
    let paper = Space::Paper("Layout1".into());
    d.add(&paper, Common::default(), EntityKind::Viewport(vp(Vec2::new(50.0, 50.0), 100.0, 100.0, Vec2::new(5.0, 30.0), 100.0, 2))).unwrap();
    let working = working.unwrap();
    let mut edit = cadcraft_doc::RefEdit::begin(&d, 1, "B".into(), cadcraft_doc::Handle(0xFFFF), Space::Model, cadcraft_geom::Mat3::IDENTITY);
    edit.insert_was_visible = true;
    edit.items = vec![cadcraft_doc::WorkItem { copy: working, source: None, imported: true, attached: false }];
    d.refedit = Some(edit);
    let model = build(&d, &Space::Model, &on_screen(Options::default()));
    assert_eq!(model.prims.len(), 600);
    for (p, want) in model.prims.iter().zip((0..600).map(|k| if k == 300 { 0 } else { 50 })) {
        assert_eq!(p.transparency, want, "{:?}", p.handle);
    }
    let layout = build(&d, &paper, &on_screen(Options::default()));
    let seen: Vec<u8> = layout.prims.iter().filter(|p| p.handle == VIEWPORT_CONTENT).map(|p| p.transparency).collect();
    assert_eq!(seen.len(), 600);
    assert_eq!(seen.iter().filter(|t| **t == 50).count(), 599, "{seen:?}");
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
fn handle_prims(l: &DisplayList, h: cadcraft_doc::Handle) -> Vec<Vec<Vec2>> {
    l.prims.iter().filter(|p| p.handle == h).map(|p| l.verts[p.start as usize..(p.start + p.len) as usize].to_vec()).collect()
}

fn add_line(d: &mut Drawing, space: &Space, a: (f64, f64), b: (f64, f64)) -> cadcraft_doc::Handle {
    d.add(space, Common::default(), EntityKind::Line(cadcraft_doc::Line { a: Vec3::new(a.0, a.1, 0.0), b: Vec3::new(b.0, b.1, 0.0) })).unwrap()
}

fn kinded_prims(l: &DisplayList, h: cadcraft_doc::Handle) -> Vec<(Kind, Vec<Vec2>)> {
    l.prims.iter().filter(|p| p.handle == h).map(|p| (p.kind, l.verts[p.start as usize..(p.start + p.len) as usize].to_vec())).collect()
}

#[test]
fn window_plot_builds_only_what_reaches_the_window() {
    let mut d = Drawing::new_imperial();
    let m = Space::Model;
    let inside = add_line(&mut d, &m, (1.0, 1.0), (9.0, 2.0));
    let far = add_line(&mut d, &m, (1000.0, 1000.0), (1010.0, 1003.0));
    let straddling = add_line(&mut d, &m, (5.0, 5.0), (50.0, 7.0));
    let xline = d
        .add(&m, Common::default(), EntityKind::XLine(cadcraft_doc::RayLine { base: Vec3::new(500.0, 500.0, 0.0), dir: Vec3::new(1.0, 0.0, 0.0) }))
        .unwrap();
    let window = Bounds2::new(Vec2::new(0.0, 0.0), Vec2::new(10.0, 10.0));
    let all = build_plot(&d, &m, &Options::default());
    let windowed = build_plot(&d, &m, &Options { view: Some(window), ..Default::default() });
    assert!(!handle_prims(&all, far).is_empty());
    assert!(handle_prims(&windowed, far).is_empty(), "far line left out");
    assert_eq!(handle_prims(&windowed, inside), handle_prims(&all, inside));
    assert_eq!(handle_prims(&windowed, straddling), handle_prims(&all, straddling));
    assert!(!handle_prims(&windowed, straddling).is_empty());
    assert_eq!(handle_prims(&windowed, xline).is_empty(), handle_prims(&all, xline).is_empty(), "unbounded object kept");
}

#[test]
fn window_cull_is_only_for_model_space() {
    let mut d = sample();
    let far = add_line(&mut d, &Space::Model, (1000.0, 1000.0), (1010.0, 1003.0));
    let window = Bounds2::new(Vec2::new(0.0, 0.0), Vec2::new(10.0, 10.0));
    // A screen build with a view leaves out what is off it too.
    assert!(handle_prims(&build(&d, &Space::Model, &Options { view: Some(window), ..Default::default() }), far).is_empty());
    // A layout plot ignores the view for culling.
    let paper = Space::Paper("Layout1".into());
    d.add(&paper, Common::default(), EntityKind::Viewport(vp(Vec2::new(5.0, 4.0), 4.0, 4.0, Vec2::new(5.0, 5.0), 8.0, 2))).unwrap();
    let paper_far = add_line(&mut d, &paper, (300.0, 300.0), (310.0, 300.0));
    let l = build_plot(&d, &paper, &Options { view: Some(window), ..Default::default() });
    assert!(!handle_prims(&l, paper_far).is_empty());
}

#[test]
fn window_plot_builds_only_the_block_contents_that_reach_the_window() {
    let line = |h: u64, a: (f64, f64), b: (f64, f64)| {
        block_entity(h, Common::default(), EntityKind::Line(cadcraft_doc::Line { a: Vec3::new(a.0, a.1, 0.0), b: Vec3::new(b.0, b.1, 0.0) }))
    };
    let at = |block: &str, x: f64, y: f64| match insert_of(block) {
        EntityKind::Insert(ins) => EntityKind::Insert(cadcraft_doc::Insert { insert: Vec3::new(x, y, 0.0), ..ins }),
        k => k,
    };
    let mut d = Drawing::new_imperial();
    let mut inner = cadcraft_doc::Block::new("INNER");
    inner.entities.push(line(1, (1.0, 1.0), (2.0, 2.0)));
    inner.entities.push(line(2, (500.0, 500.0), (510.0, 500.0)));
    d.blocks.insert("INNER".into(), std::sync::Arc::new(inner));
    let mut outer = cadcraft_doc::Block::new("OUTER");
    outer.entities.push(line(3, (3.0, 3.0), (4.0, 4.0)));
    outer.entities.push(line(4, (800.0, 0.0), (810.0, 0.0)));
    outer.entities.push(block_entity(5, Common::default(), at("INNER", 0.0, 0.0)));
    outer.entities.push(block_entity(6, Common::default(), at("INNER", 2000.0, 2000.0)));
    outer.entities.push(block_entity(
        7,
        Common::default(),
        EntityKind::XLine(cadcraft_doc::RayLine { base: Vec3::new(900.0, 900.0, 0.0), dir: Vec3::new(0.0, 1.0, 0.0) }),
    ));
    d.blocks.insert("OUTER".into(), std::sync::Arc::new(outer));
    let m = Space::Model;
    let reference = match at("OUTER", 0.5, 0.5) {
        EntityKind::Insert(ins) => EntityKind::Insert(cadcraft_doc::Insert { rotation: 0.2, ..ins }),
        k => k,
    };
    let h = d.add(&m, Common::default(), reference).unwrap();
    let window = Bounds2::new(Vec2::new(0.0, 0.0), Vec2::new(10.0, 10.0));
    let all = kinded_prims(&build_plot(&d, &m, &Options::default()), h);
    let windowed = kinded_prims(&build_plot(&d, &m, &Options { view: Some(window), ..Default::default() }), h);
    // Everything that reaches the window, the infinite line included, and nothing else.
    let reaching: Vec<_> = all
        .iter()
        .filter(|(k, pts)| matches!(k, Kind::Infinite { .. }) || Bounds2::from_points(pts.iter().copied()).intersects(&window))
        .cloned()
        .collect();
    assert_eq!(reaching.len(), 3, "two near lines and the infinite line");
    assert_eq!(all.len(), 7);
    assert_eq!(windowed, reaching);
}

/// Of an arrayed reference, a window plot leaves out the attributes of the copies they miss the
/// window in, unless the plot style may draw them past their strokes.
#[test]
fn window_plot_builds_the_attributes_of_the_array_copies_that_reach_the_window() {
    let mitred = cadcraft_doc::PlotStyleTable::color_dependent("mitre.ctb", "", |_| {
        Some(cadcraft_doc::PlotStyle { join: cadcraft_doc::JoinStyle::Miter, lineweight: Some(200), ..Default::default() })
    });
    let mut d = Drawing::new_imperial();
    d.blocks.insert("CELL".into(), std::sync::Arc::new(cadcraft_doc::Block::new("CELL")));
    let EntityKind::Insert(ins) = insert_of("CELL") else { panic!("an insert") };
    let array = cadcraft_doc::Insert { attribs: vec![attrib("A")], cols: 3, col_spacing: 100.0, ..ins };
    let h = d.add(&Space::Model, Common::default(), EntityKind::Insert(array)).unwrap();
    // Around the label of the middle copy only.
    let window = Bounds2::new(Vec2::new(95.0, -5.0), Vec2::new(115.0, 15.0));
    let plain = Options { lineweights: true, ..Default::default() };
    let styled = Options { plot_style_table: Some(std::sync::Arc::new(mitred)), ..plain.clone() };
    for (opts, copies) in [(plain, 1), (styled, 3)] {
        let all = handle_prims(&build_plot(&d, &Space::Model, &opts), h);
        let windowed = handle_prims(&build_plot(&d, &Space::Model, &Options { view: Some(window), ..opts }), h);
        assert!(!windowed.is_empty() && windowed.iter().flatten().any(|p| window.contains(*p)));
        assert_eq!(windowed.len() * 3, all.len() * copies);
    }
}

/// A plot style's square ends reach past the line's box, so such a line beside the window is built
/// ([`draws_past_box`]); the same line without the style is not.
#[test]
fn window_plot_keeps_a_line_whose_plot_style_shapes_its_ends() {
    let style = cadcraft_doc::PlotStyleTable::color_dependent("ends.ctb", "", |i| {
        (i == 1).then(|| cadcraft_doc::PlotStyle { end: cadcraft_doc::EndStyle::Square, lineweight: Some(200), ..Default::default() })
    });
    let window = Bounds2::new(Vec2::new(0.0, 0.0), Vec2::new(10.0, 10.0));
    let opts = Options { view: Some(window), lineweights: true, plot_style_table: Some(std::sync::Arc::new(style)), ..Default::default() };
    for (color, kept) in [(1, true), (2, false)] {
        let mut d = Drawing::new_imperial();
        let common = Common { color: Color::Index(color), ..Default::default() };
        let line = cadcraft_doc::Line { a: Vec3::new(-9.0, 5.0, 0.0), b: Vec3::new(-0.5, 5.0, 0.0) };
        let h = d.add(&Space::Model, common, EntityKind::Line(line)).unwrap();
        assert_eq!(!handle_prims(&build_plot(&d, &Space::Model, &opts), h).is_empty(), kept, "colour {color}");
    }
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

/// A segment of a wide polyline whose width is negative or no number is drawn as a thin line, and not
/// as a band past the extents, with a dashed linetype too (#3515).
#[test]
fn a_negative_polyline_width_draws_no_band_past_the_extents() {
    for width in [-2.0, f64::NEG_INFINITY, f64::NAN] {
        for linetype in ["Continuous", "DASHED"] {
            let mut d = Drawing::new_imperial();
            d.linetypes.extend(cadcraft_doc::library::standard_linetypes().into_iter().filter(|l| l.name == "DASHED"));
            let at = |x: f64, y: f64, w: f64| PolyVertex { start_width: w, end_width: w, ..PolyVertex::new(Vec2::new(x, y)) };
            let vertices = vec![at(0.0, 0.0, 2.0), at(10.0, 0.0, width), at(10.0, 10.0, 0.0)];
            let p = cadcraft_doc::LwPolyline { vertices, closed: false, const_width: 0.0, elevation: 0.0, plinegen: false };
            let common = Common { linetype: linetype.into(), ..Common::default() };
            d.add(&Space::Model, common, EntityKind::LwPolyline(p)).unwrap();
            let extents = d.extents(&Space::Model);
            let l = build(&d, &Space::Model, &Options::default());
            let points: Vec<Vec2> = l.prims.iter().flat_map(|p| l.points(p).iter().copied()).collect();
            let case = format!("width {width}, {linetype}");
            assert!(points.iter().any(|p| p.y > 5.0), "{case}: the thin segment is drawn");
            for p in points {
                assert!(p.x <= extents.max.x + 1e-9 && p.y <= extents.max.y + 1e-9 && p.y >= extents.min.y - 1e-9, "{case}: {p:?} past {extents:?}");
            }
        }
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

/// #4280: a segment of width 0 after a wide one has no band; plots and exports still draw it as the
/// centre line of a polyline without width (it was dropped in v0.22.1).
#[test]
fn wide_polyline_zero_width_segment_is_plotted() {
    let mut d = Drawing::new_imperial();
    let mut wide = PolyVertex::new(Vec2::new(0.0, 0.0));
    wide.start_width = 0.5;
    wide.end_width = 0.5;
    let vertices = vec![wide, PolyVertex::new(Vec2::new(3.0, 0.0)), PolyVertex::new(Vec2::new(3.0, 3.0))];
    let p = cadcraft_doc::LwPolyline { vertices, closed: false, const_width: 0.0, elevation: 0.0, plinegen: false };
    d.add(&Space::Model, Common::default(), EntityKind::LwPolyline(p)).unwrap();
    let opts = Options { lineweights: true, ..screen(0.01, None) };
    for l in [build_plot(&d, &Space::Model, &opts), build(&d, &Space::Model, &Options { min_dash: 0.0, ..opts.clone() })] {
        assert!(l.prims.iter().any(|p| p.kind == Kind::Tris), "the band of the wide segment");
        let lines: Vec<&DPrim> = l.prims.iter().filter(|p| p.kind == Kind::Polyline).collect();
        assert_eq!(lines.len(), 1, "one centre line, for the segment without width");
        let pts = l.points(lines[0]);
        assert!(pts.iter().all(|q| (q.x - 3.0).abs() < 1e-9), "along the segment from (3, 0) to (3, 3)");
        assert!(pts.iter().any(|q| q.y.abs() < 1e-9) && pts.iter().any(|q| (q.y - 3.0).abs() < 1e-9), "both ends of the segment");
    }
}

/// `d` plotted and exported, with FILLMODE on and then off.
fn plot_and_export_filled_and_outlined(d: &mut Drawing, opts: &Options) -> Vec<DisplayList> {
    let mut lists = Vec::new();
    for fill in [1, 0] {
        d.header.set_i64("FILLMODE", fill);
        lists.push(build_plot(d, &Space::Model, opts));
        lists.push(build(d, &Space::Model, &Options { min_dash: 0.0, ..opts.clone() }));
    }
    lists
}

/// #4280: the dots of a dotted linetype on the segment without width are drawn once, not once by the
/// band's pass and once more by the centre line.
#[test]
fn wide_polyline_zero_width_segment_dots_are_drawn_once() {
    let mut d = Drawing::new_imperial();
    d.linetypes.extend(cadcraft_doc::library::standard_linetypes().into_iter().filter(|l| l.name == "DOT"));
    let mut wide = PolyVertex::new(Vec2::new(0.0, 0.0));
    wide.start_width = 0.5;
    wide.end_width = 0.5;
    let vertices = vec![wide, PolyVertex::new(Vec2::new(3.0, 0.0)), PolyVertex::new(Vec2::new(3.0, 3.0))];
    let p = cadcraft_doc::LwPolyline { vertices, closed: false, const_width: 0.0, elevation: 0.0, plinegen: false };
    let common = Common { linetype: "DOT".into(), ..Default::default() };
    d.add(&Space::Model, common, EntityKind::LwPolyline(p)).unwrap();
    let opts = Options { lineweights: true, ..screen(0.01, None) };
    for l in plot_and_export_filled_and_outlined(&mut d, &opts) {
        let dots: Vec<Vec2> = l.prims.iter().filter(|p| p.kind == Kind::Point).flat_map(|p| l.points(p).iter().copied()).collect();
        assert!(!dots.is_empty(), "the dots along the segment without width");
        for (i, a) in dots.iter().enumerate() {
            assert!(dots.iter().skip(i + 1).all(|b| (a.x - b.x).abs() > 1e-9 || (a.y - b.y).abs() > 1e-9), "no dot twice");
        }
    }
}

/// #4280: with PLINEGEN the dashes of the segment without width follow the pattern laid along the
/// whole polyline, as the band's do, not a pattern restarted at that segment.
#[test]
fn wide_polyline_zero_width_segment_follows_plinegen_pattern() {
    let mut d = Drawing::new_imperial();
    d.linetypes.extend(cadcraft_doc::library::standard_linetypes().into_iter().filter(|l| l.name == "DASHDOT"));
    let mut wide = PolyVertex::new(Vec2::new(0.0, 0.0));
    wide.start_width = 0.5;
    wide.end_width = 0.5;
    let vertices = vec![wide, PolyVertex::new(Vec2::new(10.5, 0.0)), PolyVertex::new(Vec2::new(10.5, 10.0))];
    let p = cadcraft_doc::LwPolyline { vertices, closed: false, const_width: 0.0, elevation: 0.0, plinegen: true };
    let common = Common { linetype: "DASHDOT".into(), ..Default::default() };
    d.add(&Space::Model, common, EntityKind::LwPolyline(p)).unwrap();
    let opts = Options { lineweights: true, ..screen(0.01, None) };
    for l in plot_and_export_filled_and_outlined(&mut d, &opts) {
        // The pattern is 1 long and starts at 0.5 on the segment (the polyline is 20.5 long, so its
        // dashes start at whole numbers): each dash of the segment starts at y = 0.5 + k.
        let on_segment = |p: &&DPrim| p.kind == Kind::Polyline && l.points(p).iter().all(|q| (q.x - 10.5).abs() < 1e-9);
        let dashes: Vec<&DPrim> = l.prims.iter().filter(on_segment).collect();
        assert!(dashes.len() >= 5, "the dashes of the segment without width");
        for dash in dashes {
            let y = l.points(dash).iter().map(|q| q.y).fold(f64::MAX, f64::min);
            assert!(((y - 0.5) - (y - 0.5).round()).abs() < 1e-6, "a dash starts at {y}");
        }
        let dots: Vec<Vec2> = l.prims.iter().filter(|p| p.kind == Kind::Point).flat_map(|p| l.points(p).iter().copied()).collect();
        for (i, a) in dots.iter().enumerate() {
            assert!(dots.iter().skip(i + 1).all(|b| (a.x - b.x).abs() > 1e-9 || (a.y - b.y).abs() > 1e-9), "no dot twice");
        }
    }
}

/// #4280: with PLINEGEN the text of a linetype on the segment without width stays in the gaps of the
/// pattern laid along the whole polyline: that segment draws as it does on a polyline without width.
#[test]
fn wide_polyline_zero_width_segment_keeps_plinegen_linetype_text() {
    let drawing = |width: f64| {
        let mut d = Drawing::new_imperial();
        d.linetypes.push(gas_text_linetype());
        let mut first = PolyVertex::new(Vec2::new(0.0, 0.0));
        first.start_width = width;
        first.end_width = width;
        let vertices = vec![first, PolyVertex::new(Vec2::new(40.0, 0.0)), PolyVertex::new(Vec2::new(40.0, 100.0))];
        let p = cadcraft_doc::LwPolyline { vertices, closed: false, const_width: 0.0, elevation: 0.0, plinegen: true };
        let common = Common { linetype: "GAS".into(), ..Default::default() };
        d.add(&Space::Model, common, EntityKind::LwPolyline(p)).unwrap();
        d
    };
    let opts = Options { lineweights: true, ..screen(0.01, None) };
    // What is drawn along the second segment, clear of the first one and its text.
    let above = |l: &DisplayList| l.prims.iter().flat_map(|p| l.points(p).iter().copied()).filter(|q| q.y > 20.0).collect::<Vec<Vec2>>();
    let want = above(&build_plot(&drawing(0.0), &Space::Model, &opts));
    assert!(want.iter().any(|q| (q.x - 40.0).abs() > 1.0), "the text stands beside the segment");
    for l in plot_and_export_filled_and_outlined(&mut drawing(0.5), &opts) {
        let got = above(&l);
        assert_eq!(got.len(), want.len());
        assert!(got.iter().zip(&want).all(|(a, b)| a.dist(*b) < 1e-6), "the dashes and text of the whole pattern");
    }
}

/// #4280: with PLINEGEN a dash that ends where a segment without width meets a wide one is drawn
/// along the whole of that segment.
#[test]
fn wide_polyline_zero_width_segment_keeps_a_dash_ending_at_the_wide_one() {
    let mut d = Drawing::new_imperial();
    d.linetypes.push(cadcraft_doc::Linetype::simple("LONGDASH", "", &[2.0, -1.0]));
    let mut wide = PolyVertex::new(Vec2::new(0.0, 1.0));
    wide.start_width = 0.5;
    wide.end_width = 0.5;
    // 6 long, so the pattern's first dash is the piece from 0 to 1: the segment without width.
    let vertices = vec![PolyVertex::new(Vec2::new(0.0, 0.0)), wide, PolyVertex::new(Vec2::new(5.0, 1.0))];
    let p = cadcraft_doc::LwPolyline { vertices, closed: false, const_width: 0.0, elevation: 0.0, plinegen: true };
    let common = Common { linetype: "LONGDASH".into(), ..Default::default() };
    d.add(&Space::Model, common, EntityKind::LwPolyline(p)).unwrap();
    let opts = Options { lineweights: true, ..screen(0.01, None) };
    for l in plot_and_export_filled_and_outlined(&mut d, &opts) {
        let whole = |p: &DPrim| {
            let pts = l.points(p);
            p.kind == Kind::Polyline
                && pts.iter().all(|q| q.x.abs() < 1e-9)
                && pts.iter().any(|q| q.y.abs() < 1e-9)
                && pts.iter().any(|q| (q.y - 1.0).abs() < 1e-9)
        };
        assert!(l.prims.iter().any(whole), "the dash along the segment without width");
    }
}

/// #4280: a repeated vertex does not shift the widths of the segments after it: the last one, without
/// width, still draws as a line, and only the wide ones have a band.
#[test]
fn wide_polyline_zero_width_segment_after_a_repeated_vertex_is_drawn() {
    for lt in ["Continuous", "SHORTDASH"] {
        let mut d = Drawing::new_imperial();
        d.linetypes.push(cadcraft_doc::Linetype::simple("SHORTDASH", "", &[0.2, -0.1]));
        let vertex = |(x, width): (f64, f64)| PolyVertex { start_width: width, end_width: width, ..PolyVertex::new(Vec2::new(x, 0.0)) };
        let vertices = [(0.0, 0.5), (1.0, 0.0), (1.0, 0.5), (2.0, 0.0), (3.0, 0.0)].map(vertex).to_vec();
        let p = cadcraft_doc::LwPolyline { vertices, closed: false, const_width: 0.0, elevation: 0.0, plinegen: true };
        let common = Common { linetype: lt.into(), ..Default::default() };
        d.add(&Space::Model, common, EntityKind::LwPolyline(p)).unwrap();
        let opts = Options { lineweights: true, ..screen(0.01, None) };
        for l in plot_and_export_filled_and_outlined(&mut d, &opts) {
            let thin = |p: &DPrim| p.kind == Kind::Polyline && l.points(p).iter().all(|q| q.x > 2.0 - 1e-9 && q.y.abs() < 1e-9);
            assert!(l.prims.iter().any(thin), "{lt}: the segment without width");
            let off_line = l.prims.iter().flat_map(|p| l.points(p)).filter(|q| q.y.abs() > 1e-9);
            assert!(off_line.map(|q| q.x).fold(0.0, f64::max) < 2.0 + 1e-9, "{lt}: no band along it");
        }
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

/// A text of proxy graphics that a matrix of the picture leans past the shapers' limit (a wide frame turned
/// by a quarter turn) is drawn with all its lean, the top of a stem displaced from its foot by the height along
/// the lean; the same text outside proxy graphics keeps the limit.
#[test]
fn proxy_text_keeps_a_lean_past_the_shear_limit() {
    let (height, rotation, shear) = (0.5, 0.7_f64, 49.995_f64);
    let text = EntityKind::Text(cadcraft_doc::Text {
        insert: Vec3::new(0.4, 0.1, 0.0),
        align_pt: None,
        height,
        value: "L".into(),
        rotation,
        width_factor: 1.0,
        oblique: shear.atan(),
        style: "Standard".into(),
        halign: Default::default(),
        valign: Default::default(),
        backwards: false,
        upside_down: false,
    });
    // The stem's top is `height` above its foot in the text's frame, `height * shear` along the baseline more.
    let stem = Vec2::new(height * shear, height).rotate(rotation);
    let has_stem = |l: &DisplayList| l.verts.iter().any(|p| l.verts.iter().any(|q| (*q - *p - stem).len() < 1e-9));
    let mut d = Drawing::new_imperial();
    let graphics = vec![block_entity(7, Common::default(), text.clone())];
    let proxy = EntityKind::Unknown(cadcraft_doc::Unknown { dxf_type: "ACAD_PROXY_ENTITY".into(), tags: Vec::new(), graphics });
    d.add(&Space::Model, Common::default(), proxy).unwrap();
    assert!(has_stem(&build(&d, &Space::Model, &Options::default())), "the proxy's text is leaned all the way");
    let mut plain = Drawing::new_imperial();
    plain.add(&Space::Model, Common::default(), text).unwrap();
    assert!(!has_stem(&build(&plain, &Space::Model, &Options::default())), "ordinary text leans no further than the limit");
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
    assert!(l.truncated && l.left_out, "the point budget leaves objects out");
    assert!(!full.left_out);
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
    assert!(l.truncated && l.left_out);
    assert!(points(&l) > 0 && points(&l) <= 10_000, "{}", points(&l));
}

/// The point budget at its boundary, computed from the input: `n` lines of two points each fit a
/// budget of `2 n` points, and one more line does not (#4110).
#[test]
fn the_point_budget_leaves_objects_out_exactly_past_its_limit() {
    let lines = |n: usize| {
        let mut d = Drawing::new_imperial();
        for i in 0..n {
            let y = i as f64;
            d.add(&Space::Model, Common::default(), EntityKind::Line(cadcraft_doc::Line { a: Vec3::new(0.0, y, 0.0), b: Vec3::new(1.0, y, 0.0) }))
                .unwrap();
        }
        d
    };
    let within = |d: &Drawing, max_points: usize| {
        crate::pipeline::build_space_within(d, &Space::Model, &Options::default(), false, max_points, MAX_DISPLAY_PRIMS, MAX_DASH_ELEMENTS)
    };
    for n in [1usize, 7, 40] {
        let fits = within(&lines(n), 2 * n);
        assert!(!fits.left_out && !fits.truncated && fits.prims.len() == n, "{n} lines in {} points", 2 * n);
        let short = within(&lines(n + 1), 2 * n);
        assert!(short.left_out && short.truncated && short.prims.len() == n, "{} lines in {} points: {} drawn", n + 1, 2 * n, short.prims.len());
    }
}

/// The block-expansion budget at its boundary: an empty block's copies are each charged one visit,
/// so [`MAX_BLOCK_EXPANSION`] copies fit and one more leaves contents out (#4110).
#[test]
fn the_block_budget_leaves_contents_out_exactly_past_its_limit() {
    let copies = |extra: usize| {
        let mut d = Drawing::new_imperial();
        d.blocks.insert("B".into(), std::sync::Arc::new(cadcraft_doc::Block::new("B")));
        let EntityKind::Insert(mut ins) = insert_of("B") else { panic!("an insert") };
        // 10,000 columns is the most one reference charges for a row.
        (ins.cols, ins.rows) = (10_000, u32::try_from(MAX_BLOCK_EXPANSION / 10_000).unwrap());
        d.add(&Space::Model, Common::default(), EntityKind::Insert(ins)).unwrap();
        for _ in 0..extra {
            let EntityKind::Insert(single) = insert_of("B") else { panic!("an insert") };
            d.add(&Space::Model, Common::default(), EntityKind::Insert(single)).unwrap();
        }
        build(&d, &Space::Model, &Options::default())
    };
    let at = copies(0);
    assert!(at.expanded == MAX_BLOCK_EXPANSION && !at.truncated && !at.left_out, "{} visits", at.expanded);
    let past = copies(1);
    assert!(past.truncated && past.left_out, "one visit past the budget");
}

/// A viewport that comes after a block budget used up exactly has nothing left to show its model
/// with: the list says so, and not for a viewport that shows nothing (#4110). The existing test
/// in the io crate has the same for a follow-up viewport whose window is empty.
#[test]
fn a_viewport_after_the_block_budget_leaves_its_model_out_and_says_so() {
    let layout = |model: bool, on: bool| {
        let mut d = if model { sample() } else { Drawing::new_imperial() };
        d.blocks.insert("B".into(), std::sync::Arc::new(cadcraft_doc::Block::new("B")));
        let paper = Space::Paper("Layout1".into());
        let EntityKind::Insert(mut ins) = insert_of("B") else { panic!("an insert") };
        (ins.cols, ins.rows) = (10_000, u32::try_from(MAX_BLOCK_EXPANSION / 10_000).unwrap());
        d.add(&paper, Common::default(), EntityKind::Insert(ins)).unwrap();
        let mut v = vp(Vec2::new(5.0, 5.0), 20.0, 20.0, Vec2::new(5.0, 5.0), 20.0, 2);
        v.on = on;
        d.add(&paper, Common::default(), EntityKind::Viewport(v)).unwrap();
        build(&d, &paper, &Options::default())
    };
    let shown = layout(true, true);
    assert!(shown.expanded == MAX_BLOCK_EXPANSION, "{} visits", shown.expanded);
    assert!(shown.truncated && shown.left_out, "the model seen through the viewport is left out");
    let empty = layout(false, true);
    assert!(!empty.truncated && !empty.left_out, "a viewport over an empty model leaves nothing out");
    // Its window misses the model: the line is at the origin, the viewport 1000 units away.
    let far = {
        let mut d = sample();
        d.blocks.insert("B".into(), std::sync::Arc::new(cadcraft_doc::Block::new("B")));
        let paper = Space::Paper("Layout1".into());
        let EntityKind::Insert(mut ins) = insert_of("B") else { panic!("an insert") };
        (ins.cols, ins.rows) = (10_000, u32::try_from(MAX_BLOCK_EXPANSION / 10_000).unwrap());
        d.add(&paper, Common::default(), EntityKind::Insert(ins)).unwrap();
        let v = vp(Vec2::new(5.0, 5.0), 20.0, 20.0, Vec2::new(1000.0, 1000.0), 20.0, 2);
        d.add(&paper, Common::default(), EntityKind::Viewport(v)).unwrap();
        build(&d, &paper, &Options::default())
    };
    assert!(far.expanded == MAX_BLOCK_EXPANSION && !far.truncated && !far.left_out, "a viewport whose window has no objects");
    let off = layout(true, false);
    assert!(!off.truncated && !off.left_out, "a viewport that is off leaves nothing out");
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

#[test]
fn what_draws_nothing_leaves_a_list_filled_exactly_whole() {
    // Three lines fill the list exactly, by its primitives or by its points. A text with text
    // display off and a reference to a block holding only such a text draw nothing after them:
    // the list is whole. A line after them is left out, and said so.
    let text = || {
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
        })
    };
    let mut d = Drawing::new_imperial();
    for _ in 0..3 {
        let (c, k) = line_common(Common::default());
        d.add(&Space::Model, c, k).unwrap();
    }
    d.add(&Space::Model, Common::default(), text()).unwrap();
    let mut blk = cadcraft_doc::Block::new("T");
    blk.entities.push(block_entity(1, Common::default(), text()));
    d.blocks.insert("T".into(), std::sync::Arc::new(blk));
    d.add(&Space::Model, Common::default(), insert_of("T")).unwrap();
    let opts = Options { text: false, ..Default::default() };
    let build = |d: &Drawing, max_points, max_prims| {
        crate::pipeline::build_space_within(d, &Space::Model, &opts, false, max_points, max_prims, MAX_DASH_ELEMENTS)
    };
    let full = build(&d, MAX_DISPLAY_POINTS, MAX_DISPLAY_PRIMS);
    assert!(!full.truncated && full.prims.len() == 3 && points(&full) == 6, "{} {}", full.prims.len(), points(&full));
    let exact = [(10_000, 3), (6, MAX_DISPLAY_PRIMS)];
    for (max_points, max_prims) in exact {
        let l = build(&d, max_points, max_prims);
        assert!(!l.truncated && l.prims.len() == 3, "{max_points} points, {max_prims} primitives");
    }
    let (c, k) = line_common(Common::default());
    d.add(&Space::Model, c, k).unwrap();
    for (max_points, max_prims) in exact {
        let l = build(&d, max_points, max_prims);
        assert!(l.truncated && l.prims.len() == 3, "{max_points} points, {max_prims} primitives");
    }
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
    let fits = crate::viewports::append_clipped(&mut list, &charged, &window, crate::viewports::Limits { points: 300, prims: 10 });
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

#[test]
fn viewport_outlines_that_grow_when_clipped_leave_room_for_the_contents_after_them() {
    // Butt-ended plot style lines seen through a viewport: one inside it, one across it, and a
    // point after them. Cut at both of the viewport's edges, the outline across it doubles its
    // points, so outlines that fit the room before clipping took the room of the point after it.
    // An outline now replaces its line only when, clipped, it leaves room for the plain contents
    // after it: the line across the viewport keeps its plain line, and the point is drawn.
    let butt = cadcraft_doc::PlotStyleTable::color_dependent("butt.ctb", "", |i| {
        (i == 1).then(|| cadcraft_doc::PlotStyle { lineweight: Some(100), end: cadcraft_doc::EndStyle::Butt, ..Default::default() })
    });
    let opts = Options { plot_style_table: Some(std::sync::Arc::new(butt)), lineweights: true, ..Default::default() };
    let paper = Space::Paper("Layout1".into());
    let red = || Common { color: Color::Index(1), ..Default::default() };
    let line = |a: f64, b: f64, y: f64| EntityKind::Line(cadcraft_doc::Line { a: Vec3::new(a, y, 0.0), b: Vec3::new(b, y, 0.0) });
    let mut d = Drawing::new_metric();
    d.add(&Space::Model, red(), line(20.0, 80.0, 30.0)).unwrap();
    d.add(&Space::Model, red(), line(-50.0, 150.0, 60.0)).unwrap();
    let point = EntityKind::Point(cadcraft_doc::Point { p: Vec3::new(50.0, 80.0, 0.0), angle: 0.0 });
    d.add(&Space::Model, Common { color: Color::Index(2), ..Default::default() }, point).unwrap();
    d.add(&paper, Common::default(), EntityKind::Viewport(vp(Vec2::new(50.0, 50.0), 100.0, 100.0, Vec2::new(50.0, 50.0), 100.0, 2))).unwrap();
    let build = |max_points| crate::pipeline::build_space_within(&d, &paper, &opts, false, max_points, MAX_DISPLAY_PRIMS, MAX_DASH_ELEMENTS);
    let kinds = |l: &DisplayList| l.prims.iter().filter(|p| p.handle == VIEWPORT_CONTENT).map(|p| p.kind).collect::<Vec<_>>();
    let full = build(MAX_DISPLAY_POINTS);
    assert!(!full.truncated && kinds(&full) == [Kind::Tris, Kind::Tris, Kind::Point], "{:?}", kinds(&full));
    // Exactly the room it all takes: every outline is drawn.
    let l = build(points(&full));
    assert!(!l.truncated && kinds(&l) == kinds(&full), "{:?}", kinds(&l));
    // One point less: the outline across the viewport is left out, and said so.
    let l = build(points(&full) - 1);
    assert!(l.truncated && kinds(&l) == [Kind::Tris, Kind::Polyline, Kind::Point], "{:?}", kinds(&l));
    assert!(points(&l) < points(&full), "{} of {}", points(&l), points(&full));
}

/// A square clip outline, and a fill of 2,000,000 triangles: all but the last wholly inside it,
/// the last around it (cut against each of the outline's triangles), followed by a point.
fn fill_past_the_outline_fill_ceiling() -> (crate::clip::PolyClip, DisplayList) {
    let c = crate::clip::PolyClip::new(&[Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0), Vec2::new(10.0, 10.0), Vec2::new(0.0, 10.0)]).unwrap();
    let small = [Vec2::new(1.0, 1.0), Vec2::new(2.0, 1.0), Vec2::new(1.0, 2.0)];
    let mut tris: Vec<Vec2> = small.into_iter().cycle().take(crate::clip::MAX_OUTLINE_FILL_POINTS - 3).collect();
    tris.extend([Vec2::new(-10.0, -10.0), Vec2::new(40.0, -10.0), Vec2::new(-10.0, 40.0)]);
    let prim = |kind, len| DPrim { handle: Handle(1), color: Rgb(255, 0, 0), aci7: false, lw: 0.0, transparency: 0, kind, start: 0, len };
    let src = DisplayList {
        prims: vec![prim(Kind::Tris, tris.len() as u32), prim(Kind::Point, 1)],
        verts: vec![Vec2::new(5.0, 5.0)],
        tris,
        ..DisplayList::default()
    };
    (c, src)
}

#[test]
fn a_fill_cut_short_by_an_outline_clip_ceiling_leaves_the_rest_drawn() {
    // The fill clipped to the outline reaches the clip's own ceiling while the list still has room
    // for the triangle it refused: the list says the fill is cut short, and the point after it is
    // drawn. With no room for that triangle, the fill stops what follows, as any piece that
    // doesn't fit.
    use crate::viewports::{Clip, Limits, append_clipped};
    let (c, src) = fill_past_the_outline_fill_ceiling();
    let max = crate::clip::MAX_OUTLINE_FILL_POINTS;
    let mut l = DisplayList::default();
    assert!(append_clipped(&mut l, &src, &Clip::Poly(&c), Limits { points: max + 3, prims: MAX_DISPLAY_PRIMS }));
    let kinds: Vec<Kind> = l.prims.iter().map(|p| p.kind).collect();
    assert!(l.truncated && l.tris.len() == max && kinds == [Kind::Tris, Kind::Point], "{} {kinds:?}", l.tris.len());
    let mut l = DisplayList::default();
    assert!(!append_clipped(&mut l, &src, &Clip::Poly(&c), Limits { points: max + 2, prims: MAX_DISPLAY_PRIMS }));
    assert!(l.truncated && l.tris.len() == max && l.prims.len() == 1, "{} {}", l.tris.len(), l.prims.len());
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
    assert!(!l.left_out, "dashes drawn continuous leave no object out");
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

/// An array seen through a window measures its first copy's attributes to skip the copies out of
/// view. A budget that ends in that measurement leaves no box to skip by, so the copies are tried
/// and the list says something is left out (#4110).
#[test]
fn attributes_cut_off_while_an_array_measures_them_are_left_out() {
    let mut d = Drawing::new_imperial();
    d.blocks.insert("K".into(), std::sync::Arc::new(cadcraft_doc::Block::new("K")));
    let EntityKind::Insert(mut ins) = insert_of("K") else { panic!("an insert") };
    (ins.rows, ins.cols, ins.row_spacing, ins.col_spacing) = (2, 2, 5.0, 5.0);
    ins.attribs = vec![attrib("V")];
    d.add(&Space::Model, Common::default(), EntityKind::Insert(ins)).unwrap();
    let view = vp(Vec2::new(5.0, 5.0), 20.0, 20.0, Vec2::new(5.0, 5.0), 20.0, 2);
    let area = Bounds2::from_points([Vec2::new(-5.0, -5.0), Vec2::new(15.0, 15.0)]);
    let marked = |max_points: usize| {
        let opts = Options::default();
        let (points, prims, dashes) =
            (std::sync::atomic::AtomicUsize::new(0), std::sync::atomic::AtomicUsize::new(0), std::sync::atomic::AtomicUsize::new(0));
        let loops = std::sync::OnceLock::new();
        let mut b = Builder {
            list: DisplayList::default(),
            opts: &opts,
            plotting: false,
            straight: false,
            styles: None,
            named: None,
            shared_budget: None,
            transparency: 0,
            own_transparency: 0,
            points: &points,
            thinned: &std::sync::atomic::AtomicUsize::new(0),
            max_points,
            prims: &prims,
            max_prims: MAX_DISPLAY_PRIMS,
            dashes: &dashes,
            max_dashes: MAX_DASH_ELEMENTS,
            loops: &loops,
            fade: None,
            ole_keys: Default::default(),
            bounds_context: None,
        };
        crate::viewports::contents(&mut b, &d, (cadcraft_doc::Handle(1), &view), area, &crate::Clip::Rect(area), 1.0);
        b.list.left_out
    };
    assert!(!marked(MAX_DISPLAY_POINTS), "nothing is left out within the budget");
    assert!(marked(0), "the attributes are left out");
}

/// A cancelled build does not go on reading the model behind a spent block budget: its list is
/// discarded, so it is left unmarked (#4110).
#[test]
fn a_cancelled_build_stops_the_scan_behind_a_spent_block_budget() {
    let d = sample();
    let view = vp(Vec2::new(5.0, 5.0), 20.0, 20.0, Vec2::new(5.0, 5.0), 20.0, 2);
    let area = Bounds2::from_points([Vec2::new(-5.0, -5.0), Vec2::new(15.0, 15.0)]);
    let marked = |cancelled: bool| {
        let opts = Options { cancel: Some(std::sync::Arc::new(std::sync::atomic::AtomicBool::new(cancelled))), ..Default::default() };
        let (points, prims, dashes) =
            (std::sync::atomic::AtomicUsize::new(0), std::sync::atomic::AtomicUsize::new(0), std::sync::atomic::AtomicUsize::new(0));
        let loops = std::sync::OnceLock::new();
        let mut b = Builder {
            list: DisplayList { expanded: MAX_BLOCK_EXPANSION, ..DisplayList::default() },
            opts: &opts,
            plotting: false,
            straight: false,
            styles: None,
            named: None,
            shared_budget: None,
            transparency: 0,
            own_transparency: 0,
            points: &points,
            thinned: &std::sync::atomic::AtomicUsize::new(0),
            max_points: MAX_DISPLAY_POINTS,
            prims: &prims,
            max_prims: MAX_DISPLAY_PRIMS,
            dashes: &dashes,
            max_dashes: MAX_DASH_ELEMENTS,
            loops: &loops,
            fade: None,
            ole_keys: Default::default(),
            bounds_context: None,
        };
        crate::viewports::contents(&mut b, &d, (cadcraft_doc::Handle(1), &view), area, &crate::Clip::Rect(area), 1.0);
        b.list.left_out
    };
    assert!(marked(false), "the model behind the viewport is left out");
    assert!(!marked(true), "a cancelled build stops the scan");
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
    // The same with the line drawn continuous (2 points), the clip outline (5) and the first
    // viewport's point filling the list exactly: the list is truncated by the dash budget alone,
    // which leaves nothing out, so the clipped viewport's point is still said to be left out.
    let exact = points(&build(&first, MAX_DISPLAY_POINTS, 100));
    let l = build(&first, exact, 100);
    assert!(l.truncated && l.undashed == 1 && !l.left_out && shown(&l) == 1, "{} {}", l.undashed, shown(&l));
    let l = build(&both, exact, 100);
    assert!(l.truncated && l.left_out && shown(&l) == 1, "{} {}", l.left_out, shown(&l));
}

/// A layout draws the first [`MAX_VIEWPORTS`](crate::MAX_VIEWPORTS) viewports only, and says so
/// when a later one would have drawn something (#4110).
#[test]
fn a_viewport_past_the_layout_limit_is_reported_as_left_out() {
    let paper = Space::Paper("Layout1".into());
    // `count` viewports on the layout; the last one is as asked: 1 hidden, 2 turned off, 3 turned
    // off and clipped (its clip boundary is a paper object of its own, so it has no border).
    let build_with = |count: usize, last: u8| {
        let mut d = Drawing::new_imperial();
        d.add(&Space::Model, Common::default(), point_at(5.0)).unwrap();
        let vertices = [(0.0, 0.0), (10.0, 0.0), (10.0, 10.0)].map(|(x, y)| PolyVertex::new(Vec2::new(x, y))).to_vec();
        let outline = cadcraft_doc::LwPolyline { vertices, closed: true, const_width: 0.0, elevation: 0.0, plinegen: false };
        let outline = d.add(&paper, Common::default(), EntityKind::LwPolyline(outline)).unwrap();
        for i in 0..count {
            let odd = if i + 1 == count { last } else { 0 };
            let mut view = vp(Vec2::new(5.0, 5.0), 10.0, 10.0, Vec2::new(5.0, 5.0), 10.0, 2);
            view.on = odd < 2;
            view.clip = (odd == 3).then_some(outline);
            d.add(&paper, Common { visible: odd != 1, ..Default::default() }, EntityKind::Viewport(view)).unwrap();
        }
        build_plot(&d, &paper, &Options::default())
    };
    let at = build_with(crate::MAX_VIEWPORTS, 0);
    assert!(!at.truncated && !at.left_out, "every viewport is drawn");
    let past = crate::MAX_VIEWPORTS + 1;
    for (last, lost, what) in [(0, true, "a viewport"), (1, false, "a hidden one"), (2, true, "its border"), (3, false, "nothing of its own")] {
        let l = build_with(past, last);
        assert_eq!((l.truncated, l.left_out), (lost, lost), "{what}");
    }
}

/// What a spent build leaves out is what would have been drawn: a model object that is hidden, on
/// a frozen layer or on a layer the viewport freezes is not (#4110). Checked after the block
/// budget is used up exactly, and after the point budget is.
#[test]
fn objects_that_are_not_drawn_anyway_are_not_left_out_by_a_spent_build() {
    let paper = Space::Paper("Layout1".into());
    // The model point is drawn (0), hidden (1), on a frozen layer (2), on a layer the viewport freezes (3) or hidden by HIDEOBJECTS (4).
    let layout = |variant: u8| {
        let mut d = Drawing::new_imperial();
        d.blocks.insert("B".into(), std::sync::Arc::new(cadcraft_doc::Block::new("B")));
        d.layers.push(cadcraft_doc::Layer { name: "Model".into(), ..Default::default() });
        let mut common = Common { layer: "Model".into(), ..Default::default() };
        match variant {
            1 => common.visible = false,
            2 => d.layer_mut("Model").unwrap().frozen = true,
            _ => {}
        }
        let point = d.add(&Space::Model, common, point_at(5.0)).unwrap();
        if variant == 4 {
            d.hidden_objects.insert(point);
        }
        let EntityKind::Insert(mut ins) = insert_of("B") else { panic!("an insert") };
        (ins.cols, ins.rows) = (10_000, u32::try_from(MAX_BLOCK_EXPANSION / 10_000).unwrap());
        d.add(&paper, Common::default(), EntityKind::Insert(ins)).unwrap();
        let mut v = vp(Vec2::new(5.0, 5.0), 20.0, 20.0, Vec2::new(5.0, 5.0), 20.0, 2);
        if variant == 3 {
            v.frozen_layers = vec!["Model".into()];
        }
        d.add(&paper, Common::default(), EntityKind::Viewport(v)).unwrap();
        d
    };
    for variant in 0..5u8 {
        let l = build(&layout(variant), &paper, &Options::default());
        assert!(l.expanded == MAX_BLOCK_EXPANSION, "variant {variant}: {} visits", l.expanded);
        assert_eq!(l.left_out, variant == 0, "block budget, variant {variant}");
    }
    // The point budget used up exactly by one line: a second object that is hidden is not left out.
    let model = |visible: bool| {
        let mut d = Drawing::new_imperial();
        for (y, visible) in [(0.0, true), (1.0, visible)] {
            let line = EntityKind::Line(cadcraft_doc::Line { a: Vec3::new(0.0, y, 0.0), b: Vec3::new(1.0, y, 0.0) });
            d.add(&Space::Model, Common { visible, ..Default::default() }, line).unwrap();
        }
        crate::pipeline::build_space_within(&d, &Space::Model, &Options::default(), false, 2, MAX_DISPLAY_PRIMS, MAX_DASH_ELEMENTS)
    };
    let (shown, hidden) = (model(true), model(false));
    assert!(shown.truncated && shown.left_out, "the second line is left out");
    assert!(!hidden.left_out, "a hidden second line is not");
}

/// Nor is one that the draw path skips whatever its layer: an annotative object hidden at the view's
/// scale (ANNOALLVISIBLE off), a record without proxy graphics or text while text is off (#4110).
/// Checked through a viewport after the block budget and in model space after the point budget.
#[test]
fn objects_skipped_whatever_their_layer_are_not_left_out_by_a_spent_build() {
    let paper = Space::Paper("Layout1".into());
    let text = |scale: Option<f64>| {
        let t = cadcraft_doc::Text {
            insert: Vec3::new(5.0, 5.0, 0.0),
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
        };
        let mut common = Common::default();
        common.anno_scales.extend(scale.map(|units| cadcraft_doc::AnnoScale::new("S", 1.0, units)));
        (common, EntityKind::Text(t))
    };
    let record = || {
        let unknown = cadcraft_doc::Unknown { dxf_type: "ACAD_PROXY_ENTITY".into(), tags: Vec::new(), graphics: Vec::new() };
        (Common::default(), EntityKind::Unknown(unknown))
    };
    // Whether the model object is said to be left out, through a 1:1 viewport and in model space.
    let left_out = |(common, kind): (Common, EntityKind), all_visible: bool, text_on: bool| {
        let opts = Options { text: text_on, ..Default::default() };
        let mut d = Drawing::new_imperial();
        d.header.set_i64("ANNOALLVISIBLE", i64::from(all_visible));
        d.blocks.insert("B".into(), std::sync::Arc::new(cadcraft_doc::Block::new("B")));
        let line = EntityKind::Line(cadcraft_doc::Line { a: Vec3::ZERO, b: Vec3::new(1.0, 0.0, 0.0) });
        d.add(&Space::Model, Common::default(), line).unwrap();
        d.add(&Space::Model, common, kind).unwrap();
        let EntityKind::Insert(mut ins) = insert_of("B") else { panic!("an insert") };
        (ins.cols, ins.rows) = (10_000, u32::try_from(MAX_BLOCK_EXPANSION / 10_000).unwrap());
        d.add(&paper, Common::default(), EntityKind::Insert(ins)).unwrap();
        // The window shows the object and not the line, which is left out either way.
        d.add(&paper, Common::default(), EntityKind::Viewport(vp(Vec2::new(5.0, 5.0), 4.0, 4.0, Vec2::new(5.0, 5.0), 4.0, 2))).unwrap();
        let through = build(&d, &paper, &opts);
        assert!(through.expanded == MAX_BLOCK_EXPANSION, "{} visits", through.expanded);
        let model = crate::pipeline::build_space_within(&d, &Space::Model, &opts, false, 2, MAX_DISPLAY_PRIMS, MAX_DASH_ELEMENTS);
        (through.left_out, model.left_out)
    };
    assert_eq!(left_out(text(None), false, true), (true, true), "plain text");
    assert_eq!(left_out(text(Some(1.0)), false, true), (true, true), "annotative text at the view's scale");
    assert_eq!(left_out(text(Some(2.0)), true, true), (true, true), "shown at its own scale by ANNOALLVISIBLE");
    assert_eq!(left_out(text(Some(2.0)), false, true), (false, false), "hidden at the view's scale");
    assert_eq!(left_out(record(), false, true), (false, false), "nothing to draw");
    assert_eq!(left_out(text(None), false, false), (false, false), "text off");
}

/// A block reference on a layer that is off still shows what its block has on other layers, so a
/// spent build that skips it left something out (#4110). One on a frozen layer shows nothing.
#[test]
fn a_skipped_reference_on_an_off_layer_counts_as_left_out() {
    let built = |frozen: bool| {
        // The first line is past the dash budget: drawn continuous, it fills the list exactly and
        // marks it, so the reference after it is skipped without being visited.
        let mut d = dashed_lines(&[]);
        for name in ["Off", "Tags"] {
            d.layers.push(cadcraft_doc::Layer { name: name.into(), ..Default::default() });
        }
        let off = d.layer_mut("Off").unwrap();
        (off.on, off.frozen) = (false, frozen);
        let line = |y: f64| EntityKind::Line(cadcraft_doc::Line { a: Vec3::new(0.0, y, 0.0), b: Vec3::new(1.0, y, 0.0) });
        let mut block = cadcraft_doc::Block::new("B");
        let mut tagged = cadcraft_doc::Entity::new(cadcraft_doc::Handle(1), line(1.0));
        tagged.common.layer = "Tags".into();
        block.entities.push(tagged);
        d.blocks.insert("B".into(), std::sync::Arc::new(block));
        let long = EntityKind::Line(cadcraft_doc::Line { a: Vec3::ZERO, b: Vec3::new(750.0, 0.0, 0.0) });
        d.add(&Space::Model, Common { linetype: "DASHED".into(), ..Default::default() }, long).unwrap();
        d.add(&Space::Model, Common { layer: "Off".into(), ..Default::default() }, insert_of("B")).unwrap();
        crate::pipeline::build_space_within(&d, &Space::Model, &Options::default(), false, 2, MAX_DISPLAY_PRIMS, 100)
    };
    let (off, frozen) = (built(false), built(true));
    assert_eq!((off.undashed, frozen.undashed), (1, 1));
    assert!(off.truncated && off.left_out, "its line on the layer that is on is not drawn");
    assert!(!frozen.left_out, "a frozen reference shows nothing");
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

#[test]
fn an_array_draws_its_attributes_at_every_copy() {
    // #4393: a 2 × 3 array of a turned block draws the visible attribute six times, each cut by its
    // own copy's clip, and the invisible one nowhere.
    let mut d = Drawing::new_imperial();
    d.header.set_i64("XCLIPFRAME", 0);
    d.blocks.insert("K".into(), std::sync::Arc::new(cadcraft_doc::Block::new("K")));
    let EntityKind::Insert(mut ins) = insert_of("K") else { panic!("an insert") };
    (ins.insert, ins.rotation) = (Vec3::new(100.0, 120.0, 0.0), 0.5);
    (ins.col_spacing, ins.row_spacing) = (20.0, 15.0);
    let mut a = attrib("V");
    a.text.insert = ins.insert;
    ins.attribs = vec![a.clone()];
    let hidden = cadcraft_doc::Attrib { invisible: true, ..a };
    let half = cadcraft_doc::ClipBoundary::new(vec![Vec2::new(-50.0, -50.0), Vec2::new(0.8, 50.0)]);
    let mut widths = Vec::new();
    for clip in [None, Some(half)] {
        let points = |rows, cols| {
            let mut d = d.clone();
            let mut ins = cadcraft_doc::Insert { rows, cols, clip: clip.clone(), ..ins.clone() };
            if rows > 1 {
                ins.attribs.push(hidden.clone());
            }
            d.add(&Space::Model, Common::default(), EntityKind::Insert(ins)).unwrap();
            let l = build(&d, &Space::Model, &Options::default());
            l.prims.iter().flat_map(|p| l.points(p).iter().copied()).collect::<Vec<Vec2>>()
        };
        let (one, all) = (points(1, 1), points(2, 3));
        assert!(!one.is_empty());
        widths.push(cadcraft_geom::Bounds2::from_points(one.iter().map(|p| p.rotate(-ins.rotation))).width());
        assert_eq!(all.len(), 6 * one.len());
        for (i, copy) in all.chunks(one.len()).enumerate() {
            let off = ins.copy_offset(i as u32 / 3, i as u32 % 3);
            assert!(copy.iter().zip(&one).all(|(p, q)| p.near(*q + off, 1e-6)), "copy {i}");
        }
    }
    assert!(widths[1] < widths[0], "the clip cuts the attribute: {widths:?}");
}

/// A build without text (a fence that asks for straight edges) spends nothing on the attributes of
/// an array, so what comes after it in a block is still reached.
#[test]
fn an_arrays_attributes_cost_nothing_without_text() {
    let expanded = |attribs: usize, text: bool| {
        let mut d = Drawing::new_imperial();
        d.blocks.insert("K".into(), std::sync::Arc::new(cadcraft_doc::Block::new("K")));
        let EntityKind::Insert(mut ins) = insert_of("K") else { panic!("an insert") };
        (ins.rows, ins.cols, ins.attribs) = (4, 5, vec![attrib("V"); attribs]);
        d.add(&Space::Model, Common::default(), EntityKind::Insert(ins)).unwrap();
        build(&d, &Space::Model, &Options { text, ..Options::default() }).expanded
    };
    assert_eq!(expanded(3, false), expanded(0, false));
    assert!(expanded(3, true) > expanded(0, true));
}

/// A block of `objects` placed by a reference at the origin, and that reference.
fn block_drawing(objects: Vec<EntityKind>) -> (Drawing, Entity) {
    let mut d = Drawing::new_metric();
    let mut blk = cadcraft_doc::Block::new("NEAR");
    for (i, kind) in objects.into_iter().enumerate() {
        blk.entities.push(Entity::new(cadcraft_doc::Handle(1_000 + i as u64), kind));
    }
    d.blocks.insert("NEAR".into(), std::sync::Arc::new(blk));
    let h = d.add(&Space::Model, Common::default(), EntityKind::Insert(cadcraft_doc::Insert { block: "NEAR".into(), ..Default::default() })).unwrap();
    let e = d.model.get(h).unwrap().as_ref().clone();
    (d, e)
}

/// Every point a display list draws (polyline points and triangle corners).
fn drawn_points(list: &DisplayList) -> Vec<Vec2> {
    list.prims.iter().flat_map(|p| list.points(p).iter().copied()).collect()
}

fn near(d: &Drawing, e: &Entity, win: Bounds2, kept: &mut BlockBoxes) -> DisplayList {
    build_entities_near(d, std::iter::once(e), &Options { linetypes: false, ..Default::default() }, &[], win, kept)
}

/// A polyline with width in a block is left out of a build near a point it doesn't reach (it
/// was drawn whole, wherever it lay), and drawn where it does, its mitred corner included: the
/// tip of a sharp corner lies past the box of its band.
#[test]
fn a_build_near_a_point_culls_wide_polylines_by_their_mitred_corners() {
    // A turn of 39 degrees: the miter reaches three half widths past the corner, inside the limit.
    let turn = 39f64.to_radians();
    let vertices = [Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0), Vec2::new(10.0 - 10.0 * turn.cos(), 10.0 * turn.sin())]
        .map(|p| PolyVertex { p, ..Default::default() })
        .to_vec();
    let wide = EntityKind::LwPolyline(cadcraft_doc::LwPolyline { vertices, closed: false, const_width: 1.0, elevation: 0.0, plinegen: false });
    let (d, e) = block_drawing(vec![wide]);
    let whole = build_entities_in_viewport(&d, std::iter::once(&e), &Options { linetypes: false, ..Default::default() }, &[]);
    let tip = drawn_points(&whole).into_iter().max_by(|a, b| a.x.total_cmp(&b.x)).unwrap();
    assert!(tip.x > 10.6, "the corner's tip ({tip:?}) lies past the band's box");
    let mut kept = BlockBoxes::default();
    let at_tip = Bounds2::new(tip, tip).expand(0.05);
    assert!(drawn_points(&near(&d, &e, at_tip, &mut kept)).iter().any(|p| at_tip.contains(*p)), "the tip is drawn near it");
    let far = Bounds2::new(Vec2::new(50.0, 50.0), Vec2::new(50.0, 50.0)).expand(1.0);
    assert!(near(&d, &e, far, &mut kept).prims.is_empty(), "nothing is drawn far from the polyline");
}

/// A text in a block is left out of a build near a point it doesn't reach (laying it out again
/// on every move of the cursor cost a pick 30 ms) and drawn near it: its box is measured once,
/// by drawing it, and kept ([`BlockBoxes`]).
#[test]
fn a_build_near_a_point_culls_text_in_a_block_by_what_it_draws() {
    let text = EntityKind::Text(cadcraft_doc::Text {
        insert: Vec3::new(100.0, 100.0, 0.0),
        align_pt: None,
        height: 5.0,
        value: "FAR AWAY".into(),
        rotation: 0.0,
        width_factor: 1.0,
        oblique: 0.0,
        style: "Standard".into(),
        halign: cadcraft_doc::HAlign::Left,
        valign: cadcraft_doc::VAlign::Baseline,
        backwards: false,
        upside_down: false,
    });
    let line = EntityKind::Line(cadcraft_doc::Line { a: Vec3::ZERO, b: Vec3::new(10.0, 0.0, 0.0) });
    let (d, e) = block_drawing(vec![line, text]);
    let mut kept = BlockBoxes::default();
    let at_line = Bounds2::new(Vec2::new(5.0, 0.0), Vec2::new(5.0, 0.0)).expand(1.0);
    let list = near(&d, &e, at_line, &mut kept);
    assert!(drawn_points(&list).iter().all(|p| p.x <= 10.0 && p.y.abs() < 1e-9), "only the line is drawn near it, not the text");
    let whole = build_entities_in_viewport(&d, std::iter::once(&e), &Options { linetypes: false, ..Default::default() }, &[]);
    let on_text = drawn_points(&whole).into_iter().find(|p| p.x > 50.0).expect("the text draws");
    let at_text = Bounds2::new(on_text, on_text).expand(0.5);
    assert!(drawn_points(&near(&d, &e, at_text, &mut kept)).iter().any(|p| at_text.contains(*p)), "the text is drawn near it");
}

/// Underlined TrueType text in a block is measured by its filled letters and not by its underline
/// alone (the only stroke it draws): the top of a letter is drawn in a build near it.
#[test]
fn a_build_near_a_point_keeps_the_letters_of_underlined_truetype_text() {
    let styled = text_doc(fixture_font(), "%%uOOOO");
    let text = styled.model.iter().next().unwrap().kind.clone();
    let (mut d, e) = block_drawing(vec![text]);
    d.text_styles = styled.text_styles.clone();
    let whole = build_entities_in_viewport(&d, std::iter::once(&e), &Options { linetypes: false, ..Default::default() }, &[]);
    assert!(whole.prims.iter().any(|p| p.kind == Kind::Polyline), "an underline");
    let top = drawn_points(&whole).into_iter().max_by(|a, b| a.y.total_cmp(&b.y)).unwrap();
    let at_top = Bounds2::new(top, top).expand(0.02);
    let mut kept = BlockBoxes::default();
    assert!(near(&d, &e, at_top, &mut kept).prims.iter().any(|p| p.kind == Kind::Tris), "the letter is drawn near its top");
    let far = Bounds2::new(top + Vec2::new(50.0, 50.0), top + Vec2::new(50.0, 50.0)).expand(1.0);
    assert!(near(&d, &e, far, &mut kept).prims.is_empty(), "and nothing far from the text");
}

/// [`DisplayList::fill_boundary_near`] is [`DisplayList::fill_boundary`] inside the window: the
/// outline of a wide polyline of many vertices measures the same from each point near it.
#[test]
fn fill_boundary_near_a_window_is_the_whole_boundary_there() {
    let vertices = (0..400).map(|i| PolyVertex { p: Vec2::new(i as f64, if i % 2 == 0 { 0.0 } else { 3.0 }), ..Default::default() }).collect();
    let wide = EntityKind::LwPolyline(cadcraft_doc::LwPolyline { vertices, closed: false, const_width: 0.8, elevation: 0.0, plinegen: false });
    let (d, e) = block_drawing(vec![wide]);
    let list = build_entities_in_viewport(&d, std::iter::once(&e), &Options { linetypes: false, ..Default::default() }, &[]);
    let fill = list.prims.iter().find(|p| p.kind == Kind::Tris).expect("a fill");
    let dist = |outlines: &[Vec<Vec2>], p: Vec2| {
        outlines.iter().flat_map(|o| o.windows(2).map(move |w| cadcraft_geom::Line::new(w[0], w[1]).dist(p))).fold(f64::INFINITY, f64::min)
    };
    let whole = list.fill_boundary(fill);
    let reach = 0.75;
    for i in 0..60 {
        for j in 0..12 {
            let p = Vec2::new(150.0 + i as f64 * 0.37, -1.0 + j as f64 * 0.43);
            let win = Bounds2::new(p, p).expand(reach);
            let (a, b) = (dist(&whole, p), dist(&list.fill_boundary_near(fill, &win), p));
            if a <= reach {
                assert!((a - b).abs() < 1e-9, "at {p:?}: {a} whole, {b} near");
            } else {
                assert!(b > reach, "at {p:?}: {b} near, past the reach of {a} whole");
            }
        }
    }
}

/// A line in a block whose linetype has text is drawn near that text, past the box of the line,
/// when the build lays linetypes out: such a build doesn't leave objects out by their boxes alone.
#[test]
fn a_build_near_a_point_keeps_a_line_whose_linetype_text_reaches_it() {
    let line = EntityKind::Line(cadcraft_doc::Line { a: Vec3::ZERO, b: Vec3::new(100.0, 0.0, 0.0) });
    let (mut d, e) = block_drawing(Vec::new());
    d.linetypes.push(gas_text_linetype());
    let mut blk = cadcraft_doc::Block::new("NEAR");
    blk.entities.push(block_entity(1_000, Common { linetype: "GAS".into(), ..Default::default() }, line));
    d.blocks.insert("NEAR".into(), std::sync::Arc::new(blk));
    let opts = Options::default();
    let whole = build_entities_in_viewport(&d, std::iter::once(&e), &opts, &[]);
    let top = drawn_points(&whole).into_iter().max_by(|a, b| a.y.total_cmp(&b.y)).unwrap();
    assert!(top.y > 0.1, "the linetype's text rises above the line ({top:?})");
    let win = Bounds2::new(top, top).expand(0.01);
    let mut kept = BlockBoxes::default();
    let list = build_entities_near(&d, std::iter::once(&e), &opts, &[], win, &mut kept);
    assert!(drawn_points(&list).iter().any(|p| win.contains(*p)), "the text is drawn near its top");
    assert!(near(&d, &e, win, &mut kept).prims.is_empty(), "a build without linetypes leaves the line out");
}

/// Far from the origin the window mapped back into the block is rounded by more than the window's
/// size: what a whole build draws in it is still drawn in a build near it.
#[test]
fn a_build_near_a_point_allows_for_rounding_far_from_the_origin() {
    let at = |i: usize| 1e15 + i as f64 * 0.125;
    let lines = (0..64).map(|i| EntityKind::Line(cadcraft_doc::Line { a: Vec3::new(at(i), 0.0, 0.0), b: Vec3::new(at(i), 1.0, 0.0) })).collect();
    let (d, mut e) = block_drawing(lines);
    for (scale, rotation) in [(Vec3::new(0.3, 0.3, 1.0), 0.0), (Vec3::new(0.3, 0.7, 1.0), 0.0), (Vec3::new(0.3, 0.7, 1.0), 0.4)] {
        let back = Vec2::new(-1e15 * scale.x, 0.0).rotate(rotation);
        e.kind = EntityKind::Insert(cadcraft_doc::Insert {
            block: "NEAR".into(),
            insert: Vec3::new(back.x, back.y, 0.0),
            scale,
            rotation,
            ..Default::default()
        });
        let whole = drawn_points(&build_entities_in_viewport(&d, std::iter::once(&e), &Options { linetypes: false, ..Default::default() }, &[]));
        assert_eq!(whole.len(), 128);
        let mut kept = BlockBoxes::default();
        for p in whole {
            let win = Bounds2::new(p, p).expand(1e-3);
            assert!(drawn_points(&near(&d, &e, win, &mut kept)).contains(&p), "scale {scale:?}, rotation {rotation}: {p:?} is left out");
        }
    }
}

/// A build visits only the objects near the point, in every copy of an array, and only those are
/// charged to the expansion budget: not the measuring of the block, which would leave too little
/// of it to draw a block of millions. A cancelled build measures nothing.
#[test]
fn a_build_near_a_point_visits_only_the_objects_there() {
    let line = |x: f64| EntityKind::Line(cadcraft_doc::Line { a: Vec3::new(x, 0.0, 0.0), b: Vec3::new(x, 1.0, 0.0) });
    let (d, mut e) = block_drawing((0..5_000).map(|i| line(i as f64)).collect());
    let EntityKind::Insert(ins) = &mut e.kind else { panic!("a reference") };
    (ins.rows, ins.row_spacing) = (20, 10.0);
    let win = Bounds2::new(Vec2::new(3_210.0, 50.5), Vec2::new(3_210.0, 50.5)).expand(0.25);
    let mut kept = BlockBoxes::default();
    let cancelled = Options { cancel: Some(std::sync::Arc::new(true.into())), ..Default::default() };
    let _ = build_entities_near(&d, std::iter::once(&e), &cancelled, &[], win, &mut kept);
    assert_eq!(kept.bytes(), 0, "a cancelled build measures nothing");
    let first = near(&d, &e, win, &mut kept);
    assert!(first.expanded <= 40, "measuring the block isn't charged ({})", first.expanded);
    assert!(kept.bytes() > 5_000 * 70, "what is kept is counted ({})", kept.bytes());
    let next = near(&d, &e, win, &mut kept);
    assert!(next.expanded <= 40, "a copy visits only what is near ({})", next.expanded);
    for list in [first, next] {
        assert_eq!(drawn_points(&list), [Vec2::new(3_210.0, 50.0), Vec2::new(3_210.0, 51.0)]);
    }
}

/// Near a point only the copies of an array whose attribute reaches it draw it: drawing it on each
/// of 30,000 copies made every move of the cursor over the array ten times slower.
#[test]
fn a_build_near_a_point_draws_the_attributes_of_the_copies_there() {
    let (d, mut e) = block_drawing(Vec::new());
    let EntityKind::Insert(ins) = &mut e.kind else { panic!("a reference") };
    ins.attribs.push(attrib("TAG"));
    let mut kept = BlockBoxes::default();
    let everywhere = Bounds2::new(Vec2::ZERO, Vec2::ZERO).expand(1e6);
    let one = drawn_points(&near(&d, &e, everywhere, &mut kept));
    assert!(!one.is_empty(), "the attribute is drawn");
    let at = Bounds2::from_points(one.iter().copied());
    let EntityKind::Insert(ins) = &mut e.kind else { panic!("a reference") };
    (ins.rows, ins.cols, ins.row_spacing, ins.col_spacing) = (20, 30, 1_000.0, 1_000.0);
    ins.rotation = 0.5;
    let ins = ins.clone();
    for (row, col) in [(0, 0), (0, 1), (7, 11), (19, 29)] {
        let off = ins.copy_offset(row, col);
        let win = Bounds2::new(at.min + off, at.max + off);
        let there = drawn_points(&near(&d, &e, win, &mut kept));
        assert_eq!(there.iter().filter(|p| win.contains(**p)).count(), one.len(), "copy {row}, {col} is drawn whole");
        assert_eq!(there.len(), one.len(), "and no other ({row}, {col})");
    }
}

/// A drawing with a 20 by 30 array of a block with one attribute in a filled font, and the box
/// its first copy's label fills.
fn filled_label_array() -> (Drawing, Entity, Bounds2) {
    let (mut d, mut e) = block_drawing(Vec::new());
    d.text_styles.iter_mut().for_each(|s| s.font = fixture_font().into());
    let EntityKind::Insert(ins) = &mut e.kind else { panic!("a reference") };
    let mut label = attrib("TAG");
    label.text.value = "OO".into();
    ins.attribs.push(label);
    let one = build_entities(&d, std::iter::once(&e), &Options::default());
    let at = Bounds2::from_points(drawn_points(&one));
    let EntityKind::Insert(ins) = &mut e.kind else { panic!("a reference") };
    (ins.rows, ins.cols, ins.row_spacing, ins.col_spacing) = (20, 30, 1_000.0, 1_000.0);
    d.model.replace(e.clone());
    (d, e, at)
}

/// Filled glyphs outside the area being looked at are left out, so what the first copy of an
/// array draws says nothing about where the labels of the others are, nor does a part of it: the
/// labels of a copy in that area are drawn, near a point and through a layout viewport.
#[test]
fn a_filled_label_of_a_further_copy_is_drawn_where_the_first_is_out_of_view() {
    let (d, e, at) = filled_label_array();
    let EntityKind::Insert(ins) = &e.kind else { panic!("a reference") };
    let ins = ins.clone();
    let inside = |list: &DisplayList, win: &Bounds2| drawn_points(list).into_iter().filter(|p| win.contains(*p)).count();
    for (row, col) in [(0, 0), (0, 1), (7, 11), (19, 29)] {
        let off = ins.copy_offset(row, col);
        let win = Bounds2::new(at.min + off, at.max + off).expand(0.01);
        let opts = Options { linetypes: false, view: Some(win), ..Default::default() };
        let there = build_entities_near(&d, std::iter::once(&e), &opts, &[], win, &mut BlockBoxes::default());
        let drawn = inside(&there, &win);
        assert!(drawn > 0, "copy {row}, {col} is drawn near it");
        assert_eq!(drawn, drawn_points(&there).len(), "and no other ({row}, {col})");

        // The same copy in the middle of a viewport at 1:1, the area looked at just round it.
        let mut d = d.clone();
        let paper = Space::Paper("Layout1".into());
        let middle = (win.min + win.max) * 0.5;
        d.add(&paper, Common::default(), EntityKind::Viewport(vp(Vec2::ZERO, 40.0, 40.0, middle, 40.0, 2))).unwrap();
        let sheet = Bounds2::new(win.min - middle, win.max - middle);
        let shown = build(&d, &paper, &Options { view: Some(sheet), ..Default::default() });
        assert_eq!(inside(&shown, &sheet), drawn, "copy {row}, {col} is drawn through the viewport");
    }
}

/// The area looked at can reach the end of the first copy's label only: the others are still
/// known by the whole label.
#[test]
fn a_filled_label_is_drawn_whole_where_only_a_part_of_the_first_is_in_view() {
    let (d, mut e, at) = filled_label_array();
    let EntityKind::Insert(ins) = &mut e.kind else { panic!("a reference") };
    // The second copy starts where the first ends, so the start of its label is what the area
    // reaches, together with the end of the first.
    (ins.rows, ins.cols, ins.col_spacing) = (1, 2, at.width());
    let seam = Vec2::new(at.max.x, (at.min.y + at.max.y) * 0.5);
    let win = Bounds2::new(seam, seam).expand(at.width() * 0.1);
    let opts = Options { linetypes: false, view: Some(win), ..Default::default() };
    let there = drawn_points(&build_entities_near(&d, std::iter::once(&e), &opts, &[], win, &mut BlockBoxes::default()));
    assert!(there.iter().any(|p| p.x < seam.x - at.width() * 0.05), "the end of the first is drawn");
    assert!(there.iter().any(|p| p.x > seam.x + at.width() * 0.05), "and the start of the second");
}

/// `count` blocks of a thousand lines each, named by their number, with a reference to each.
fn block_refs(count: usize) -> (Drawing, Vec<Entity>) {
    let mut d = Drawing::new_metric();
    let mut refs = Vec::new();
    for b in 0..count {
        let name = format!("B{b}");
        let mut blk = cadcraft_doc::Block::new(&name);
        for i in 0..1_000 {
            let (h, x) = (10_000 * (b as u64 + 1) + i, i as f64);
            let line = EntityKind::Line(cadcraft_doc::Line { a: Vec3::new(x, 0.0, 0.0), b: Vec3::new(x, 1.0, 0.0) });
            blk.entities.push(Entity::new(cadcraft_doc::Handle(h), line));
        }
        d.blocks.insert(name.clone(), std::sync::Arc::new(blk));
        let h = d.add(&Space::Model, Common::default(), insert_of(&name)).unwrap();
        refs.push(d.model.get(h).unwrap().as_ref().clone());
    }
    (d, refs)
}

/// Past its limit a set of block boxes lets go of the blocks no longer used, not of those that
/// picks go on using by turns: each would be measured again every time. Past the limit for all of
/// them the longest unused goes first.
#[test]
fn block_boxes_let_go_of_blocks_no_longer_used() {
    let (d, refs) = block_refs(3);
    let win = Bounds2::new(Vec2::new(500.0, 0.5), Vec2::new(500.0, 0.5)).expand(0.25);
    let mut kept = BlockBoxes::default();
    // Builds near a block of each letter, and how many of the three blocks are kept after.
    let one = {
        let mut kept = BlockBoxes::default();
        assert_eq!(near(&d, &refs[0], win, &mut kept).prims.len(), 1);
        kept.bytes()
    };
    // Each string is one pick, testing the blocks of its letters in turn.
    let mut pick = |order: &str, idle: usize, max: usize| {
        kept.begin_pick();
        for c in order.bytes() {
            assert_eq!(near(&d, &refs[usize::from(c - b'A')], win, &mut kept).prims.len(), 1);
            kept.trim(idle, max);
        }
        kept.bytes() / one
    };
    for _ in 0..3 {
        assert_eq!(pick("AB", one, 3 * one), 2, "both are in use, past the idle limit");
    }
    assert_eq!(pick("C", one, 3 * one), 3, "so are all three, the pick before counting too");
    assert_eq!(pick("C", one, 3 * one), 1, "the two left alone are let go");
    assert_eq!(pick("ABC", 3 * one, 3 * one), 3, "none goes within the idle limit");
    for _ in 0..20 {
        assert_eq!(pick("C", 3 * one, 3 * one), 3, "however long it is left alone");
    }
    assert_eq!(pick("A", one, 2 * one), 2, "past the limit for all, one goes though in use");
    assert_eq!(pick("A", 0, 0), 0, "and one that is too large alone");
}

/// A pick that tests more blocks than any fixed number of builds spares all of them: they are
/// used by every pick, and measuring them again on each move is what the set is kept to avoid.
#[test]
fn block_boxes_keep_every_block_one_pick_tests() {
    let (d, refs) = block_refs(40);
    let win = Bounds2::new(Vec2::new(500.0, 0.5), Vec2::new(500.0, 0.5)).expand(0.25);
    let mut kept = BlockBoxes::default();
    let one = {
        let mut kept = BlockBoxes::default();
        assert_eq!(near(&d, &refs[0], win, &mut kept).prims.len(), 1);
        kept.bytes()
    };
    let mut grew = Vec::new();
    for _ in 0..4 {
        kept.begin_pick();
        for r in &refs {
            assert_eq!(near(&d, r, win, &mut kept).prims.len(), 1);
            kept.trim(one, 100 * one);
        }
        grew.push(kept.bytes() / one);
    }
    assert_eq!(grew, [40; 4], "all are kept, past the idle limit");
    // Picks that leave them alone let them go, the longest unused first.
    for _ in 0..2 {
        kept.begin_pick();
        near(&d, &refs[0], win, &mut kept);
        kept.trim(one, 100 * one);
    }
    assert_eq!(kept.bytes() / one, 1);
}

/// A screen build for a window leaves out what lies away from it (on one thread and
/// on all cores), keeps what crosses it, and a build with no window draws everything. A plot over a
/// window leaves out the same lines (see `window_plot_builds_only_what_reaches_the_window`).
#[test]
fn a_screen_build_leaves_out_what_is_off_the_window() {
    use cadcraft_geom::Bounds2;
    let mut d = Drawing::new_imperial();
    let line = |x: f64| EntityKind::Line(cadcraft_doc::Line { a: Vec3::new(x, 0.0, 0.0), b: Vec3::new(x + 1.0, 1.0, 0.0) });
    // 600 lines (enough for the parallel path) from x = 0 to x = 5990, one crossing the window's edge.
    for i in 0..600 {
        d.add(&Space::Model, Common::default(), line(f64::from(i) * 10.0)).unwrap();
    }
    let window = Bounds2::new(Vec2::new(-5.0, -5.0), Vec2::new(100.5, 5.0));
    let screen = build(&d, &Space::Model, &Options { view: Some(window), ..Default::default() });
    assert_eq!(screen.prims.len(), 11, "the lines at x = 0..100 (the one at 100 crosses the edge)");
    assert_eq!(build(&d, &Space::Model, &Options::default()).prims.len(), 600);
    assert_eq!(build_plot(&d, &Space::Model, &Options { view: Some(window), ..Default::default() }).prims.len(), 11);
    assert_eq!(build_plot(&d, &Space::Model, &Options::default()).prims.len(), 600);
    // One thread (few entities): the same rule.
    let mut small = Drawing::new_imperial();
    for x in [0.0, 50.0, 5000.0] {
        small.add(&Space::Model, Common::default(), line(x)).unwrap();
    }
    assert_eq!(build(&small, &Space::Model, &Options { view: Some(window), ..Default::default() }).prims.len(), 2);
}

/// Bounds kept from the previous build are reused only for the same entities: a
/// drawing changed between builds (an object added in the window, one moved into it) shows it.
#[test]
fn bounds_kept_between_builds_follow_edits() {
    use cadcraft_geom::Bounds2;
    let line = |x: f64| EntityKind::Line(cadcraft_doc::Line { a: Vec3::new(x, 0.0, 0.0), b: Vec3::new(x + 1.0, 1.0, 0.0) });
    let window = Some(Bounds2::new(Vec2::new(-5.0, -5.0), Vec2::new(20.0, 5.0)));
    let mut d = Drawing::new_imperial();
    let far = d.add(&Space::Model, Common::default(), line(1000.0)).unwrap();
    d.add(&Space::Model, Common::default(), line(0.0)).unwrap();
    assert_eq!(build(&d, &Space::Model, &Options { view: window, ..Default::default() }).prims.len(), 1);
    let mut added = d.clone();
    added.add(&Space::Model, Common::default(), line(10.0)).unwrap();
    assert_eq!(build(&added, &Space::Model, &Options { view: window, ..Default::default() }).prims.len(), 2);
    // The far line moved into the window: a new entity value under the same handle.
    let mut moved = added.clone();
    assert!(moved.model.modify(far, |e| e.kind = line(5.0)));
    assert_eq!(build(&moved, &Space::Model, &Options { view: window, ..Default::default() }).prims.len(), 3);
}

/// A large block draws on screen only its entities near the build window (through
/// the reference's transform), and so does a plot over a window; with no window the whole block.
#[test]
fn a_large_block_draws_only_what_is_near_the_window() {
    use cadcraft_geom::Bounds2;
    let mut d = Drawing::new_imperial();
    let mut blk = cadcraft_doc::Block::new("SITE");
    for i in 0..200u64 {
        let x = i as f64 * 10.0;
        let line = EntityKind::Line(cadcraft_doc::Line { a: Vec3::new(x, 0.0, 0.0), b: Vec3::new(x + 1.0, 1.0, 0.0) });
        blk.entities.push(cadcraft_doc::Entity::new(cadcraft_doc::Handle(i + 1), line));
    }
    d.blocks.insert("SITE".into(), std::sync::Arc::new(blk));
    // Inserted at x = 1000, scaled 2: block line i lies at x = 1000 + 20 i.
    let ins = cadcraft_doc::Insert {
        block: "SITE".into(),
        insert: Vec3::new(1000.0, 0.0, 0.0),
        scale: Vec3::new(2.0, 2.0, 1.0),
        rotation: 0.0,
        attribs: vec![],
        cols: 1,
        rows: 1,
        col_spacing: 0.0,
        row_spacing: 0.0,
        clip: None,
    };
    d.add(&Space::Model, Common::default(), EntityKind::Insert(ins)).unwrap();
    // World x 990..1105 holds block lines 0..=5 (the one at 1100 reaches 1102).
    let window = Some(Bounds2::new(Vec2::new(990.0, -5.0), Vec2::new(1105.0, 5.0)));
    assert_eq!(build(&d, &Space::Model, &Options { view: window, ..Default::default() }).prims.len(), 6);
    assert_eq!(build(&d, &Space::Model, &Options::default()).prims.len(), 200);
    assert_eq!(build_plot(&d, &Space::Model, &Options { view: window, ..Default::default() }).prims.len(), 6);
    assert_eq!(build_plot(&d, &Space::Model, &Options::default()).prims.len(), 200);
}

/// A block's grid finds exactly the entities near an area, also when the block is
/// one long thin row (every entity as tall as the whole block) and for entities far longer than a
/// cell, and keeps block order.
#[test]
fn a_block_grid_finds_the_entities_near_an_area() {
    use cadcraft_geom::Bounds2;
    let d = Drawing::new_imperial();
    let mut blk = cadcraft_doc::Block::new("ROW");
    for i in 0..5000u64 {
        let x = i as f64 * 10.0;
        let line = EntityKind::Line(cadcraft_doc::Line { a: Vec3::new(x, 0.0, 0.0), b: Vec3::new(x + 5.0, 0.0, 0.0) });
        blk.entities.push(cadcraft_doc::Entity::new(cadcraft_doc::Handle(i + 1), line));
    }
    // One line along the whole row.
    let long = EntityKind::Line(cadcraft_doc::Line { a: Vec3::new(0.0, 0.0, 0.0), b: Vec3::new(50_000.0, 0.0, 0.0) });
    blk.entities.push(cadcraft_doc::Entity::new(cadcraft_doc::Handle(9999), long));
    let blk = std::sync::Arc::new(blk);
    let ix = block_grid(&d, &blk);
    let near = ix.near(&Bounds2::new(Vec2::new(49_985.0, -1.0), Vec2::new(49_996.0, 1.0)));
    assert_eq!(near, vec![4998, 4999, 5000], "the last two short lines and the long one, in block order");
    assert!(ix.near(&Bounds2::new(Vec2::new(0.0, 10_000.0), Vec2::new(10.0, 10_010.0))).is_empty(), "nothing far off the row");
}

/// A large block's index is not reused after a block it references changes: what the
/// nested block gained away from its old extents is drawn in the window.
#[test]
fn a_large_block_shows_what_an_edited_nested_block_gained() {
    use cadcraft_geom::Bounds2;
    let line = |x: f64, y: f64| EntityKind::Line(cadcraft_doc::Line { a: Vec3::new(x, y, 0.0), b: Vec3::new(x + 1.0, y + 1.0, 0.0) });
    let insert = |name: &str, y: f64| {
        EntityKind::Insert(cadcraft_doc::Insert {
            block: name.into(),
            insert: Vec3::new(0.0, y, 0.0),
            scale: Vec3::new(1.0, 1.0, 1.0),
            rotation: 0.0,
            attribs: vec![],
            cols: 1,
            rows: 1,
            col_spacing: 0.0,
            row_spacing: 0.0,
            clip: None,
        })
    };
    let mut d = Drawing::new_imperial();
    let mut sub = cadcraft_doc::Block::new("SUB");
    sub.entities.push(cadcraft_doc::Entity::new(cadcraft_doc::Handle(1), line(0.0, 0.0)));
    d.blocks.insert("SUB".into(), std::sync::Arc::new(sub));
    // SITE: 100 lines along y = 0 and, at y = 100, a reference to SUB.
    let mut site = cadcraft_doc::Block::new("SITE");
    for i in 0..100u64 {
        site.entities.push(cadcraft_doc::Entity::new(cadcraft_doc::Handle(i + 10), line(i as f64 * 10.0, 0.0)));
    }
    site.entities.push(cadcraft_doc::Entity::new(cadcraft_doc::Handle(500), insert("SUB", 100.0)));
    d.blocks.insert("SITE".into(), std::sync::Arc::new(site));
    d.add(&Space::Model, Common::default(), insert("SITE", 0.0)).unwrap();
    let window = Some(Bounds2::new(Vec2::new(395.0, 95.0), Vec2::new(420.0, 110.0)));
    assert_eq!(build(&d, &Space::Model, &Options { view: window, ..Default::default() }).prims.len(), 0);
    // SUB now holds a line at x = 400: inside the window, far from SUB's old extents.
    let mut edited = d.clone();
    let mut sub = cadcraft_doc::Block::new("SUB");
    sub.entities.push(cadcraft_doc::Entity::new(cadcraft_doc::Handle(1), line(400.0, 0.0)));
    edited.blocks.insert("SUB".into(), std::sync::Arc::new(sub));
    assert_eq!(build(&edited, &Space::Model, &Options { view: window, ..Default::default() }).prims.len(), 1);
}

/// Bounds kept between builds depend on the content of the dimension and text styles,
/// not only on how many there are.
#[test]
fn bounds_kept_between_builds_follow_style_edits() {
    let d = Drawing::new_imperial();
    let before = crate::pipeline::bounds_context(&d);
    let mut dims = d.clone();
    if let Some(s) = dims.dim_styles.first_mut() {
        s.text_height *= 2.0;
    }
    assert_ne!(crate::pipeline::bounds_context(&dims), before, "a dimension style edit");
    let mut texts = d.clone();
    if let Some(s) = texts.text_styles.first_mut() {
        s.height += 1.0;
    }
    assert_ne!(crate::pipeline::bounds_context(&texts), before, "a text style edit");
    assert_eq!(crate::pipeline::bounds_context(&d.clone()), before, "an unchanged copy");
}

/// #2692 review: an MTEXT's box counts its paragraphs, not the lines wrapped at its width, so a
/// long wrapped note zoomed onto its lower half is still drawn, at top level and inside a large
/// block; so is an XLINE inside a large block whose other entities are far from the window.
#[test]
fn a_screen_build_keeps_what_its_estimated_bounds_would_leave_out() {
    use cadcraft_geom::Bounds2;
    let note = || {
        EntityKind::MText(cadcraft_doc::MText {
            insert: Vec3::ZERO,
            height: 2.5,
            width: 100.0,
            attach: 1,
            rotation: 0.0,
            style: "Standard".into(),
            contents: "word ".repeat(600),
            line_spacing: 1.0,
            line_spacing_exact: false,
            columns: None,
            background: None,
        })
    };
    // Well below the first paragraph's box, inside the wrapped text.
    let window = Some(Bounds2::new(Vec2::new(0.0, -150.0), Vec2::new(100.0, -120.0)));
    let mut d = Drawing::new_imperial();
    d.add(&Space::Model, Common::default(), note()).unwrap();
    let whole = build(&d, &Space::Model, &Options::default()).prims.len();
    assert!(whole > 0, "the note draws");
    assert_eq!(build(&d, &Space::Model, &Options { view: window, ..Default::default() }).prims.len(), whole, "top level");
    // Inside a large block: 100 short lines far from the window, the note and an XLINE.
    let mut blk = cadcraft_doc::Block::new("NOTES");
    for i in 0..100u64 {
        let x = 10_000.0 + i as f64 * 10.0;
        let line = EntityKind::Line(cadcraft_doc::Line { a: Vec3::new(x, 0.0, 0.0), b: Vec3::new(x + 1.0, 1.0, 0.0) });
        blk.entities.push(cadcraft_doc::Entity::new(cadcraft_doc::Handle(i + 1), line));
    }
    blk.entities.push(cadcraft_doc::Entity::new(cadcraft_doc::Handle(500), note()));
    let xline = EntityKind::XLine(cadcraft_doc::RayLine { base: Vec3::new(10_000.0, -135.0, 0.0), dir: Vec3::new(1.0, 0.0, 0.0) });
    blk.entities.push(cadcraft_doc::Entity::new(cadcraft_doc::Handle(501), xline));
    let mut b = Drawing::new_imperial();
    b.blocks.insert("NOTES".into(), std::sync::Arc::new(blk));
    let ins = cadcraft_doc::Insert {
        block: "NOTES".into(),
        insert: Vec3::ZERO,
        scale: Vec3::new(1.0, 1.0, 1.0),
        rotation: 0.0,
        attribs: vec![],
        cols: 1,
        rows: 1,
        col_spacing: 0.0,
        row_spacing: 0.0,
        clip: None,
    };
    b.add(&Space::Model, Common::default(), EntityKind::Insert(ins)).unwrap();
    let drawn = build(&b, &Space::Model, &Options { view: window, ..Default::default() }).prims.len();
    let lines_left_out = build(&b, &Space::Model, &Options::default()).prims.len() - drawn;
    assert_eq!(lines_left_out, 100, "only the far lines are left out; the note and the XLINE are drawn");
}

/// #2692 review: a multileader's text and a multiline attribute are measured like MTEXT (by
/// paragraphs) but drawn wrapped, so zoomed onto the lower part of a long note they are still
/// drawn, at top level and inside a large block.
#[test]
fn a_screen_build_keeps_wrapped_multileader_text_and_multiline_attributes() {
    use cadcraft_geom::Bounds2;
    let note = || cadcraft_doc::MText {
        insert: Vec3::ZERO,
        height: 2.5,
        width: 100.0,
        attach: 1,
        rotation: 0.0,
        style: "Standard".into(),
        contents: "word ".repeat(600),
        line_spacing: 1.0,
        line_spacing_exact: false,
        columns: None,
        background: None,
    };
    let mleader = || {
        EntityKind::MLeader(cadcraft_doc::MLeader {
            leaders: vec![vec![Vec3::new(-20.0, 10.0, 0.0)]],
            landing: Vec3::ZERO,
            dogleg: 0.0,
            text: Some(note()),
            style: "Standard".into(),
            arrow_size: 1.0,
            spline: false,
            block: None,
        })
    };
    let window = Some(Bounds2::new(Vec2::new(0.0, -150.0), Vec2::new(100.0, -120.0)));
    let mut d = Drawing::new_imperial();
    d.add(&Space::Model, Common::default(), mleader()).unwrap();
    let whole = build(&d, &Space::Model, &Options::default()).prims.len();
    assert!(whole > 0, "the multileader draws");
    assert_eq!(build(&d, &Space::Model, &Options { view: window, ..Default::default() }).prims.len(), whole, "multileader at top level");
    // Inside a large block: 100 short lines far from the window and the multileader.
    let far_lines = |blk: &mut cadcraft_doc::Block| {
        for i in 0..100u64 {
            let x = 10_000.0 + i as f64 * 10.0;
            let line = EntityKind::Line(cadcraft_doc::Line { a: Vec3::new(x, 0.0, 0.0), b: Vec3::new(x + 1.0, 1.0, 0.0) });
            blk.entities.push(cadcraft_doc::Entity::new(cadcraft_doc::Handle(i + 1), line));
        }
    };
    let insert = |block: &str, attribs: Vec<cadcraft_doc::Attrib>| cadcraft_doc::Insert {
        block: block.into(),
        insert: Vec3::ZERO,
        scale: Vec3::new(1.0, 1.0, 1.0),
        rotation: 0.0,
        attribs,
        cols: 1,
        rows: 1,
        col_spacing: 0.0,
        row_spacing: 0.0,
        clip: None,
    };
    let mut blk = cadcraft_doc::Block::new("NOTES");
    far_lines(&mut blk);
    blk.entities.push(cadcraft_doc::Entity::new(cadcraft_doc::Handle(500), mleader()));
    let mut b = Drawing::new_imperial();
    b.blocks.insert("NOTES".into(), std::sync::Arc::new(blk));
    b.add(&Space::Model, Common::default(), EntityKind::Insert(insert("NOTES", vec![]))).unwrap();
    let drawn = build(&b, &Space::Model, &Options { view: window, ..Default::default() }).prims.len();
    let left_out = build(&b, &Space::Model, &Options::default()).prims.len() - drawn;
    assert_eq!(left_out, 100, "only the far lines are left out; the multileader is drawn");
    // A reference to a block of far lines whose multiline attribute holds the note.
    let mut blk = cadcraft_doc::Block::new("TAGS");
    far_lines(&mut blk);
    let text = cadcraft_doc::Text {
        insert: Vec3::ZERO,
        align_pt: None,
        height: 2.5,
        value: "word ".repeat(600),
        rotation: 0.0,
        width_factor: 1.0,
        oblique: 0.0,
        style: "Standard".into(),
        halign: Default::default(),
        valign: Default::default(),
        backwards: false,
        upside_down: false,
    };
    let attrib = cadcraft_doc::Attrib {
        tag: "NOTE".into(),
        text: text.clone(),
        invisible: false,
        constant: false,
        prompt: String::new(),
        props: Default::default(),
        multiline: Some(cadcraft_doc::MultilineAttrib { mtext: note(), read_as: text.value.clone() }),
        modes: Default::default(),
    };
    let mut a = Drawing::new_imperial();
    a.blocks.insert("TAGS".into(), std::sync::Arc::new(blk));
    a.add(&Space::Model, Common::default(), EntityKind::Insert(insert("TAGS", vec![attrib]))).unwrap();
    let whole = build(&a, &Space::Model, &Options::default()).prims.len();
    let drawn = build(&a, &Space::Model, &Options { view: window, ..Default::default() }).prims.len();
    assert!(whole > 100, "the attribute draws");
    assert_eq!(whole - drawn, 100, "only the far lines are left out; the multiline attribute is drawn");
}

/// #2692 review: a point measures as its position, but a sized figure (PDMODE 3, a cross of
/// PDSIZE 10) reaches around it, so a point just outside the window whose cross reaches into it
/// is still drawn; as a plain dot (PDMODE 0) it is left out.
#[test]
fn a_screen_build_keeps_a_point_whose_figure_reaches_the_window() {
    use cadcraft_geom::Bounds2;
    let window = Some(Bounds2::new(Vec2::new(-5.0, -5.0), Vec2::new(100.0, 5.0)));
    let mut d = Drawing::new_imperial();
    d.header.set_i64("PDMODE", 3);
    d.header.set_f64("PDSIZE", 10.0);
    d.add(&Space::Model, Common::default(), EntityKind::Point(cadcraft_doc::Point { p: Vec3::new(103.0, 0.0, 0.0), angle: 0.0 })).unwrap();
    let whole = build(&d, &Space::Model, &Options::default()).prims.len();
    assert!(whole > 0, "the cross draws");
    assert_eq!(build(&d, &Space::Model, &Options { view: window, ..Default::default() }).prims.len(), whole);
    d.header.set_i64("PDMODE", 0);
    assert_eq!(build(&d, &Space::Model, &Options { view: window, ..Default::default() }).prims.len(), 0, "a dot outside is left out");
}

/// What a block draws outside its measured bounds is still drawn in the window it reaches: the
/// path standing for a missing external reference, which has no bounds, and a constant attribute's
/// value, whose definition is measured by its (short) tag.
#[test]
fn a_screen_build_keeps_a_missing_references_path_and_a_constant_value() {
    let drawn = |thing: Option<EntityKind>, view: Option<Bounds2>| {
        let mut d = Drawing::new_imperial();
        let mut missing = cadcraft_doc::Block::new("MISSING");
        missing.xref_path = Some("folder/".repeat(30));
        missing.xref_status = cadcraft_doc::XrefStatus::NotFound;
        d.blocks.insert("MISSING".into(), std::sync::Arc::new(missing));
        let mut site = cadcraft_doc::Block::new("SITE");
        for i in 0..100u64 {
            let at = Vec2::new(0.0, 10_000.0 + i as f64);
            site.entities.push(block_line(i + 1, at, at + Vec2::new(1.0, 0.0)));
        }
        if let Some(kind) = thing {
            site.entities.push(block_entity(500, Common::default(), kind));
        }
        d.blocks.insert("SITE".into(), std::sync::Arc::new(site));
        d.add(&Space::Model, Common::default(), insert_of("SITE")).unwrap();
        build(&d, &Space::Model, &Options { view, ..Default::default() }).prims.len()
    };
    let mut value = constant(false);
    value.text.value = "word ".repeat(60);
    // Both start at the origin and run far to the right, past this window.
    let window = Some(Bounds2::new(Vec2::new(30.0, -1.0), Vec2::new(35.0, 1.0)));
    assert_eq!(drawn(None, window), 0, "the lines are far away");
    for (what, kind) in [("missing reference", insert_of("MISSING")), ("constant attribute", EntityKind::AttDef(value))] {
        let whole = drawn(Some(kind.clone()), None);
        assert!(whole > 100, "{what} draws");
        assert_eq!(drawn(Some(kind), window), whole - 100, "{what}");
    }
}

/// A large block's index does not leave out a line of a viewport's contents whose linetype text
/// reaches into the window although the line does not (#3898), with a build window as without.
#[test]
fn a_large_block_seen_through_a_viewport_keeps_linetype_text_near_the_window() {
    let points = |own: Option<&str>, view: Option<Bounds2>| {
        let mut d = Drawing::new_metric();
        d.header.set_i64("PSLTSCALE", 0);
        d.linetypes.push(gas_text_linetype());
        let mut site = cadcraft_doc::Block::new("SITE");
        for i in 0..100u64 {
            let at = Vec2::new(0.0, 10_000.0 + i as f64);
            site.entities.push(block_line(i + 1, at, at + Vec2::new(1.0, 0.0)));
        }
        if let Some(own) = own {
            let line = EntityKind::Line(cadcraft_doc::Line { a: Vec3::ZERO, b: Vec3::new(20.0, 0.0, 0.0) });
            site.entities.push(block_entity(500, Common { linetype: own.into(), ..Default::default() }, line));
        }
        d.blocks.insert("SITE".into(), std::sync::Arc::new(site));
        d.add(&Space::Model, Common::default(), insert_of("SITE")).unwrap();
        // Model x 4..16 and y 3..13 on paper x 44..56 and y 45..55.
        let paper = Space::Paper("Layout1".into());
        d.add(&paper, Common::default(), EntityKind::Viewport(vp(Vec2::new(50.0, 50.0), 12.0, 10.0, Vec2::new(10.0, 8.0), 10.0, 2))).unwrap();
        viewport_point_count(&d, &paper, &Options { view, ..Default::default() }, false)
    };
    let window = Some(Bounds2::new(Vec2::new(44.0, 45.0), Vec2::new(56.0, 55.0)));
    assert!(points(Some("GAS"), None) > points(None, None), "the text shows");
    assert_eq!(points(Some("GAS"), window), points(Some("GAS"), None));
}

/// What a screen build measured is kept for the next one, but not the drawing: closing it frees its
/// objects and blocks.
#[test]
fn a_screen_build_does_not_keep_the_drawing() {
    let line = |x: f64| EntityKind::Line(cadcraft_doc::Line { a: Vec3::new(x, 0.0, 0.0), b: Vec3::new(x + 1.0, 1.0, 0.0) });
    let (mut d, _) = block_drawing((0..100).map(|i| line(f64::from(i) * 10.0)).collect());
    let h = d.add(&Space::Model, Common::default(), line(0.0)).unwrap();
    let (block, entity) = (std::sync::Arc::downgrade(d.blocks.get("NEAR").unwrap()), std::sync::Arc::downgrade(d.model.get(h).unwrap()));
    let list = build(&d, &Space::Model, &Options { view: Some(Bounds2::new(Vec2::new(0.0, 0.0), Vec2::new(50.0, 50.0))), ..Default::default() });
    assert!(!list.prims.is_empty() && list.prims.len() < 100, "culled with the block's grid");
    drop(d);
    assert_eq!((block.strong_count(), entity.strong_count()), (0, 0));
}
