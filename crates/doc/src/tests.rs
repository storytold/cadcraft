use crate::*;
use cadcraft_geom::{Bounds2, Mat3, PolyVertex, Vec2, Vec3};

fn line(a: (f64, f64), b: (f64, f64)) -> EntityKind {
    EntityKind::Line(Line { a: Vec3::new(a.0, a.1, 0.0), b: Vec3::new(b.0, b.1, 0.0) })
}

/// A ray or construction line that climbs keeps its slope through every plan edit, and a move
/// keeps the direction as it was read (#4965).
#[test]
fn a_transform_keeps_the_slope_of_a_ray_and_a_construction_line() {
    let about = Vec2::new(3.0, 4.0);
    let edits = [
        ("move", Mat3::translate(Vec2::new(10.0, 0.0))),
        ("rotate", Mat3::rotate_about(about, 0.7)),
        ("scale", Mat3::scale_about(about, 2.5)),
        ("mirror", Mat3::mirror(about, Vec2::new(5.0, 9.0))),
    ];
    let slope = |d: Vec3| d.z.atan2(d.xy().len());
    for (edit, m) in edits {
        for dir in [Vec3::new(0.6, 0.0, 0.8), Vec3::new(3.0, 4.0, -5.0), Vec3::new(0.0, 0.0, 1.0), Vec3::new(1.0, 0.0, 0.0)] {
            let line = RayLine { base: Vec3::new(1.0, 2.0, 3.0), dir };
            for mut k in [EntityKind::Ray(line.clone()), EntityKind::XLine(line)] {
                k.transform(&m);
                let (EntityKind::Ray(r) | EntityKind::XLine(r)) = &k else { panic!("{k:?}") };
                let case = format!("{edit}, {dir:?}: {:?}", r.dir);
                assert!((slope(r.dir) - slope(dir)).abs() < 1e-9 && r.dir.len() > 0.5, "{case}");
                // In plan it turns as the edit turns it.
                let plan = m.apply_vec(dir.xy()).normalized();
                assert!(r.dir.xy().normalized().near(plan, 1e-9), "{case}");
                if edit == "move" {
                    assert_eq!(r.dir, dir, "{case}");
                }
            }
        }
    }
}

#[test]
fn new_drawing_has_standard_tables() {
    let d = Drawing::new_imperial();
    assert!(d.layer("0").is_some());
    assert!(d.linetype("continuous").is_some());
    assert!(d.text_style("Standard").is_some());
    assert_eq!(d.header.f64("TEXTSIZE", 0.0), 0.2);
    let m = Drawing::new_metric();
    assert!(m.dim_style("ISO-25").is_some());
}

#[test]
fn new_metric_drawing_has_metric_multileader_and_table_styles() {
    let m = Drawing::new_metric();
    let iso = m.dim_style("ISO-25").unwrap();
    let ml = m.mleader_styles.iter().find(|s| s.name == "Standard").unwrap();
    assert_eq!((ml.text_height, ml.arrow_size), (iso.text_height, iso.arrow_size));
    assert_eq!(ml.dogleg, 5.0);
    let ts = m.table_styles.iter().find(|s| s.name == "Standard").unwrap();
    assert_eq!(ts.text_height, iso.text_height);
    assert_eq!(iso.text_height, 2.5);

    let i = Drawing::new_imperial();
    assert_eq!(i.mleader_styles, vec![MLeaderStyle::default()]);
    assert_eq!(*i.table_styles, vec![TableStyle::default()]);
    assert_eq!((i.mleader_styles[0].text_height, i.table_styles[0].text_height), (0.18, 0.18));
}

#[test]
fn add_and_extents() {
    let mut d = Drawing::new_imperial();
    d.add(&Space::Model, Common::default(), line((0.0, 0.0), (10.0, 5.0))).unwrap();
    d.add(&Space::Model, Common::default(), EntityKind::Circle(Circle { center: Vec3::new(20.0, 0.0, 0.0), radius: 2.0 })).unwrap();
    let b = d.extents(&Space::Model);
    assert_eq!(b.min, Vec2::new(0.0, -2.0));
    assert_eq!(b.max, Vec2::new(22.0, 5.0));
}

#[test]
fn frozen_layers_are_left_out_of_extents_and_layers_turned_off_are_not() {
    let mut d = Drawing::new_imperial();
    let c = Common { layer: "Hidden".into(), ..Default::default() };
    d.add(&Space::Model, c, line((100.0, 100.0), (200.0, 200.0))).unwrap();
    d.add(&Space::Model, Common::default(), line((0.0, 0.0), (1.0, 1.0))).unwrap();
    d.layer_mut("Hidden").unwrap().on = false;
    assert_eq!(d.extents(&Space::Model).max, Vec2::new(200.0, 200.0));
    d.layer_mut("Hidden").unwrap().frozen = true;
    assert_eq!(d.extents(&Space::Model).max, Vec2::new(1.0, 1.0));
}

/// DXF group 12: a dimension moved by an older AutoCAD keeps its `*D` block where it was and
/// the move in the insertion point, and the block draws translated by it. Extents follow the
/// drawing, not the stale block contents (#2634).
#[test]
fn dimension_insertion_point_moves_its_block_in_extents() {
    let moved = |ins: Vec3| {
        let mut d = Drawing::new_metric();
        let mut blk = Block::new("*D1");
        blk.entities.push(on_layer("0", line((850.0, 920.0), (860.0, 920.0)), 2));
        d.blocks.insert("*D1".into(), std::sync::Arc::new(blk));
        let dm = Dimension {
            kind: DimKind::Aligned,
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
            block: Some("*D1".into()),
            insertion_point: ins,
            overrides: Default::default(),
            assoc: Vec::new(),
            marks: Default::default(),
        };
        d.add(&Space::Model, Common::default(), EntityKind::Dimension(dm)).unwrap();
        d
    };
    // Without the offset the block's far-away contents reach the extents.
    assert!(moved(Vec3::ZERO).extents(&Space::Model).max.x > 800.0);
    // With it, the block draws at the definition points and the extents stay at the drawing.
    assert!(moved(Vec3::new(-850.0, -920.0, 0.0)).extents(&Space::Model).max.x < 20.0);
}

/// ZOOM Extents in AutoCAD 2024 (accoreconsole, EXTMIN/EXTMAX read back; AutoCAD pads them by a
/// few hundredths): a layer turned off counts and a frozen one does not, for an entity, for an
/// entity inside a block, and for a block reference itself.
#[test]
fn extents_count_layers_turned_off_as_autocad() {
    let mut d = Drawing::new_imperial();
    for (name, on, frozen) in [("OFFL", false, false), ("FRZ", true, true), ("BOFF", false, false), ("BFRZ", true, true)] {
        let mut l = Layer::new(name);
        (l.on, l.frozen) = (on, frozen);
        d.layers.push(l);
    }
    for (layer, b) in [("0", (10.0, 10.0)), ("OFFL", (100.0, 0.0)), ("FRZ", (0.0, 200.0))] {
        d.add(&Space::Model, Common { layer: layer.into(), ..Default::default() }, line((0.0, 0.0), b)).unwrap();
    }
    // AutoCAD: (-0.013, -0.009)…(100.027, 10.006).
    assert_eq!(extents_pair(&d), (Vec2::ZERO, Vec2::new(100.0, 10.0)));

    let mut d = Drawing::new_imperial();
    for (name, on, frozen) in [("FRZ", true, true), ("BOFF", false, false), ("BFRZ", true, true)] {
        let mut l = Layer::new(name);
        (l.on, l.frozen) = (on, frozen);
        d.layers.push(l);
    }
    let mut blk = Block::new("BX");
    blk.entities.push(on_layer("0", line((0.0, 0.0), (1.0, 1.0)), 1));
    blk.entities.push(on_layer("BOFF", line((0.0, 0.0), (50.0, 0.0)), 2));
    blk.entities.push(on_layer("BFRZ", line((0.0, 0.0), (0.0, 70.0)), 3));
    d.blocks.insert("BX".into(), std::sync::Arc::new(blk));
    let at = |x: f64| match plain_insert("BX") {
        EntityKind::Insert(i) => EntityKind::Insert(Insert { insert: Vec3::new(x, x, 0.0), ..i }),
        k => k,
    };
    d.add(&Space::Model, Common::default(), at(1000.0)).unwrap();
    d.add(&Space::Model, Common { layer: "FRZ".into(), ..Default::default() }, at(-500.0)).unwrap();
    // AutoCAD: (1000, 1000)…(1050, 1001).
    assert_eq!(extents_pair(&d), (Vec2::new(1000.0, 1000.0), Vec2::new(1050.0, 1001.0)));

    // An insert's attributes lie on their own layer, else on their definition's: one on a frozen
    // layer either way does not count, one on a layer turned off does.
    let mut d = Drawing::new_imperial();
    for (name, on, frozen) in [("IOFF", false, false), ("AOFF", false, false), ("AFRZ", true, true)] {
        let mut l = Layer::new(name);
        (l.on, l.frozen) = (on, frozen);
        d.layers.push(l);
    }
    let attrib = |tag: &str, at: (f64, f64), layer: Option<&str>| {
        let mut a = plain_attrib(tag);
        a.text.insert = Vec3::new(at.0, at.1, 0.0);
        a.props.layer = layer.map(str::to_string);
        a
    };
    let mut blk = Block::new("BA");
    blk.entities.push(on_layer("0", line((0.0, 0.0), (1.0, 1.0)), 1));
    blk.entities.push(on_layer("AFRZ", EntityKind::AttDef(plain_attrib("DEF")), 2));
    d.blocks.insert("BA".into(), std::sync::Arc::new(blk));
    let ins = match plain_insert("BA") {
        EntityKind::Insert(i) => {
            let attribs =
                vec![attrib("OWN", (0.0, 300.0), Some("AFRZ")), attrib("DEF", (0.0, -400.0), None), attrib("OFF", (40.0, 0.0), Some("AOFF"))];
            EntityKind::Insert(Insert { attribs, ..i })
        }
        k => k,
    };
    d.add(&Space::Model, Common { layer: "IOFF".into(), ..Default::default() }, ins).unwrap();
    let (min, max) = extents_pair(&d);
    assert!(min.y > -1.0 && max.y < 50.0 && max.x > 40.0, "{min:?} {max:?}");
}

