//! Annotative objects seen through layout viewports (#468): they draw at their paper size in
//! every viewport whose scale they support, and not at all in others when ANNOALLVISIBLE is 0.

use cadcraft_doc::{AnnoScale, Common, Drawing, EntityKind, Space, Text, Viewport};
use cadcraft_geom::{Bounds2, Vec3};
use cadcraft_render::{Options, VIEWPORT_CONTENT, build};

/// A viewport on Layout1, 100 × 100 paper units, showing a model window `100 × scale`.
fn viewport(x: f64, scale: f64) -> Viewport {
    serde_json::from_value(serde_json::json!({
        "center": [x, 50.0, 0.0],
        "width": 100.0,
        "height": 100.0,
        "viewCenter": [0.0, 0.0],
        "viewHeight": 100.0 * scale,
        "id": 2,
    }))
    .unwrap()
}

/// A metric drawing with annotative text 2.5 high on paper supporting 1:50 and 1:100, seen
/// through one viewport at `scale`.
fn drawing(scale: f64, all_visible: bool) -> Drawing {
    let mut d = Drawing::new_metric();
    d.header.set_i64("ANNOALLVISIBLE", i64::from(all_visible));
    let anno = Common { anno_scales: vec![AnnoScale::new("1:50", 1.0, 50.0), AnnoScale::new("1:100", 1.0, 100.0)], ..Default::default() };
    let text = Text {
        insert: Vec3::ZERO,
        align_pt: None,
        height: 2.5,
        value: "ROOM".into(),
        rotation: 0.0,
        width_factor: 1.0,
        oblique: 0.0,
        style: "Standard".into(),
        halign: Default::default(),
        valign: Default::default(),
        backwards: false,
        upside_down: false,
    };
    d.add(&Space::Model, anno, EntityKind::Text(text)).unwrap();
    d.add(&Space::Paper("Layout1".into()), Common::default(), EntityKind::Viewport(viewport(50.0, scale))).unwrap();
    d
}

/// Bounds of the model-space content drawn in the viewport, in paper units.
fn content(d: &Drawing) -> Bounds2 {
    let l = build(d, &Space::Paper("Layout1".into()), &Options::default());
    let mut b = Bounds2::EMPTY;
    for p in l.prims.iter().filter(|p| p.handle == VIEWPORT_CONTENT) {
        for q in l.points(p) {
            b.add(*q);
        }
    }
    b
}

#[test]
fn same_paper_height_at_every_supported_scale() {
    let at_50 = content(&drawing(50.0, false));
    let at_100 = content(&drawing(100.0, false));
    assert!(!at_50.is_empty() && !at_100.is_empty());
    assert!((at_50.height() / at_100.height() - 1.0).abs() < 1e-9, "{} vs {}", at_50.height(), at_100.height());
    assert!((at_50.width() / at_100.width() - 1.0).abs() < 1e-9);
    // Glyphs span most of the 2.5 text height on paper.
    assert!(at_50.height() > 1.5 && at_50.height() < 3.5, "{}", at_50.height());
}

#[test]
fn unsupported_viewport_scale_hides_or_shows_at_the_objects_scale() {
    assert!(content(&drawing(20.0, false)).is_empty());
    // ANNOALLVISIBLE 1: drawn at its first scale (1:50), so 50/20 = 2.5× its paper size here.
    let shown = content(&drawing(20.0, true));
    let at_50 = content(&drawing(50.0, false));
    assert!((shown.height() / at_50.height() - 2.5).abs() < 1e-9, "{} vs {}", shown.height(), at_50.height());
}

#[test]
fn model_space_uses_cannoscale() {
    let mut d = drawing(50.0, false);
    let list = |d: &Drawing| build(d, &Space::Model, &Options::default()).prims.len();
    // CANNOSCALE 1:1 isn't supported: hidden.
    assert_eq!(list(&d), 0);
    d.header.set_str("CANNOSCALE", "1:100");
    assert!(list(&d) > 0);
    let b = build(&d, &Space::Model, &Options::default()).bounds;
    assert!(b.height() > 150.0 && b.height() < 350.0, "{}", b.height());
}

