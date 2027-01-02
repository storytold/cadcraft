//! The room a dimension's box keeps for its text and arrows, against what is drawn of it.

use std::sync::Arc;

use cadcraft_doc::{Block, Common, DimKind, Dimension, Drawing, Entity, EntityKind, Handle, Insert, Space, Viewport, entity_bounds};
use cadcraft_geom::{Bounds2, Vec2, Vec3};
use cadcraft_render::{Options, VIEWPORT_CONTENT, build, dimension_in};

/// A drawing with one 4 m dimension as Revit writes them: the text 125 high by its text style
/// (`fixed`; 0 leaves it to DIMTXT), DIMTXT about as high, DIMASZ 0.52 and DIMSCALE 304.8.
fn drawing(fixed: f64) -> Drawing {
    let mut d = Drawing::new_metric();
    d.text_styles[0].height = fixed;
    let mut style = d.dim_style("Standard").unwrap().clone();
    style.text_style = d.text_styles[0].name.clone();
    style.text_height = if fixed > 0.0 { 127.9 } else { 125.0 / 304.8 };
    (style.arrow_size, style.scale) = (0.52, 304.8);
    let standard = d.dim_styles.iter().position(|s| s.name == "Standard").unwrap();
    d.dim_styles[standard] = style;
    let dimension = Dimension {
        kind: DimKind::Aligned,
        defpt: Vec3::new(4000.0, 700.0, 0.0),
        text_mid: Vec3::new(2000.0, 700.0, 0.0),
        p13: Vec3::ZERO,
        p14: Vec3::new(4000.0, 0.0, 0.0),
        p15: Vec3::ZERO,
        p16: Vec3::ZERO,
        text: String::new(),
        style: "Standard".into(),
        measurement: 4000.0,
        text_rotation: 0.0,
        user_text_pos: false,
        block: None,
        insertion_point: Vec3::ZERO,
        overrides: Default::default(),
        assoc: Vec::new(),
        marks: Default::default(),
    };
    d.add(&Space::Model, Common::default(), EntityKind::Dimension(dimension)).unwrap();
    d
}

fn boxes(d: &Drawing) -> (Bounds2, Bounds2) {
    let e = d.model.iter().next().unwrap();
    (entity_bounds(d, e, 0), build(d, &Space::Model, &Options::default()).bounds)
}

/// A text style that fixes the height of the text fixes it in the box too. Scaled by DIMSCALE as
/// DIMTXT is, the box of a dimension was 195 m wide: every pick and crossing window in a
/// plan of them tested every dimension, and ZOOM Extents showed the plan small.
#[test]
fn a_fixed_text_height_is_not_scaled_in_the_box_of_a_dimension() {
    let (kept, drawn) = boxes(&drawing(125.0));
    assert!(kept.contains_box(&drawn), "{kept:?} holds {drawn:?}");
    assert!(kept.width() < 6000.0 && kept.height() < 2000.0, "{kept:?}");
}

/// Without one the box is what it was: DIMTXT times DIMSCALE.
#[test]
fn a_height_from_the_dimension_style_is_scaled() {
    let (kept, drawn) = boxes(&drawing(0.0));
    assert!(kept.contains_box(&drawn), "{kept:?} holds {drawn:?}");
    assert!((kept.width() - (4000.0 + 2.0 * 2.5 * 125.0)).abs() < 1e-6, "{kept:?}");
}

/// Extension lines that reach far past the dimension line are in the box, so ZOOM Extents shows
/// them.
#[test]
fn long_extension_lines_are_in_the_box_with_a_fixed_text_height() {
    let mut d = drawing(125.0);
    d.dim_styles.iter_mut().for_each(|s| s.ext_extend = 10.0);
    let (kept, drawn) = boxes(&d);
    assert!(drawn.max.y > 3700.0, "{drawn:?}");
    assert!(kept.contains_box(&drawn), "{kept:?} holds {drawn:?}");
}