#[test]
fn rays_and_xlines_do_not_stretch_extents() {
    // ZOOM Extents ignores infinite lines; real drawings carry stray rays millions of units away.
    let mut d = Drawing::new_imperial();
    d.add(&Space::Model, Common::default(), line((0.0, 0.0), (1.0, 1.0))).unwrap();
    let far = Vec3::new(-1_977_989.0, -1_952_638.0, 0.0);
    d.add(&Space::Model, Common::default(), EntityKind::Ray(RayLine { base: far, dir: Vec3::new(-0.7, -0.7, 0.0) })).unwrap();
    d.add(&Space::Model, Common::default(), EntityKind::XLine(RayLine { base: far, dir: Vec3::new(1.0, 0.0, 0.0) })).unwrap();
    let b = d.extents(&Space::Model);
    assert_eq!((b.min, b.max), (Vec2::ZERO, Vec2::new(1.0, 1.0)));
}

#[test]
fn inserts_of_missing_or_empty_blocks_do_not_stretch_extents() {
    // An unloaded xref or a purged definition draws nothing, so its insertion point is not an extent.
    let mut d = Drawing::new_imperial();
    d.add(&Space::Model, Common::default(), line((0.0, 0.0), (1.0, 1.0))).unwrap();
    let ins = |block: &str, x: f64, y: f64| {
        EntityKind::Insert(Insert {
            block: block.into(),
            insert: Vec3::new(x, y, 0.0),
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
    d.blocks.insert("Empty".into(), std::sync::Arc::new(Block::new("Empty")));
    d.add(&Space::Model, Common::default(), ins("Missing", -125_319.0, -79_990.0)).unwrap();
    d.add(&Space::Model, Common::default(), ins("Empty", 55_652.0, -3_448_576.0)).unwrap();
    let b = d.extents(&Space::Model);
    assert_eq!((b.min, b.max), (Vec2::ZERO, Vec2::new(1.0, 1.0)));
    // A block with geometry still counts.
    let mut full = Block::new("Full");
    full.entities.push(Entity::new(Handle(1), line((0.0, 0.0), (2.0, 2.0))));
    d.blocks.insert("Full".into(), std::sync::Arc::new(full));
    d.add(&Space::Model, Common::default(), ins("Full", 10.0, 10.0)).unwrap();
    assert_eq!(d.extents(&Space::Model).max, Vec2::new(12.0, 12.0));
}

#[test]
fn visible_attributes_of_a_missing_block_still_count() {
    // The renderer draws the attributes of a reference whose definition is missing, so they are
    // extents and selection targets, as with an empty definition. The insertion point still isn't.
    let attrib = |invisible: bool| Attrib {
        tag: "TAG".into(),
        text: Text {
            insert: Vec3::new(1000.0, 1000.0, 0.0),
            align_pt: None,
            height: 10.0,
            value: "hello".into(),
            rotation: 0.0,
            width_factor: 1.0,
            oblique: 0.0,
            style: "Standard".into(),
            halign: HAlign::Left,
            valign: VAlign::Baseline,
            backwards: false,
            upside_down: false,
        },
        invisible,
        constant: false,
        prompt: String::new(),
        props: Default::default(),
        multiline: None,
        modes: Default::default(),
    };
    let ins = |block: &str, attribs: Vec<Attrib>| {
        Entity::new(
            Handle(1),
            EntityKind::Insert(Insert {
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
            }),
        )
    };
    let mut d = Drawing::new_imperial();
    d.blocks.insert("Empty".into(), std::sync::Arc::new(Block::new("Empty")));
    let missing = entity_bounds(&d, &ins("Missing", vec![attrib(false)]), 0);
    let empty = entity_bounds(&d, &ins("Empty", vec![attrib(false)]), 0);
    assert!(!missing.is_empty());
    assert_eq!((missing.min, missing.max), (empty.min, empty.max));
    assert_eq!(missing.min, Vec2::new(1000.0, 1000.0));
    // Without a visible attribute there is nothing to measure.
    assert!(entity_bounds(&d, &ins("Missing", vec![]), 0).is_empty());
    assert!(entity_bounds(&d, &ins("Missing", vec![attrib(true)]), 0).is_empty());
}

#[test]
fn transform_arc_mirror_keeps_shape() {
    let mut k = EntityKind::Arc(Arc { center: Vec3::ZERO, radius: 1.0, start: 0.0, end: std::f64::consts::FRAC_PI_2 });
    k.transform(&Mat3::mirror(Vec2::ZERO, Vec2::Y));
    if let EntityKind::Arc(a) = k {
        let g = cadcraft_geom::Arc::new(a.center.xy(), a.radius, a.start, a.end);
        assert!(g.mid_point().near(Vec2::from_angle(3.0 * std::f64::consts::FRAC_PI_4), 1e-9));
    } else {
        panic!()
    }
}

#[test]
fn mirroring_a_rotated_dimension_reflects_its_direction() {
    let dim = |kind: DimKind, marks: DimMarks| {
        EntityKind::Dimension(Dimension {
            kind,
            defpt: Vec3::ZERO,
            text_mid: Vec3::ZERO,
            p13: Vec3::ZERO,
            p14: Vec3::new(7.071_067_811_865_475, 7.071_067_811_865_475, 0.0),
            p15: Vec3::ZERO,
            p16: Vec3::ZERO,
            text: String::new(),
            style: "Standard".into(),
            measurement: 10.0,
            text_rotation: 0.0,
            user_text_pos: false,
            block: None,
            insertion_point: Vec3::ZERO,
            overrides: Default::default(),
            assoc: vec![],
            marks,
        })
    };
    // A dimension line at 45° mirrored across the X axis runs at -45° (315°) and still measures 10.
    let mut k = dim(DimKind::Linear { rotation: std::f64::consts::FRAC_PI_4 }, DimMarks::default());
    k.transform(&Mat3::mirror(Vec2::ZERO, Vec2::X));
    let EntityKind::Dimension(d) = k else { panic!("a dimension") };
    let DimKind::Linear { rotation } = d.kind else { panic!("a linear dimension") };
    assert!((rotation - 7.0 * std::f64::consts::FRAC_PI_4).abs() < 1e-9, "{rotation}");
    let p2 = Vec2::new(7.071_067_811_865_475, -7.071_067_811_865_475);
    assert!((p2.dot(Vec2::from_angle(rotation)).abs() - 10.0).abs() < 1e-9, "the mirrored measurement");

    // Oblique extension lines reflect about the mirror line too (a 45° line here) instead of
    // being double-reflected (120° rather than 30°).
    let mut k = dim(DimKind::Aligned, DimMarks { oblique: Some(std::f64::consts::FRAC_PI_3), ..DimMarks::default() });
    k.transform(&Mat3::mirror(Vec2::ZERO, Vec2::new(1.0, 1.0)));
    let EntityKind::Dimension(d) = k else { panic!("a dimension") };
    assert!((d.marks.oblique.unwrap_or(0.0) - (std::f64::consts::FRAC_PI_2 - std::f64::consts::FRAC_PI_3)).abs() < 1e-9, "{:?}", d.marks.oblique);
}

#[test]
fn insert_bounds_with_cyclic_block_terminate() {
    let mut d = Drawing::new_imperial();
    let mut b = Block::new("A");
    b.entities.push(Entity::new(
        Handle(1),
        EntityKind::Insert(Insert {
            block: "A".into(),
            insert: Vec3::ZERO,
            scale: Vec3::new(1.0, 1.0, 1.0),
            rotation: 0.0,
            attribs: vec![],
            cols: 1,
            rows: 1,
            col_spacing: 0.0,
            row_spacing: 0.0,
            clip: None,
        }),
    ));
    b.entities.push(Entity::new(Handle(2), line((0.0, 0.0), (1.0, 1.0))));
    d.blocks.insert("A".into(), std::sync::Arc::new(b));
    let h = d
        .add(
            &Space::Model,
            Common::default(),
            EntityKind::Insert(Insert {
                block: "A".into(),
                insert: Vec3::new(5.0, 5.0, 0.0),
                scale: Vec3::new(2.0, 2.0, 1.0),
                rotation: 0.0,
                attribs: vec![],
                cols: 1,
                rows: 1,
                col_spacing: 0.0,
                row_spacing: 0.0,
                clip: None,
            }),
        )
        .unwrap();
    let e = d.entity(h).unwrap().clone();
    let bb = entity_bounds(&d, &e, 0);
    assert_eq!(bb.max, Vec2::new(7.0, 7.0));
}

#[test]
fn entity_serde_roundtrip() {
    let e = Entity::new(Handle(7), line((1.0, 2.0), (3.0, 4.0)));
    let s = serde_json::to_string(&e).unwrap();
    let back: Entity = serde_json::from_str(&s).unwrap();
    assert_eq!(e, back);
}

#[test]
fn paper_space_entities() {
    let mut d = Drawing::new_imperial();
    let h = d.add(&Space::Paper("Layout1".into()), Common::default(), line((0.0, 0.0), (1.0, 0.0))).unwrap();
    assert_eq!(d.space_of(h), Some(Space::Paper("Layout1".into())));
    assert!(d.remove_entity(h).is_some());
    assert_eq!(d.entity_count(), 0);
}

fn wide_pline(verts: &[(f64, f64, f64, f64, f64)], closed: bool, const_width: f64) -> Bounds2 {
    // (x, y, start width, end width, bulge) per vertex.
    let mut d = Drawing::new_metric();
    let vertices = verts.iter().map(|&(x, y, s, e, b)| PolyVertex { p: Vec2::new(x, y), bulge: b, start_width: s, end_width: e }).collect();
    let kind = EntityKind::LwPolyline(LwPolyline { vertices, closed, const_width, elevation: 0.0, plinegen: false });
    d.add(&Space::Model, Common::default(), kind).unwrap();
    d.extents(&Space::Model)
}

fn near_bounds(b: Bounds2, min: (f64, f64), max: (f64, f64)) -> bool {
    let close = |a: f64, b: f64| (a - b).abs() < 1e-9;
    close(b.min.x, min.0) && close(b.min.y, min.1) && close(b.max.x, max.0) && close(b.max.y, max.1)
}

/// #90: a polyline's extents enclose its drawn band, whether the width is constant or per segment.
#[test]
fn wide_polyline_extents_follow_the_band() {
    // The issue's cases: constant width, the same band from per-segment widths, a taper,
    // two segments of different widths, and a width on the open end vertex (which draws nothing).
    let b = wide_pline(&[(0.0, 0.0, 0.0, 0.0, 0.0), (10.0, 0.0, 0.0, 0.0, 0.0)], false, 2.0);
    assert!(near_bounds(b, (0.0, -1.0), (10.0, 1.0)), "{b:?}");
    let b = wide_pline(&[(0.0, 0.0, 2.0, 2.0, 0.0), (10.0, 0.0, 2.0, 2.0, 0.0)], false, 0.0);
    assert!(near_bounds(b, (0.0, -1.0), (10.0, 1.0)), "{b:?}");
    let b = wide_pline(&[(0.0, 0.0, 0.0, 4.0, 0.0), (10.0, 0.0, 4.0, 0.0, 0.0)], false, 0.0);
    assert!(near_bounds(b, (0.0, -2.0), (10.0, 2.0)), "{b:?}");
    let b = wide_pline(&[(0.0, 0.0, 2.0, 2.0, 0.0), (10.0, 0.0, 6.0, 6.0, 0.0), (20.0, 0.0, 0.0, 0.0, 0.0)], false, 0.0);
    assert!(near_bounds(b, (0.0, -3.0), (20.0, 3.0)), "{b:?}");
    let b = wide_pline(&[(0.0, 0.0, 0.0, 0.0, 0.0), (10.0, 0.0, 6.0, 6.0, 0.0)], false, 0.0);
    assert!(near_bounds(b, (0.0, 0.0), (10.0, 0.0)), "{b:?}");
    // A diagonal band: its exact corners, not the centre line padded by the half-width.
    let h = std::f64::consts::FRAC_1_SQRT_2;
    let b = wide_pline(&[(0.0, 0.0, 0.0, 0.0, 0.0), (10.0, 10.0, 0.0, 0.0, 0.0)], false, 2.0);
    assert!(near_bounds(b, (-h, -h), (10.0 + h, 10.0 + h)), "{b:?}");
    // A closed polyline's closing segment counts (here the only wide one).
    let sq = [(0.0, 0.0, 0.0, 0.0, 0.0), (10.0, 0.0, 0.0, 0.0, 0.0), (10.0, 10.0, 0.0, 0.0, 0.0), (0.0, 10.0, 2.0, 2.0, 0.0)];
    assert!(near_bounds(wide_pline(&sq, true, 0.0), (-1.0, 0.0), (10.0, 10.0)));
    assert!(near_bounds(wide_pline(&sq, false, 0.0), (0.0, 0.0), (10.0, 10.0)), "open: the end vertex starts no segment");
    // Non-finite or negative widths count as zero.
    let b = wide_pline(&[(0.0, 0.0, f64::NAN, f64::INFINITY, 0.0), (10.0, 0.0, 0.0, 0.0, 0.0)], false, 0.0);
    assert!(near_bounds(b, (0.0, 0.0), (10.0, 0.0)), "{b:?}");
    let b = wide_pline(&[(0.0, 0.0, -4.0, -4.0, 0.0), (10.0, 0.0, 0.0, 0.0, 0.0)], false, 0.0);
    assert!(near_bounds(b, (0.0, 0.0), (10.0, 0.0)), "{b:?}");
}

/// A wide arc segment reaches its outer edge (radius plus half the width), never less, and only
/// by the sampling tolerance more.
#[test]
fn wide_arc_segment_extents_reach_the_outer_edge() {
    // A half circle below the axis (bulge 1, counter-clockwise from (0,0) to (10,0)), radius 5.
    let exact_min = (-1.0, -6.0);
    let exact_max = (11.0, 0.0);
    for b in [
        wide_pline(&[(0.0, 0.0, 0.0, 0.0, 1.0), (10.0, 0.0, 0.0, 0.0, 0.0)], false, 2.0),
        wide_pline(&[(0.0, 0.0, 2.0, 2.0, 1.0), (10.0, 0.0, 0.0, 0.0, 0.0)], false, 0.0),
    ] {
        assert!(b.min.x <= exact_min.0 && b.min.y <= exact_min.1 && b.max.x >= exact_max.0 && b.max.y >= exact_max.1, "never smaller: {b:?}");
        assert!(
            b.min.x > exact_min.0 - 1e-3 && b.min.y > exact_min.1 - 1e-3 && b.max.x < exact_max.0 + 1e-3 && b.max.y < exact_max.1 + 1e-3,
            "tight: {b:?}"
        );
    }
    // A taper along the arc (0 to 4 wide): compared with a brute-force sampling of both band
    // edges, since the extremes of a tapering curve lie between the obvious points.
    let b = wide_pline(&[(0.0, 0.0, 0.0, 4.0, 1.0), (10.0, 0.0, 0.0, 0.0, 0.0)], false, 0.0);
    let mut exact = Bounds2::EMPTY;
    for k in 0..=100_000 {
        let t = f64::from(k) / 100_000.0;
        // Counter-clockwise from angle pi (the start, (0,0)) to 2 pi (the end, (10,0)).
        let a = std::f64::consts::PI * (1.0 + t);
        let dir = Vec2::new(a.cos(), a.sin());
        let h = 2.0 * t;
        exact.add(Vec2::new(5.0, 0.0) + dir * (5.0 + h));
        exact.add(Vec2::new(5.0, 0.0) + dir * (5.0 - h));
    }
    for (got, want, outward) in [(b.min.x, exact.min.x, -1.0), (b.min.y, exact.min.y, -1.0), (b.max.x, exact.max.x, 1.0), (b.max.y, exact.max.y, 1.0)]
    {
        let over = (got - want) * outward;
        assert!(over > -1e-6 && over < 1e-3, "got {b:?}, exact {exact:?}");
    }
}

fn plain_insert(block: &str) -> EntityKind {
    EntityKind::Insert(Insert {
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

/// An attribute (or its definition) `tag` at the origin, one unit high, reading "x".
fn plain_attrib(tag: &str) -> Attrib {
    Attrib {
        tag: tag.into(),
        text: Text {
            insert: Vec3::ZERO,
            align_pt: None,
            height: 1.0,
            value: "x".into(),
            rotation: 0.0,
            width_factor: 1.0,
            oblique: 0.0,
            style: "Standard".into(),
            halign: HAlign::Left,
            valign: VAlign::Baseline,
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

fn on_layer(layer: &str, kind: EntityKind, h: u64) -> Entity {
    Entity { handle: Handle(h), common: Common { layer: layer.into(), ..Default::default() }, kind }
}

/// Model space with one insert of a block holding a near line (0,0)-(1,1) plus `extra`.
fn drawing_with_block(extra: Entity) -> Drawing {
    let mut d = Drawing::new_imperial();
    let mut blk = Block::new("B");
    blk.entities.push(Entity::new(Handle(1), line((0.0, 0.0), (1.0, 1.0))));
    blk.entities.push(extra);
    d.blocks.insert("B".into(), std::sync::Arc::new(blk));
    d.add(&Space::Model, Common::default(), plain_insert("B")).unwrap();
    d
}

fn far_line(layer: &str) -> Entity {
    on_layer(layer, line((5000.0, 5000.0), (6000.0, 6000.0)), 2)
}

fn extents_pair(d: &Drawing) -> (Vec2, Vec2) {
    let b = d.extents(&Space::Model);
    (b.min, b.max)
}

/// #706: block A reaches B once through a chain of 14 blocks (B at depth 15, its line's block E at
/// 16, past the limit) and once directly (B at depth 1). `children` picks which of the two A holds.
fn deep_and_shallow(children: &[&str]) -> Drawing {
    let mut d = Drawing::new_imperial();
    let mut add = |name: &str, kids: Vec<EntityKind>| {
        let mut blk = Block::new(name);
        for (i, k) in kids.into_iter().enumerate() {
            blk.entities.push(Entity::new(Handle(i as u64 + 1), k));
        }
        d.blocks.insert(name.into(), std::sync::Arc::new(blk));
    };
    add("E", vec![line((1000.0, 1000.0), (2000.0, 1000.0))]);
    add("B", vec![plain_insert("E")]);
    for i in 1..=14 {
        let next = if i == 14 { "B".to_string() } else { format!("C{}", i + 1) };
        add(&format!("C{i}"), vec![plain_insert(&next)]);
    }
    add("A", children.iter().map(|c| plain_insert(c)).collect());
    d.add(&Space::Model, Common::default(), plain_insert("A")).unwrap();
    d
}

#[test]
fn deep_block_visit_does_not_hide_a_shallow_reference() {
    let line = (Vec2::new(1000.0, 1000.0), Vec2::new(2000.0, 1000.0));
    // Control: past the limit, the deep path alone contributes nothing.
    assert!(deep_and_shallow(&["C1"]).extents(&Space::Model).is_empty());
    assert_eq!(extents_pair(&deep_and_shallow(&["B"])), line);
    assert_eq!(extents_pair(&deep_and_shallow(&["B", "C1"])), line);
    assert_eq!(extents_pair(&deep_and_shallow(&["C1", "B"])), line);
}

#[test]
fn block_entity_with_invisible_flag_is_ignored_in_insert_extents() {
    let mut far = far_line("0");
    far.common.visible = false;
    let d = drawing_with_block(far);
    assert_eq!(extents_pair(&d), (Vec2::ZERO, Vec2::new(1.0, 1.0)));
    // Control: the same entity visible does count.
    let d = drawing_with_block(far_line("0"));
    assert_eq!(d.extents(&Space::Model).max, Vec2::new(6000.0, 6000.0));
}

#[test]
fn a_visible_constant_attribute_definition_counts_in_insert_extents() {
    // #3413: a reference draws a constant definition's value, so its extents reach it.
    let def = |constant: bool, invisible: bool| {
        let mut a = plain_attrib("C");
        a.text.insert = Vec3::new(0.0, 50.0, 0.0);
        (a.constant, a.invisible) = (constant, invisible);
        Entity::new(Handle(2), EntityKind::AttDef(a))
    };
    let near = extents_pair(&drawing_with_block(def(false, false))).1;
    assert!(extents_pair(&drawing_with_block(def(true, false))).1.y > near.y + 40.0);
    // An invisible constant one, like a variable one, does not count.
    assert_eq!(extents_pair(&drawing_with_block(def(true, true))).1, near);
}

#[test]
fn block_entity_on_frozen_layer_is_ignored_and_on_a_layer_turned_off_counts() {
    let mut d = drawing_with_block(far_line("Hidden"));
    assert!(d.layer("Hidden").is_none(), "block contents do not create layers");
    let mut layer = Layer::new("Hidden");
    layer.frozen = true;
    d.layers.push(layer);
    assert_eq!(extents_pair(&d), (Vec2::ZERO, Vec2::new(1.0, 1.0)));
    // Thawed but turned off, it counts.
    let l = d.layer_mut("Hidden").unwrap();
    l.frozen = false;
    l.on = false;
    assert_eq!(d.extents(&Space::Model).max, Vec2::new(6000.0, 6000.0));
}

#[test]
fn block_entity_on_layer_zero_counts_even_if_layer_zero_is_off_or_missing() {
    // Layer "0" takes the insert's layer, which the caller has already checked; so it counts here.
    // The insert itself sits on layer "Vis".
    let mut d = Drawing::new_imperial();
    d.add(&Space::Model, Common { layer: "Vis".into(), ..Default::default() }, plain_insert("B")).unwrap();
    let mut blk = Block::new("B");
    blk.entities.push(far_line("0"));
    d.blocks.insert("B".into(), std::sync::Arc::new(blk));
    // Layer 0 switched off.
    d.layer_mut("0").unwrap().on = false;
    assert_eq!(d.extents(&Space::Model).max, Vec2::new(6000.0, 6000.0));
    // Layer 0 frozen.
    let l = d.layer_mut("0").unwrap();
    l.on = true;
    l.frozen = true;
    assert_eq!(d.extents(&Space::Model).max, Vec2::new(6000.0, 6000.0));
    // Layer 0 not defined at all.
    d.layers.retain(|l| l.name != "0");
    assert!(d.layer("0").is_none());
    assert_eq!(d.extents(&Space::Model).max, Vec2::new(6000.0, 6000.0));
}

#[test]
fn a_nested_reference_on_a_layer_that_is_off_leaves_out_what_it_has_on_layer_zero() {
    // Each outer block holds a near line and a reference to INNER; INNER has a far line on layer 0 (which takes
    // the reference's layer) and one on its own layer. The reference sits on a layer that is off or on.
    let mut d = Drawing::new_imperial();
    let mut off = Layer::new("Off");
    off.on = false;
    d.layers.push(off);
    d.layers.push(Layer::new("On"));
    d.layers.push(Layer::new("Own"));
    let mut inner = Block::new("INNER");
    inner.entities.push(far_line("0"));
    inner.entities.push(on_layer("Own", line((-300.0, -300.0), (-200.0, -200.0)), 3));
    d.blocks.insert("INNER".into(), std::sync::Arc::new(inner));
    for (name, layer) in [("OUT_OFF", "Off"), ("OUT_ON", "On")] {
        let mut outer = Block::new(name);
        outer.entities.push(Entity::new(Handle(1), line((0.0, 0.0), (1.0, 1.0))));
        outer.entities.push(on_layer(layer, plain_insert("INNER"), 4));
        d.blocks.insert(name.into(), std::sync::Arc::new(outer));
    }
    let reference = |name: &str| Entity::new(Handle(9), plain_insert(name));
    // One cache for both, the one that is off asked first: its measure of INNER must not answer
    // for the reference on a layer that is on.
    let mut cache = BlockBoundsCache::default();
    let (off, on) = (reference("OUT_OFF"), reference("OUT_ON"));
    let hidden = entity_bounds_cached(&d, &off, 0, &mut cache);
    let shown = entity_bounds_cached(&d, &on, 0, &mut cache);
    // The part on its own layer counts either way, the one on layer 0 only where its layer is on.
    assert_eq!((hidden.min, hidden.max), (Vec2::new(-300.0, -300.0), Vec2::new(1.0, 1.0)));
    assert_eq!((shown.min, shown.max), (Vec2::new(-300.0, -300.0), Vec2::new(6000.0, 6000.0)));
    // The drawing's extents count a layer that is off, layer 0 parts included.
    assert_eq!(extent_bounds(&d, &off).max, Vec2::new(6000.0, 6000.0));
}

#[test]
fn a_reference_dimension_or_proxy_in_a_reference_on_a_layer_that_is_off_takes_its_own_layer_for_layer_zero() {
    // OFF_REF (on a layer that is off) holds, on layer 0, a reference to INNER, and on layer Own a
    // dimension and a proxy, each with a far line on layer 0 in its block or graphics. INNER has a
    // far line on layer 0 and one on Own. A reference on layer 0 takes the layer that is off, so
    // its layer-0 line stays out but its Own line counts; a dimension or proxy on Own takes Own for
    // its layer-0 line, which counts.
    let mut d = Drawing::new_imperial();
    let mut off = Layer::new("Off");
    off.on = false;
    d.layers.push(off);
    d.layers.push(Layer::new("Own"));
    let mut inner = Block::new("INNER");
    inner.entities.push(far_line("0"));
    inner.entities.push(on_layer("Own", line((-300.0, -300.0), (-200.0, -200.0)), 3));
    d.blocks.insert("INNER".into(), std::sync::Arc::new(inner));
    let mut dim_block = Block::new("*D1");
    dim_block.entities.push(on_layer("0", line((0.0, 7000.0), (1.0, 7001.0)), 5));
    d.blocks.insert("*D1".into(), std::sync::Arc::new(dim_block));
    let dim = EntityKind::Dimension(Dimension {
        kind: DimKind::Linear { rotation: 0.0 },
        defpt: Vec3::ZERO,
        text_mid: Vec3::ZERO,
        p13: Vec3::ZERO,
        p14: Vec3::ZERO,
        p15: Vec3::ZERO,
        p16: Vec3::ZERO,
        text: String::new(),
        style: "Standard".into(),
        measurement: 1.0,
        text_rotation: 0.0,
        user_text_pos: false,
        block: Some("*D1".into()),
        overrides: Default::default(),
        assoc: vec![],
        marks: Default::default(),
        insertion_point: Vec3::ZERO,
    });
    let proxy = EntityKind::Unknown(Unknown {
        dxf_type: "ACAD_PROXY_ENTITY".into(),
        tags: Vec::new(),
        graphics: vec![on_layer("0", line((0.0, -7000.0), (1.0, -6999.0)), 6)],
    });
    let mut outer = Block::new("OFF_REF");
    outer.entities.push(on_layer("0", plain_insert("INNER"), 4));
    outer.entities.push(on_layer("Own", dim, 7));
    outer.entities.push(on_layer("Own", proxy, 8));
    d.blocks.insert("OFF_REF".into(), std::sync::Arc::new(outer));
    let mut e = Entity::new(Handle(9), plain_insert("OFF_REF"));
    e.common.layer = "Off".into();
    let b = entity_bounds(&d, &e, 0);
    // INNER's Own line, the dimension's and the proxy's layer-0 lines count; INNER's layer-0 line not.
    assert_eq!((b.min.x, b.min.y), (-300.0, -7000.0));
    assert!(b.max.y > 7000.0 && b.max.x < 100.0, "{b:?}");
}

#[test]
fn block_entity_on_undefined_layer_counts() {
    // An unknown layer name is not hidden (is_none_or).
    let d = drawing_with_block(far_line("Nowhere"));
    assert!(d.layer("Nowhere").is_none());
    assert_eq!(d.extents(&Space::Model).max, Vec2::new(6000.0, 6000.0));
}

#[test]
fn attdef_in_block_is_ignored_in_insert_extents() {
    let attdef = Entity::new(
        Handle(2),
        EntityKind::AttDef(Attrib {
            tag: "TAG".into(),
            text: Text {
                insert: Vec3::new(5000.0, 5000.0, 0.0),
                align_pt: None,
                height: 1.0,
                value: "x".into(),
                rotation: 0.0,
                width_factor: 1.0,
                oblique: 0.0,
                style: "Standard".into(),
                halign: HAlign::Left,
                valign: VAlign::Baseline,
                backwards: false,
                upside_down: false,
            },
            invisible: false,
            constant: false,
            prompt: String::new(),
            props: Default::default(),
            multiline: None,
            modes: Default::default(),
        }),
    );
    let d = drawing_with_block(attdef);
    assert_eq!(extents_pair(&d), (Vec2::ZERO, Vec2::new(1.0, 1.0)));
}

fn text_kind(value: &str) -> EntityKind {
    EntityKind::Text(Text {
        insert: Vec3::new(10.0, 10.0, 0.0),
        align_pt: None,
        height: 2.0,
        value: value.into(),
        rotation: 0.0,
        width_factor: 1.0,
        oblique: 0.0,
        style: "Standard".into(),
        halign: HAlign::Left,
        valign: VAlign::Baseline,
        backwards: false,
        upside_down: false,
    })
}

fn mtext_kind(contents: &str) -> EntityKind {
    EntityKind::MText(MText {
        insert: Vec3::new(10.0, 10.0, 0.0),
        height: 2.0,
        width: 0.0,
        attach: 1,
        rotation: 0.0,
        style: "Standard".into(),
        contents: contents.into(),
        line_spacing: 1.0,
        line_spacing_exact: false,
        columns: None,
        background: None,
    })
}

#[test]
fn blank_text_and_mtext_have_no_bounds() {
    let d = Drawing::new_imperial();
    for s in ["", " ", "   ", "\t \n", "\\~", " \\~ \\~", "\u{a0}"] {
        for kind in [text_kind(s), mtext_kind(s)] {
            let b = entity_bounds(&d, &Entity::new(Handle(1), kind), 0);
            assert!(b.is_empty(), "{s:?} should have empty bounds");
        }
    }
    // Blank texts do not stretch the drawing extents either.
    let mut d = Drawing::new_imperial();
    d.add(&Space::Model, Common::default(), line((0.0, 0.0), (1.0, 1.0))).unwrap();
    d.add(&Space::Model, Common::default(), text_kind(" \\~")).unwrap();
    d.add(&Space::Model, Common::default(), mtext_kind("")).unwrap();
    assert_eq!(extents_pair(&d), (Vec2::ZERO, Vec2::new(1.0, 1.0)));
}

#[test]
fn non_blank_text_and_mtext_have_bounds() {
    let d = Drawing::new_imperial();
    for kind in [text_kind("Hi"), text_kind(" a "), mtext_kind("Hi"), mtext_kind("a\\Pb"), mtext_kind("\\~x")] {
        let b = entity_bounds(&d, &Entity::new(Handle(1), kind.clone()), 0);
        assert!(!b.is_empty(), "{kind:?} should have bounds");
    }
}

#[test]
fn invisible_dimblock_entity_is_ignored_in_dimension_extents() {
    // Dynamic blocks keep dimensional constraints on layer *ADSK_CONSTRAINTS (group 60 = 1).
    let dim = |d: &mut Drawing, far: Entity| {
        let mut blk = Block::new("*D1");
        blk.entities.push(Entity::new(Handle(1), line((0.0, 0.0), (1.0, 0.0))));
        blk.entities.push(far);
        d.blocks.insert("*D1".into(), std::sync::Arc::new(blk));
        d.add(
            &Space::Model,
            Common::default(),
            EntityKind::Dimension(Dimension {
                kind: DimKind::Linear { rotation: 0.0 },
                defpt: Vec3::new(1.0, 1.0, 0.0),
                text_mid: Vec3::new(0.5, 1.0, 0.0),
                p13: Vec3::ZERO,
                p14: Vec3::new(1.0, 0.0, 0.0),
                p15: Vec3::ZERO,
                p16: Vec3::ZERO,
                text: String::new(),
                style: "Standard".into(),
                measurement: 1.0,
                text_rotation: 0.0,
                user_text_pos: false,
                block: Some("*D1".into()),
                overrides: Default::default(),
                assoc: vec![],
                marks: Default::default(),
                insertion_point: Vec3::ZERO,
            }),
        )
        .unwrap();
    };
    // Invisible flag.
    let mut d = Drawing::new_imperial();
    let mut hidden = on_layer("*ADSK_CONSTRAINTS", line((5000.0, 5000.0), (6000.0, 6000.0)), 2);
    hidden.common.visible = false;
    dim(&mut d, hidden);
    assert!(d.extents(&Space::Model).max.x < 100.0);
    // Hidden by its layer state (frozen; a layer turned off still counts).
    let mut d = Drawing::new_imperial();
    let mut l = Layer::new("*ADSK_CONSTRAINTS");
    l.frozen = true;
    d.layers.push(l);
    dim(&mut d, on_layer("*ADSK_CONSTRAINTS", line((5000.0, 5000.0), (6000.0, 6000.0)), 2));
    assert!(d.extents(&Space::Model).max.x < 100.0);
    // Control: a visible far entity does count.
    let mut d = Drawing::new_imperial();
    dim(&mut d, far_line("0"));
    assert_eq!(d.extents(&Space::Model).max, Vec2::new(6000.0, 6000.0));
}

#[test]
fn space_names_its_tab() {
    assert!(!Space::Model.is_paper());
    assert_eq!(Space::Model.layout(), None);
    assert_eq!(Space::Model.tab_name(), "Model");
    let p = Space::Paper("Sheet A".into());
    assert!(p.is_paper());
    assert_eq!(p.layout(), Some("Sheet A"));
    assert_eq!(p.tab_name(), "Sheet A");
}

#[test]
fn rotating_a_gradient_hatch_turns_its_gradient() {
    let mut k = EntityKind::Hatch(Hatch {
        pattern: "SOLID".into(),
        solid: true,
        loops: vec![],
        scale: 1.0,
        angle: 0.0,
        associative: false,
        style: 0,
        elevation: 0.0,
        gradient: Some(Gradient {
            name: "LINEAR".into(),
            color1: crate::color::Color::Index(5),
            color2: crate::color::Color::Index(7),
            angle: std::f64::consts::FRAC_PI_4,
            centered: true,
        }),
        origin: Vec2::ZERO,
        background: None,
        pattern_lines: vec![],
        pixel_size: None,
    });
    k.transform(&Mat3::rotate(std::f64::consts::FRAC_PI_2));
    let EntityKind::Hatch(h) = k else { panic!("a hatch") };
    let g = h.gradient.expect("the gradient");
    assert!((g.angle - 3.0 * std::f64::consts::FRAC_PI_4).abs() < 1e-9, "the gradient angle follows the rotation: {:?}", g.angle);
    assert!((h.angle - std::f64::consts::FRAC_PI_2).abs() < 1e-9, "the pattern angle too: {:?}", h.angle);
}

#[test]
fn mirroring_a_gradient_hatch_reflects_its_angles() {
    // A mirror is not a rotation: a 45-degree direction reflected about the line it runs along
    // stays 45 degrees, and about the X axis it becomes -45 degrees.
    let hatch = |angle: f64| {
        EntityKind::Hatch(Hatch {
            pattern: "SOLID".into(),
            solid: true,
            loops: vec![],
            scale: 1.0,
            angle,
            associative: false,
            style: 0,
            elevation: 0.0,
            gradient: Some(Gradient {
                name: "LINEAR".into(),
                color1: crate::color::Color::Index(5),
                color2: crate::color::Color::Index(7),
                angle,
                centered: true,
            }),
            origin: Vec2::ZERO,
            background: None,
            pattern_lines: vec![],
            pixel_size: None,
        })
    };
    let quarter = std::f64::consts::FRAC_PI_4;
    let mut k = hatch(quarter);
    k.transform(&Mat3::mirror(Vec2::ZERO, Vec2::new(1.0, 1.0)));
    let EntityKind::Hatch(h) = k else { panic!("a hatch") };
    let g = h.gradient.expect("the gradient");
    assert!((h.angle - quarter).abs() < 1e-9, "the pattern angle: {:?}", h.angle);
    assert!((g.angle - quarter).abs() < 1e-9, "the gradient angle: {:?}", g.angle);

    let mut k = hatch(quarter);
    k.transform(&Mat3::mirror(Vec2::ZERO, Vec2::X));
    let EntityKind::Hatch(h) = k else { panic!("a hatch") };
    let g = h.gradient.expect("the gradient");
    let down = cadcraft_geom::norm_angle(-quarter);
    assert!((h.angle - down).abs() < 1e-9, "the pattern angle: {:?}", h.angle);
    assert!((g.angle - down).abs() < 1e-9, "the gradient angle: {:?}", g.angle);

    // Hemispherical and off-centre spherical gradients reflect their highlight side too (EXPLODE of
    // a mirrored block).
    for (name, centered, axis, ocs_deg, want_deg) in [
        ("HEMISPHERICAL", true, Vec2::Y, 0.0_f64, 0.0_f64),
        ("INVHEMISPHERICAL", true, Vec2::Y, 45.0, 315.0),
        ("HEMISPHERICAL", true, Vec2::X, 0.0, 180.0),
        ("SPHERICAL", false, Vec2::Y, 0.0, 270.0),
        ("INVSPHERICAL", false, Vec2::Y, 315.0, 315.0),
        ("SPHERICAL", false, Vec2::X, 0.0, 90.0),
    ] {
        let mut k = EntityKind::Hatch(Hatch {
            gradient: Some(Gradient {
                name: name.into(),
                color1: crate::color::Color::Index(5),
                color2: crate::color::Color::Index(7),
                angle: ocs_deg.to_radians(),
                centered,
            }),
            ..match hatch(ocs_deg.to_radians()) {
                EntityKind::Hatch(h) => h,
                _ => panic!("a hatch"),
            }
        });
        k.transform(&Mat3::mirror(Vec2::ZERO, axis));
        let EntityKind::Hatch(h) = k else { panic!("a hatch") };
        let g = h.gradient.expect("the gradient");
        let off = cadcraft_geom::norm_angle(g.angle - want_deg.to_radians() + std::f64::consts::PI) - std::f64::consts::PI;
        assert!(off.abs() < 1e-9, "{name} centered={centered} at {ocs_deg}°: got {}°, want {want_deg}°", g.angle.to_degrees());
    }
}

#[test]
fn mirroring_a_file_defined_hatch_pattern_reflects_its_line_families() {
    // A family is kept from its hatch: its angle is added to the hatch's, and its base point and
    // offset are turned by the hatch's angle and scaled. That is how the renderer draws it.
    let drawn = |h: &Hatch, l: &crate::library::PatternLine| {
        let ang = l.angle.to_radians() + h.angle;
        let base = h.origin + Vec2::new(l.origin.0, l.origin.1).rotate(h.angle) * h.scale;
        (base, Vec2::new(1.0, 0.0).rotate(ang), Vec2::new(l.delta.0, l.delta.1).rotate(ang) * h.scale)
    };
    let hatch = || Hatch {
        pattern: "ORIGINAL".into(),
        solid: false,
        loops: vec![],
        scale: 2.0,
        angle: std::f64::consts::FRAC_PI_4,
        associative: false,
        style: 0,
        elevation: 0.0,
        gradient: None,
        origin: Vec2::new(2.0, 3.0),
        background: None,
        pattern_lines: vec![crate::library::PatternLine { angle: 45.0, origin: (1.0, 2.0), delta: (3.0, 4.0), dashes: vec![], file: None }],
        pixel_size: None,
    };

    // Across any mirror line, through any point: the family drawn after the mirror is the mirror
    // image of the family drawn before it, so its lines fall on the reflected boundary.
    let family = || crate::library::PatternLine { angle: 45.0, origin: (1.0, 2.0), delta: (3.0, 4.0), dashes: vec![], file: None };
    let (b, d, o) = drawn(&hatch(), &family());
    for m in [
        Mat3::mirror(Vec2::ZERO, Vec2::X),
        Mat3::mirror(Vec2::ZERO, Vec2::new(1.0, 1.0)),
        Mat3::mirror(Vec2::new(5.0, 7.0), Vec2::new(3.0_f64.sqrt(), 1.0)),
        Mat3::mirror(Vec2::new(-3.0, 2.0), Vec2::Y),
    ] {
        let mut k = EntityKind::Hatch(hatch());
        k.transform(&m);
        let EntityKind::Hatch(h) = k else { panic!("a hatch") };
        let (b2, d2, o2) = drawn(&h, &h.pattern_lines[0]);
        assert!(b2.near(m.apply(b), 1e-9), "{m:?}: the base point: {b2:?} against {:?}", m.apply(b));
        assert!(d2.near(m.apply_vec(d), 1e-9), "{m:?}: the direction: {d2:?} against {:?}", m.apply_vec(d));
        assert!(o2.near(m.apply_vec(o), 1e-9), "{m:?}: the offset: {o2:?} against {:?}", m.apply_vec(o));
    }

    // The owner's example, at scale 1: a hatch and a family both at 45 degrees draw vertical
    // lines. Mirrored across the X axis the hatch turns to -45 degrees and the family to -45
    // degrees of it, so the lines stay vertical; its base point and offset follow.
    let mut k = EntityKind::Hatch(hatch());
    if let EntityKind::Hatch(h) = &mut k {
        h.scale = 1.0;
    }
    k.transform(&Mat3::mirror(Vec2::ZERO, Vec2::X));
    let EntityKind::Hatch(h) = k else { panic!("a hatch") };
    let l = &h.pattern_lines[0];
    assert!(Vec2::new(1.0, 0.0).rotate(l.angle.to_radians() + h.angle).near(Vec2::new(0.0, -1.0), 1e-9), "the lines stay vertical");
    assert!((l.angle + 45.0).abs() < 1e-9, "the family angle: {}", l.angle);
    // Kept in [0, 360): -45 degrees is 315.
    assert!((h.angle.to_degrees() - 315.0).abs() < 1e-9, "the hatch angle: {}", h.angle);
    assert!(Vec2::new(l.origin.0, l.origin.1).near(Vec2::new(1.0, -2.0), 1e-9), "the family origin: {:?}", l.origin);
    assert!(Vec2::new(l.delta.0, l.delta.1).near(Vec2::new(3.0, -4.0), 1e-9), "the family offset: {:?}", l.delta);
    assert!(h.origin.near(Vec2::new(2.0, -3.0), 1e-9), "the hatch origin: {:?}", h.origin);
}

#[test]
fn new_handles_skip_the_files_object_handles() {
    let mut d = Drawing::new_metric();
    let next = d.handseed;
    let f = std::sync::Arc::make_mut(&mut d.foreign);
    f.handles.insert(Handle(next), ("LAYER".into(), "0".into()));
    f.handles.insert(Handle(next + 1), ("NOD".into(), String::new()));
    assert_eq!(d.new_handle(), Handle(next + 2));
    assert_eq!(d.new_handle(), Handle(next + 3));
}

/// In the reserved band a new handle skips the file's kept object handles (#2514) and the handles
/// objects hold in model space, a layout and a block definition, or that a file record reserved
/// (#913); off the top of the range it goes on at the bottom of the band. HANDSEED reports the
/// handle `new_handle` takes.
#[test]
fn new_handles_in_the_reserved_band_skip_every_held_handle_and_wrap() {
    let mut d = Drawing::new_metric();
    let top = u64::MAX;
    d.model.push(Entity::new(Handle(top - 4), line((0.0, 0.0), (1.0, 0.0))));
    let mut sheet = Layout::new("Sheet", 1);
    sheet.entities.push(Entity::new(Handle(top - 3), line((0.0, 0.0), (1.0, 0.0))));
    d.layouts.push(sheet);
    let mut b = Block::new("B");
    b.entities.push(Entity::new(Handle(top - 2), line((0.0, 0.0), (1.0, 0.0))));
    d.blocks.insert("B".into(), std::sync::Arc::new(b));
    std::sync::Arc::make_mut(&mut d.foreign).handles.insert(Handle(top - 1), ("LAYER".into(), "0".into()));
    d.reserve_handle(Handle(top));
    d.model.push(Entity::new(Handle(HANDLE_LIMIT), line((0.0, 0.0), (1.0, 0.0))));
    d.handseed = top - 5;
    assert_eq!(d.new_handle(), Handle(top - 5));
    assert_eq!(d.next_handle(), Handle(HANDLE_LIMIT + 1), "a held handle was offered");
    assert_eq!(d.new_handle(), Handle(HANDLE_LIMIT + 1));
    assert_eq!(d.handseed, HANDLE_LIMIT + 2);
    // The wrap starts the next pass: the next handle follows the seed, and it counts as given
    // out.
    let next = d.new_handle();
    assert_eq!(next, Handle(HANDLE_LIMIT + 2));
    assert!(d.passed_over.is_empty() && d.gave_out(next), "{:?}", d.passed_over);
    // Handle 0 means "no handle" in a file; a seed there moves on. (A fresh drawing: this one's
    // handle floor already stands at the top of the band.)
    let mut d = Drawing::new_metric();
    d.handseed = 0;
    assert_eq!(d.new_handle(), Handle(1));
}

/// The top handle is given out once: the seed after it goes on at the band's start in the next
/// pass, so the next handle is not the top one again.
#[test]
fn the_top_handle_is_given_out_once() {
    let mut d = Drawing::new_metric();
    d.handseed = u64::MAX - 1;
    let hs = [d.new_handle(), d.new_handle(), d.new_handle()];
    assert_eq!(hs, [Handle(u64::MAX - 1), Handle(u64::MAX), Handle(HANDLE_LIMIT)]);
}

/// An undo step from before the wrap (#4010): the copy with the seed at the top does not give the
/// top handle out again once a later copy took it and went on at the band's start.
#[test]
fn an_older_copy_at_the_top_gives_out_no_handle_a_later_one_did_past_the_wrap() {
    let mut d = Drawing::new_metric();
    d.handseed = u64::MAX;
    let before = d.clone();
    let top = d.new_handle();
    assert_eq!(top, Handle(u64::MAX));
    d.model.push(Entity::new(top, line((0.0, 0.0), (1.0, 0.0))));
    let band = d.new_handle();
    assert_eq!(band, Handle(HANDLE_LIMIT));
    let mut older = before.clone();
    assert_eq!(older.next_handle(), Handle(HANDLE_LIMIT + 1), "HANDSEED offers a handle given out");
    let next = older.new_handle();
    assert_eq!(next, Handle(HANDLE_LIMIT + 1));
    assert!(older.gave_out(next) && !older.gave_out(top) && !older.gave_out(band), "{:?}", older.passed_over);
    // Another copy from before the wrap goes on after that one.
    assert_eq!(before.clone().new_handle(), Handle(HANDLE_LIMIT + 2));
}

/// The same inside the reserved band: a file whose `$HANDSEED` is [`HANDLE_LIMIT`], a line, an
/// undo, another line. The second line does not take the first one's handle (#4010).
#[test]
fn an_older_copy_in_the_reserved_band_gives_out_no_handle_a_later_one_did() {
    let mut d = Drawing::new_metric();
    d.handseed = HANDLE_LIMIT;
    let before = d.clone();
    let first = d.new_handle();
    d.model.push(Entity::new(first, line((0.0, 0.0), (1.0, 0.0))));
    let mut older = before.clone();
    let second = older.new_handle();
    assert_ne!(second, first);
    assert!(older.gave_out(second) && !older.gave_out(first));
}

/// An older copy of a drawing (an undo step) gives out no handle a later copy gave out, and knows
/// it did not give those out itself (#4010).
#[test]
fn an_older_copy_gives_out_no_handle_a_later_one_did() {
    let mut d = Drawing::new_imperial();
    let before = d.clone();
    let taken = d.new_handle();
    assert!(d.gave_out(taken));
    let mut older = before.clone();
    let next = older.new_handle();
    assert!(next > taken);
    assert!(!older.gave_out(taken), "the older copy never had {taken:?}");
    assert!(older.gave_out(next));
    // The floor is history, not content: a copy that went on still equals one that did not.
    let (mut a, b) = (before.clone(), before.clone());
    a.new_handle();
    a.handseed = b.handseed;
    a.passed_over.clone_from(&b.passed_over);
    assert_eq!(a, b);
}

/// A detached copy is a drawing of its own: handles given out in either leave the other's next
/// handle as it was.
#[test]
fn a_detached_copy_keeps_its_own_floor() {
    let mut d = Drawing::new_imperial();
    d.new_handle();
    let mut copy = d.clone();
    copy.detach_floor();
    let next = copy.next_handle();
    for _ in 0..3 {
        d.new_handle();
    }
    assert_eq!(copy.next_handle(), next);
    copy.new_handle();
    let mine = d.next_handle();
    copy.new_handle();
    assert_eq!(d.next_handle(), mine);
}

/// Several spellings of one DIM field apply once, the last in the map's order, and none is rejected.
#[test]
fn dim_style_spellings_of_one_field_apply_once() {
    let mut st = DimStyle::default();
    let m = serde_json::json!({ "textHeight": 2.5, "TEXTHEIGHT": 3.5, "DIMTXT": 4.5 });
    let m = m.as_object().unwrap();
    let want = m.values().next_back().and_then(serde_json::Value::as_f64).unwrap();
    assert!(st.apply_fields(m).is_empty());
    assert_eq!(st.text_height, want);
}

/// A dimension's block in a parent block: `first` the dimension, or the reference to the same
/// block "B" (a line and a visible constant attribute definition at y = 50).
fn parent_of_dimension_and_insert(dimension_first: bool) -> Drawing {
    // Only "P" is referenced from model space, so "B" is measured inside it and nowhere else.
    let mut d = Drawing::new_imperial();
    let mut b = Block::new("B");
    b.entities.push(Entity::new(Handle(1), line((0.0, 0.0), (1.0, 1.0))));
    let mut a = plain_attrib("C");
    a.text.insert = Vec3::new(0.0, 50.0, 0.0);
    a.constant = true;
    b.entities.push(Entity::new(Handle(2), EntityKind::AttDef(a)));
    d.blocks.insert("B".into(), std::sync::Arc::new(b));
    let dim = EntityKind::Dimension(Dimension {
        kind: DimKind::Linear { rotation: 0.0 },
        defpt: Vec3::new(1.0, 1.0, 0.0),
        text_mid: Vec3::new(0.5, 1.0, 0.0),
        p13: Vec3::ZERO,
        p14: Vec3::new(1.0, 0.0, 0.0),
        p15: Vec3::ZERO,
        p16: Vec3::ZERO,
        text: String::new(),
        style: "Standard".into(),
        measurement: 1.0,
        text_rotation: 0.0,
        user_text_pos: false,
        block: Some("B".into()),
        overrides: Default::default(),
        assoc: vec![],
        marks: Default::default(),
        insertion_point: Vec3::ZERO,
    });
    let mut kids = vec![dim, plain_insert("B")];
    if !dimension_first {
        kids.reverse();
    }
    let mut parent = Block::new("P");
    for (i, k) in kids.into_iter().enumerate() {
        parent.entities.push(Entity::new(Handle(i as u64 + 10), k));
    }
    d.blocks.insert("P".into(), std::sync::Arc::new(parent));
    d.add(&Space::Model, Common::default(), plain_insert("P")).unwrap();
    d
}

#[test]
fn constant_values_count_whichever_reference_measures_the_block_first() {
    // A dimension's block draws no constant value, a block reference does, and both read one
    // cache of block bounds: the reference's extents must not depend on which comes first.
    let first = extents_pair(&parent_of_dimension_and_insert(true));
    assert_eq!(first, extents_pair(&parent_of_dimension_and_insert(false)));
    assert!(first.1.y > 40.0, "the constant value at y = 50 counts: {first:?}");
}

#[test]
fn a_constant_value_that_matches_the_layout_orientation_is_measured_upright() {
    // Drawn upright whatever rotation is stored (#2498), so the extents are those of rotation 0.
    let def = |rotation: f64, upright: bool| {
        let mut a = plain_attrib("C");
        a.text.value = "a long constant value".into();
        a.text.rotation = rotation;
        a.constant = true;
        let mut e = Entity::new(Handle(2), EntityKind::AttDef(a));
        if upright {
            e.common.xdata = vec![RawTag { code: 1001, value: "AcadAnnoPO".into() }, RawTag { code: 1070, value: "1".into() }];
        }
        e
    };
    let flat = extents_pair(&drawing_with_block(def(0.0, false)));
    assert_eq!(extents_pair(&drawing_with_block(def(std::f64::consts::FRAC_PI_2, true))), flat);
    assert_ne!(extents_pair(&drawing_with_block(def(std::f64::consts::FRAC_PI_2, false))), flat, "a plain one keeps its rotation");
}

#[test]
fn a_constant_value_the_reference_has_an_attribute_for_does_not_count() {
    // Such a reference draws its attribute, not the definition's value, so a far-off definition
    // does not stretch its extents; a reference without that attribute still shows the value.
    let with = |attribs: Vec<Attrib>| {
        let mut d = Drawing::new_imperial();
        let mut blk = Block::new("B");
        blk.entities.push(Entity::new(Handle(1), line((0.0, 0.0), (1.0, 1.0))));
        let mut a = plain_attrib("C");
        a.text.insert = Vec3::new(0.0, 5000.0, 0.0);
        a.constant = true;
        blk.entities.push(Entity::new(Handle(2), EntityKind::AttDef(a)));
        d.blocks.insert("B".into(), std::sync::Arc::new(blk));
        let EntityKind::Insert(mut ins) = plain_insert("B") else { panic!("an insert") };
        ins.attribs = attribs;
        d.add(&Space::Model, Common::default(), EntityKind::Insert(ins)).unwrap();
        extents_pair(&d).1
    };
    assert!(with(vec![]).y > 4000.0);
    assert!(with(vec![plain_attrib("c")]).y < 100.0);
}

#[test]
fn constant_values_count_in_extents_as_attmode_shows_them() {
    // The renderer shows no constant value at ATTMODE 0, and the invisible ones too at 2.
    let top = |attmode: i64, invisible: bool| {
        let mut a = plain_attrib("C");
        a.text.insert = Vec3::new(0.0, 50.0, 0.0);
        (a.constant, a.invisible) = (true, invisible);
        let mut d = drawing_with_block(Entity::new(Handle(2), EntityKind::AttDef(a)));
        d.header.set_i64("ATTMODE", attmode);
        extents_pair(&d).1.y
    };
    assert!(top(1, false) > 40.0);
    assert!(top(0, false) < 40.0, "ATTMODE 0 hides it");
    assert!(top(1, true) < 40.0);
    assert!(top(2, true) > 40.0, "ATTMODE 2 shows an invisible one");
}

#[test]
fn aligned_and_fit_text_extents_span_their_two_points() {
    // Drawn from the first point to the second whatever rotation is stored: Fit at its own height,
    // Aligned at the height that keeps its proportions.
    let ext = |halign: HAlign, second: Option<Vec3>| {
        let mut t = plain_attrib("T").text;
        t.value = "AB".into();
        (t.halign, t.align_pt) = (halign, second);
        let mut d = Drawing::new_imperial();
        d.add(&Space::Model, Common::default(), EntityKind::Text(t)).unwrap();
        extents_pair(&d)
    };
    let left = ext(HAlign::Left, None);
    // Along x to a far second point: both reach it; only Aligned grows taller.
    let far = Some(Vec3::new(20.0, 0.0, 0.0));
    let (fit, aligned) = (ext(HAlign::Fit, far), ext(HAlign::Aligned, far));
    assert!((fit.1.x - 20.0).abs() < 1e-9 && (aligned.1.x - 20.0).abs() < 1e-9, "{fit:?} {aligned:?}");
    assert!(fit.1.x > left.1.x + 10.0, "wider than the same text left-justified");
    assert_eq!(fit.1.y, left.1.y, "Fit keeps its height");
    assert!(aligned.1.y > left.1.y * 5.0, "Aligned scales its height with its width");
    // Straight up: the line turns to run to the second point.
    let up = ext(HAlign::Fit, Some(Vec3::new(0.0, 20.0, 0.0)));
    assert!((up.1.y - 20.0).abs() < 1e-9 && up.1.x < 1.0 && up.0.x < -0.5, "{up:?}");
    // No second point, or one on the first: placed like left-justified text.
    assert_eq!(ext(HAlign::Fit, None), left);
    assert_eq!(ext(HAlign::Aligned, Some(Vec3::ZERO)), left);
}

#[test]
fn aligned_text_extents_keep_the_proportions_of_a_narrow_width_factor() {
    // The fonts shape with the width factor as stored, so a text ten times narrower fitted over
    // the same span is drawn ten times taller: its extents grow with it.
    let top = |width_factor: f64| {
        let mut t = plain_attrib("T").text;
        t.value = "AB".into();
        (t.halign, t.align_pt, t.width_factor) = (HAlign::Aligned, Some(Vec3::new(20.0, 0.0, 0.0)), width_factor);
        let mut d = Drawing::new_imperial();
        d.add(&Space::Model, Common::default(), EntityKind::Text(t)).unwrap();
        extents_pair(&d).1.y
    };
    assert!(top(0.001) > top(0.01) * 5.0, "{} {}", top(0.001), top(0.01));
}

#[test]
fn aligned_and_fit_text_extents_follow_how_unusable_sizes_are_drawn() {
    let ext = |halign: HAlign, height: f64, width_factor: f64| {
        let mut t = plain_attrib("T").text;
        t.value = "AB".into();
        (t.halign, t.align_pt, t.height, t.width_factor) = (halign, Some(Vec3::new(1000.0, 0.0, 0.0)), height, width_factor);
        let mut d = Drawing::new_imperial();
        d.add(&Space::Model, Common::default(), EntityKind::Text(t)).unwrap();
        extents_pair(&d)
    };
    // A height of 0 is drawn at the height a new text gets (TEXTSIZE here): Aligned text still
    // spans its points and has room.
    let flat = ext(HAlign::Aligned, 0.0, 1.0);
    assert!((flat.1.x - 1000.0).abs() < 1e-9 && flat.1.y > flat.0.y, "{flat:?}");
    assert_eq!(flat, ext(HAlign::Aligned, Drawing::new_imperial().header.f64("TEXTSIZE", 0.0), 1.0));
    // Fit text with a width factor of 0 is not stretched to the second point.
    assert!(ext(HAlign::Fit, 1.0, 0.0).1.x < 100.0);
    assert!((ext(HAlign::Fit, 1.0, 1.0).1.x - 1000.0).abs() < 1e-9);
}

#[test]
fn an_attribute_lies_on_the_layer_of_the_first_definition_of_its_tag() {
    // Two definitions of one tag, in different case, on a frozen layer and on layer 0: an
    // attribute without a layer of its own (in a third case) lies on the first one's.
    let top = |defs: [(&str, &str); 2]| {
        let mut d = Drawing::new_imperial();
        let mut frozen = Layer::new("AFRZ");
        frozen.frozen = true;
        d.layers.push(frozen);
        let mut blk = Block::new("B");
        blk.entities.push(on_layer("0", line((0.0, 0.0), (1.0, 1.0)), 1));
        for (h, (layer, tag)) in (2..).zip(defs) {
            blk.entities.push(on_layer(layer, EntityKind::AttDef(plain_attrib(tag)), h));
        }
        d.blocks.insert("B".into(), std::sync::Arc::new(blk));
        let EntityKind::Insert(mut ins) = plain_insert("B") else { panic!("an insert") };
        let mut a = plain_attrib("Tag");
        a.text.insert = Vec3::new(0.0, 500.0, 0.0);
        ins.attribs.push(a);
        d.add(&Space::Model, Common::default(), EntityKind::Insert(ins)).unwrap();
        extents_pair(&d).1.y
    };
    assert!(top([("AFRZ", "TAG"), ("0", "tag")]) < 100.0, "on the first definition's frozen layer");
    assert!(top([("0", "tag"), ("AFRZ", "TAG")]) > 400.0, "on the first definition's layer 0");
}

#[test]
fn constant_definitions_of_one_tag_all_count_unless_the_reference_carries_the_tag() {
    // Two constant definitions of one tag, in different case: a reference draws both values,
    // unless it carries an attribute of that tag (in a third case), which stands for both.
    let max = |attribs: Vec<Attrib>| {
        let mut d = Drawing::new_imperial();
        let mut blk = Block::new("B");
        blk.entities.push(Entity::new(Handle(1), line((0.0, 0.0), (1.0, 1.0))));
        for (h, tag, at) in [(2, "C", Vec3::new(0.0, 5000.0, 0.0)), (3, "c", Vec3::new(7000.0, 0.0, 0.0))] {
            let mut a = plain_attrib(tag);
            a.text.insert = at;
            a.constant = true;
            blk.entities.push(Entity::new(Handle(h), EntityKind::AttDef(a)));
        }
        d.blocks.insert("B".into(), std::sync::Arc::new(blk));
        let EntityKind::Insert(mut ins) = plain_insert("B") else { panic!("an insert") };
        ins.attribs = attribs;
        d.add(&Space::Model, Common::default(), EntityKind::Insert(ins)).unwrap();
        extents_pair(&d).1
    };
    for shown in [max(vec![]), max(vec![plain_attrib("D")])] {
        assert!(shown.x > 6000.0 && shown.y > 4000.0, "both values count: {shown:?}");
    }
    let carried = max(vec![plain_attrib("D"), plain_attrib("Cc"), plain_attrib("C")]);
    assert!(carried.x < 100.0 && carried.y < 100.0, "neither value counts: {carried:?}");
}

#[test]
fn many_attributes_and_definitions_are_matched_without_comparing_every_pair() {
    // #1923: one reference with N attributes (none with a layer of its own) of a block with N
    // constant definitions, the tags N long ones alike up to their last characters, no attribute's
    // a definition's. Comparing each attribute with each definition, for its layer and for which
    // constant values the reference carries, cost N x N comparisons of whole tags (many seconds
    // here); one lookup per attribute or definition costs milliseconds.
    const N: usize = 4000;
    let tag = |kind: char, i: usize| format!("{}{kind}{i:05}", "T".repeat(1000));
    let mut d = Drawing::new_imperial();
    let mut blk = Block::new("B");
    blk.entities.push(Entity::new(Handle(1), line((0.0, 0.0), (1.0, 1.0))));
    for (h, i) in (2..).zip(0..N) {
        let mut a = plain_attrib(&tag('D', i));
        a.constant = true;
        blk.entities.push(Entity::new(Handle(h), EntityKind::AttDef(a)));
    }
    d.blocks.insert("B".into(), std::sync::Arc::new(blk));
    let EntityKind::Insert(mut ins) = plain_insert("B") else { panic!("an insert") };
    ins.attribs = (0..N).map(|i| plain_attrib(&tag('A', i))).collect();
    d.add(&Space::Model, Common::default(), EntityKind::Insert(ins)).unwrap();
    let (bounds, cross_probes) = crate::TagKey::with_cross_probes(1000, || d.extents(&Space::Model));
    assert!(!bounds.is_empty());
    // Layer inheritance and the constant-value filter each query the opposite set.
    // With no matches, an unindexed scan bypasses the probe (zero) or compares every pair.
    for probes in &cross_probes[..2] {
        assert!((N..N * N / 8).contains(probes), "expected indexed cross-set work, got {cross_probes:?}");
    }
}

/// Looking a layer or a block up by name does not scan the table: a file of N layers, or of N
/// blocks and N references to blocks it does not have, opened in N² name comparisons (#1924).
#[test]
fn layer_and_block_lookups_by_name_cost_about_the_same_for_any_table_size() {
    const N: usize = 60_000;
    let mut d = Drawing::new_imperial();
    d.layers = (0..N).map(|i| Layer::new(&format!("L{i}"))).collect();
    for i in 0..N {
        let name = format!("B{i}");
        d.blocks.insert(name.clone(), std::sync::Arc::new(Block::new(&name)));
    }
    let started = std::time::Instant::now();
    for i in 0..N {
        assert!(d.layer(&format!("l{i}")).is_some() && d.layer(&format!("M{i}")).is_none());
        assert!(d.block(&format!("b{i}")).is_some() && d.block(&format!("Z{i}")).is_none());
    }
    assert!(started.elapsed() < std::time::Duration::from_secs(10), "took {:?}", started.elapsed());
}

/// Table entries for the cost tests below.
const NAMED: usize = 40_000;

/// A name of 54 bytes whose first 48 every such name of `kind` shares, so comparing two costs
/// about 50 bytes and not a length check, as in a crafted file.
fn long_name(kind: &str, tail: &str) -> String {
    format!("{kind}{}{tail}", "x".repeat(48 - kind.len()))
}

/// The [`NAMED`] names `long_name(kind, "000000")`, `..."000001"`, ...
fn long_names(kind: &str) -> impl Iterator<Item = String> + '_ {
    (0..NAMED).map(move |i| long_name(kind, &format!("{i:06}")))
}

/// Each of a table's [`NAMED`] names is looked up in other case (found) and as a missing name of
/// the same length, well within a bound that scanning the table for each lookup misses: a file of
/// N entries and N objects naming one it lacks, or names in other case, drew in N² name
/// comparisons (#1924).
fn lookups_by_name_are_quick(kind: &str, found: impl Fn(&str) -> bool) {
    let started = std::time::Instant::now();
    for i in 0..NAMED {
        assert!(found(&long_name(kind, &format!("{i:06}")).to_ascii_uppercase()), "{kind} {i}");
        assert!(!found(&long_name(kind, &format!("z{i:05}"))), "{kind} {i}");
    }
    assert!(started.elapsed() < std::time::Duration::from_secs(10), "took {:?}", started.elapsed());
}

#[test]
fn linetype_lookups_by_name_cost_about_the_same_for_any_table_size() {
    let mut d = Drawing::new_imperial();
    d.linetypes = long_names("LT").map(|n| Linetype::simple(&n, "", &[0.5, -0.25])).collect();
    lookups_by_name_are_quick("LT", |n| d.linetype(n).is_some());
}

#[test]
fn text_style_lookups_by_name_cost_about_the_same_for_any_table_size() {
    let mut d = Drawing::new_imperial();
    d.text_styles = long_names("S").map(|name| TextStyle { name, ..TextStyle::default() }).collect();
    lookups_by_name_are_quick("S", |n| d.text_style(n).is_some());
}

#[test]
fn dim_style_lookups_by_name_cost_about_the_same_for_any_table_size() {
    let mut d = Drawing::new_imperial();
    d.dim_styles = long_names("D").map(|name| DimStyle { name, ..DimStyle::default() }).collect();
    lookups_by_name_are_quick("D", |n| d.dim_style(n).is_some());
}

/// Each change to a drawing looks up every layout of the drawing before it by name (the check for
/// non-finite results), so a drawing of N layouts cost N² name comparisons per command.
#[test]
fn layout_lookups_by_name_cost_about_the_same_for_any_table_size() {
    let mut d = Drawing::new_imperial();
    d.layouts = long_names("L").zip(1..).map(|(n, tab)| Layout::new(&n, tab)).collect();
    lookups_by_name_are_quick("L", |n| d.layout(n).is_some());
}

#[test]
fn dimension_linetype_overrides_compare_effective_names() {
    let mut d = Drawing::default();
    for var in ["DIMLTYPE", "DIMLTEX1", "DIMLTEX2"] {
        d.header.set_str(var, "byBLOCK");
    }
    assert!(d.dim_overrides().is_empty());

    let style = d.dim_styles.iter_mut().find(|s| s.name.eq_ignore_ascii_case("Standard")).unwrap();
    style.dim_linetype = "ByBlock".into();
    style.ext_linetype1 = "DASHED".into();
    style.ext_linetype2 = "ByLayer".into();
    d.header.set_str("DIMLTYPE", "");
    d.header.set_str("DIMLTEX1", "dashed");
    d.header.set_str("DIMLTEX2", "ByBlock");
    assert_eq!(d.dim_overrides(), serde_json::Map::from_iter([("extLinetype2".into(), serde_json::json!("ByBlock"))]));
}
