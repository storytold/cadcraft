//! The text frame of multiline text (DXF 90 bit 16, issue #1430).

use cadcraft_color::Rgb;
use cadcraft_doc::{Common, Drawing, EntityKind, MText, MTextBackground, Space, entity_bounds};
use cadcraft_geom::{Vec2, Vec3};
use cadcraft_render::raster::{RasterOptions, View, render};
use cadcraft_render::{Options, build};

/// The lines and fill triangle corners drawn for a text with group 90 = `mask`.
fn drawn(mask: u8) -> (usize, usize) {
    let mut d = Drawing::new_metric();
    let text = MText {
        insert: Vec3::new(0.0, 0.0, 0.0),
        height: 2.5,
        width: 50.0,
        attach: 1,
        rotation: 0.0,
        style: "Standard".into(),
        contents: "Hello".into(),
        line_spacing: 1.0,
        line_spacing_exact: false,
        columns: None,
        background: (mask != 0).then_some(MTextBackground { mask, color: None, scale: 1.5 }),
    };
    d.add(&Space::Model, Common::default(), EntityKind::MText(text)).unwrap();
    let list = build(&d, &Space::Model, &Options::default());
    (list.prims.len(), list.tris.len())
}

#[test]
fn a_framed_text_draws_its_frame() {
    let (plain, no_tris) = drawn(0);
    assert!(plain > 0, "the letters are drawn");
    // A frame alone: one closed outline more, nothing filled.
    assert_eq!(drawn(16), (plain + 1, no_tris));
    // A frame with a fill in the background colour (#1430): the fill, the letters and the outline.
    let (filled_prims, filled) = drawn(3);
    assert!(filled > no_tris);
    assert_eq!(drawn(19), (filled_prims + 1, filled));
}

/// #1430 also says such a text is not shown at all: the letters stay visible over its mask.
#[test]
fn a_framed_text_keeps_its_letters_over_the_mask() {
    let mut d = Drawing::new_metric();
    let text = MText {
        insert: Vec3::new(0.0, 0.0, 0.0),
        height: 2.5,
        width: 20.0,
        attach: 1,
        rotation: 0.0,
        style: "Standard".into(),
        contents: "Hello".into(),
        line_spacing: 1.0,
        line_spacing_exact: false,
        columns: None,
        background: Some(MTextBackground { mask: 19, color: None, scale: 1.5 }),
    };
    d.add(&Space::Model, Common::default(), EntityKind::MText(text)).unwrap();
    let list = build(&d, &Space::Model, &Options::default());
    // 10 pixels a unit, the view's centre on (5, -1): the frame, 1.25 outside the text, is outside this window.
    let view = View { center: Vec2::new(5.0, -1.0), scale: 10.0, width: 120, height: 40 };
    let white = RasterOptions { background: Rgb(255, 255, 255), antialias: false, ..Default::default() };
    let pm = render(&list, &view, &white).unwrap();
    let dark = (0..40).flat_map(|y| (0..120).map(move |x| (x, y))).filter(|&(x, y)| pm.pixel(x, y).unwrap().red() < 128).count();
    assert!(dark > 20, "the letters are drawn over the mask: {dark} dark pixels");
}

#[test]
fn a_framed_text_is_inside_its_bounds() {
    // Zoom extents, plot extents and picking all start from these bounds.
    for (attach, degrees, width) in [(1u8, 0.0f64, 0.0), (5, 0.0, 40.0), (9, 30.0, 40.0), (1, 90.0, 0.0), (3, 0.0, 40.0)] {
        let mut d = Drawing::new_metric();
        let text = MText {
            insert: Vec3::new(3.0, 2.0, 0.0),
            height: 2.5,
            width,
            attach,
            rotation: degrees.to_radians(),
            style: "Standard".into(),
            contents: "Hello".into(),
            line_spacing: 1.0,
            line_spacing_exact: false,
            columns: None,
            background: Some(MTextBackground { mask: 16, color: None, scale: 3.0 }),
        };
        d.add(&Space::Model, Common::default(), EntityKind::MText(text)).unwrap();
        let bounds = entity_bounds(&d, d.model.last().unwrap(), 0);
        let list = build(&d, &Space::Model, &Options::default());
        for p in list.prims.iter().flat_map(|p| list.points(p)) {
            let inside = p.x >= bounds.min.x - 1e-6 && p.x <= bounds.max.x + 1e-6 && p.y >= bounds.min.y - 1e-6 && p.y <= bounds.max.y + 1e-6;
            assert!(inside, "attach {attach}, {degrees} degrees, width {width}: {p:?} is outside {bounds:?}");
        }
    }
}

/// A text with nothing to show takes no room in the bounds, so no frame is left round it.
#[test]
fn a_blank_framed_text_draws_no_frame() {
    for contents in ["", "  ", "\\P"] {
        let mut d = Drawing::new_metric();
        let text = MText {
            insert: Vec3::new(0.0, 0.0, 0.0),
            height: 2.5,
            width: 20.0,
            attach: 1,
            rotation: 0.0,
            style: "Standard".into(),
            contents: contents.into(),
            line_spacing: 1.0,
            line_spacing_exact: false,
            columns: None,
            background: Some(MTextBackground { mask: 16, color: None, scale: 3.0 }),
        };
        d.add(&Space::Model, Common::default(), EntityKind::MText(text)).unwrap();
        assert!(entity_bounds(&d, d.model.last().unwrap(), 0).is_empty(), "{contents:?}");
        assert_eq!(build(&d, &Space::Model, &Options::default()).prims.len(), 0, "{contents:?}");
    }
}