/// A layout viewport draws a short dimension drawn from its definition whose long text, at the
/// height its text style fixes, stands far past the dimension's box: its window shows only part
/// of the text, and the dimension is not culled by the box.
#[test]
fn a_viewport_showing_only_part_of_a_long_text_draws_the_dimension() {
    let mut d = drawing(125.0);
    let h = d.model.iter().next().unwrap().handle;
    d.model.modify(h, |e| {
        if let EntityKind::Dimension(dm) = &mut e.kind {
            (dm.kind, dm.measurement, dm.text) = (DimKind::Linear { rotation: 0.0 }, 400.0, "400 AS SHOWN ON PLAN".into());
            (dm.defpt, dm.text_mid, dm.p14) = (Vec3::new(400.0, 700.0, 0.0), Vec3::ZERO, Vec3::new(400.0, 0.0, 0.0));
        }
    });
    let e = d.model.iter().next().unwrap();
    let EntityKind::Dimension(dm) = &e.kind else { panic!("a dimension") };
    let g = dimension_in(&d, dm);
    let text = Bounds2::from_points(g.text.iter().chain(g.text_glyphs.iter().flatten()).flatten().copied());
    let kept = entity_bounds(&d, e, 0);
    // A window a text height tall over the far end of the text, well clear of the box.
    let at = Vec2::new(text.max.x - text.width() / 5.0, (text.min.y + text.max.y) / 2.0);
    let window = Bounds2::new(at - Vec2::new(text.height(), text.height()), at + Vec2::new(text.height(), text.height()));
    assert!(text.contains_box(&Bounds2::new(at, at)) && !window.expand(window.width()).intersects(&kept), "{window:?} misses {kept:?}");
    assert!(draws_through_viewport(&mut d, at, text.height()), "the text seen through the viewport is drawn");
}

/// Whether a layout viewport of `d` whose window, `height` high, is centred on model point `at`
/// draws anything of model space.
fn draws_through_viewport(d: &mut Drawing, at: Vec2, height: f64) -> bool {
    let vp = Viewport {
        center: Vec3::new(5.0, 4.0, 0.0),
        width: 8.0,
        height: 6.0,
        view_center: at,
        view_height: height,
        id: 2,
        locked: false,
        frozen_layers: Vec::new(),
        layer_colors: Vec::new(),
        clip: None,
        on: true,
        ucs: None,
        ucs_per_viewport: false,
        extra: Vec::new(),
        twist: 0.0,
        from_below: false,
    };
    let paper = Space::Paper("Layout1".into());
    d.add(&paper, Common::default(), EntityKind::Viewport(vp)).unwrap();
    let l = build(d, &paper, &Options::default());
    l.prims.iter().any(|p| p.handle == VIEWPORT_CONTENT)
}