#[test]
fn same_name_different_ratio_cannoscale_requires_matching_factor() {
    let mut d = Drawing::new_metric();
    d.scales.push(AnnoScale::new("Custom", 1.0, 100.0));
    d.header.set_str("CANNOSCALE", "Custom");
    d.header.set_i64("ANNOALLVISIBLE", 0);
    let anno = Common { anno_scales: vec![AnnoScale::new("Custom", 1.0, 20.0)], ..Default::default() };
    let text = Text {
        insert: Vec3::ZERO,
        align_pt: None,
        height: 2.5,
        value: "ROOM".into(),
        rotation: 0.0,
        width_factor: 1.0,
        oblique: 0.0,
        style: "Standard".into(),
        halign: Default::default(),
        valign: Default::default(),
        backwards: false,
        upside_down: false,
    };
    let h = d.add(&Space::Model, anno, EntityKind::Text(text)).unwrap();
    let e = d.entity(h).unwrap();
    assert_eq!(d.anno_draw(e), cadcraft_doc::AnnoDraw::Hidden);
    assert!(d.anno_shown_scale(e).is_none());

    // With ANNOALLVISIBLE=1 it falls back to the object's own 1:20 scale rather than growing 5x.
    d.header.set_i64("ANNOALLVISIBLE", 1);
    let e = d.entity(h).unwrap();
    assert_eq!(d.anno_draw(e), cadcraft_doc::AnnoDraw::Scaled { factor: 20.0, by: cadcraft_geom::Vec2::ZERO });
    assert_eq!(d.anno_shown_scale(e).map(|s| s.factor()), Some(20.0));
}

#[test]
fn viewport_rendering_ignores_cannoscale_zero_offset_manual_flag() {
    let mut d = Drawing::new_metric();
    d.dim_styles.iter_mut().for_each(|s| s.text_above = 1);
    let s10 = AnnoScale::new("1:10", 1.0, 10.0);
    let alt = AnnoScale::new("Alt10", 1.0, 10.0);
    d.scales.push(s10.clone());
    d.scales.push(alt.clone());
    let dim: cadcraft_doc::Dimension = serde_json::from_value(serde_json::json!({
        "kind": { "linear": { "rotation": 0.0 } },
        "defpt": [100.0, 20.0, 0.0],
        "p13": [0.0, 0.0, 0.0],
        "p14": [100.0, 0.0, 0.0],
        "textMid": [50.0, -200.0, 0.0],
        "style": "Standard",
        "userTextPos": false,
    }))
    .unwrap();
    let mut common = Common { anno_scales: vec![s10, alt], ..Default::default() };
    common.anno_moves.push(cadcraft_doc::AnnoMove { scale: "Alt10".into(), by: cadcraft_geom::Vec2::ZERO });
    let h = d.add(&Space::Model, common, EntityKind::Dimension(dim)).unwrap();
    d.add(&Space::Paper("Layout1".into()), Common::default(), EntityKind::Viewport(viewport(50.0, 10.0))).unwrap();

    // At CANNOSCALE = "1:10", the viewport draws the automatic placement.
    d.header.set_str("CANNOSCALE", "1:10");
    let at_auto = content(&d);

    // Switching CANNOSCALE to "Alt10" (manual zero offset at the same 1:10 ratio) must not
    // change how the 1:10 viewport renders or measures the dimension.
    d.header.set_str("CANNOSCALE", "Alt10");
    let at_alt = content(&d);
    let e = d.entity(h).unwrap();
    let EntityKind::Dimension(shown) = d.anno_shown_in(e, Some(10.0)) else { unreachable!() };
    assert!(!shown.user_text_pos);
    assert!(
        !at_auto.is_empty() && (at_auto.min.y - at_alt.min.y).abs() < 1e-6 && (at_auto.max.y - at_alt.max.y).abs() < 1e-6,
        "viewport render disagreed with automatic scale: {at_auto:?} vs {at_alt:?}"
    );
}