/// A block reference, scaled, whose block holds the same short dimension with its long text in
/// another block is drawn in a layout viewport whose window shows only the far end of that
/// text, well clear of the box the document gives the reference.
#[test]
fn a_viewport_showing_only_part_of_a_long_text_in_a_block_draws_the_reference() {
    let mut d = drawing(125.0);
    let h = d.model.iter().next().unwrap().handle;
    let e = Entity::clone(&d.model.remove(h).unwrap());
    let EntityKind::Dimension(mut dm) = e.kind.clone() else { panic!("a dimension") };
    (dm.kind, dm.measurement, dm.text) = (DimKind::Linear { rotation: 0.0 }, 400.0, "400 AS SHOWN ON PLAN".into());
    (dm.defpt, dm.text_mid, dm.p14) = (Vec3::new(400.0, 700.0, 0.0), Vec3::ZERO, Vec3::new(400.0, 0.0, 0.0));
    let g = dimension_in(&d, &dm);
    let mut dims = Block::new("DIM");
    dims.entities.push(Entity { kind: EntityKind::Dimension(dm), ..e });
    d.blocks.insert(dims.name.clone(), Arc::new(dims));
    let place = |block: &str, x: f64, scale: f64| Insert {
        block: block.into(),
        insert: Vec3::new(x, 0.0, 0.0),
        scale: Vec3::new(scale, scale, 1.0),
        ..Default::default()
    };
    let (inner, outer) = (place("DIM", 1000.0, 1.0), place("PLAN", 5000.0, 2.0));
    let to_model = outer.transform(Vec2::ZERO).then_before(inner.transform(Vec2::ZERO));
    let mut plan = Block::new("PLAN");
    plan.entities.push(Entity::new(Handle(0x20), EntityKind::Insert(inner)));
    d.blocks.insert(plan.name.clone(), Arc::new(plan));
    let h = d.add(&Space::Model, Common::default(), EntityKind::Insert(outer)).unwrap();
    let kept = entity_bounds(&d, d.model.get(h).unwrap(), 0);
    let text = Bounds2::from_points(g.text.iter().chain(g.text_glyphs.iter().flatten()).flatten().map(|p| to_model.apply(*p)));
    let at = Vec2::new(text.max.x - text.width() / 5.0, (text.min.y + text.max.y) / 2.0);
    let window = Bounds2::new(at - Vec2::new(text.height(), text.height()), at + Vec2::new(text.height(), text.height()));
    assert!(text.contains_box(&Bounds2::new(at, at)) && !window.expand(window.width()).intersects(&kept), "{window:?} misses {kept:?}");
    assert!(draws_through_viewport(&mut d, at, text.height()), "the text seen through the viewport is drawn");
}

/// A screen build leaves out what is off its window, but not a dimension whose text stands into
/// the window past its box: at top level, in a small and a large block, and in a block nested in
/// a large one.
#[test]
fn a_screen_build_keeps_a_dimension_whose_text_reaches_the_window() {
    let mut d = drawing(125.0);
    let mut dim = d.model.iter().next().unwrap().as_ref().clone();
    if let EntityKind::Dimension(dm) = &mut dim.kind {
        (dm.defpt, dm.p14) = (Vec3::new(10.0, 700.0, 0.0), Vec3::new(10.0, 0.0, 0.0));
        (dm.text_mid, dm.measurement) = (Vec3::new(5.0, 700.0, 0.0), 10.0);
        dm.text = "A LONG NOTE INSTEAD OF THE MEASURED LENGTH ".repeat(4);
    }
    d.model = Default::default();
    d.model.push(dim.clone());
    let (kept, drawn) = boxes(&d);
    assert!(drawn.max.x > kept.max.x + 1000.0, "{kept:?} against {drawn:?}");
    let window = Bounds2::new(Vec2::new(kept.max.x + 900.0, drawn.min.y), Vec2::new(drawn.max.x, drawn.max.y));
    let count = |d: &Drawing, view| build(d, &Space::Model, &Options { view, ..Default::default() }).prims.len();
    let far = |i: u64| {
        let at = Vec3::new(-1e6 - i as f64 * 10.0, 0.0, 0.0);
        Entity::new(Handle(1000 + i), EntityKind::Line(cadcraft_doc::Line { a: at, b: at + Vec3::new(1.0, 1.0, 0.0) }))
    };
    let whole = count(&d, None);
    assert_eq!(count(&d, Some(window)), whole, "at top level");
    let reference = |name: &str| EntityKind::Insert(Insert { block: name.into(), ..Insert::default() });
    let mut blocks = vec![("SMALL", vec![dim.clone()]), ("LARGE", vec![dim]), ("NESTING", vec![Entity::new(Handle(900), reference("SMALL"))])];
    for (_, parts) in blocks.iter_mut().skip(1) {
        parts.extend((0..200).map(far));
    }
    for (name, parts) in blocks {
        let mut b = Block::new(name);
        parts.into_iter().for_each(|e| b.entities.push(e));
        d.blocks.insert(name.into(), Arc::new(b));
        let mut one = d.clone();
        one.model = Default::default();
        one.model.push(Entity::new(Handle(901), reference(name)));
        assert_eq!(count(&one, Some(window)), whole, "in {name}, without the far lines");
    }
}
