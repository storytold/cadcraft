use std::sync::Arc;

use cadcraft_color::Color;
use cadcraft_doc::foreign::{ForeignExtra, ForeignObject};
use cadcraft_doc::*;
use cadcraft_geom::{PolyVertex, Vec2, Vec3};

use super::*;

fn tag(code: i32, value: &str) -> RawTag {
    RawTag { code, value: value.into() }
}

fn line(a: (f64, f64), b: (f64, f64)) -> EntityKind {
    EntityKind::Line(Line { a: Vec3::new(a.0, a.1, 0.0), b: Vec3::new(b.0, b.1, 0.0) })
}

/// A small drawing touching every part the comparator looks at.
fn drawing() -> Drawing {
    let mut d = Drawing::new_metric();
    d.layers.push(Layer { name: "Walls".into(), color: Color::Index(1), ..Layer::default() });
    let walls = Common { layer: "Walls".into(), ..Common::default() };
    d.add(&Space::Model, walls.clone(), line((0.0, 0.0), (10.0, 0.0))).unwrap();
    d.add(&Space::Model, walls, line((0.0, 5.0), (10.0, 5.0))).unwrap();
    d.add(&Space::Model, Common::default(), EntityKind::Circle(Circle { center: Vec3::new(3.0, 4.0, 0.0), radius: 2.5 })).unwrap();
    let tagged = Common { xdata: vec![tag(1001, "ACME"), tag(1000, "door"), tag(1040, "2.5")], ..Common::default() };
    d.add(
        &Space::Model,
        tagged,
        EntityKind::LwPolyline(LwPolyline {
            vertices: vec![PolyVertex::new(Vec2::ZERO), PolyVertex::with_bulge(Vec2::new(4.0, 0.0), 0.5), PolyVertex::new(Vec2::new(4.0, 3.0))],
            closed: true,
            const_width: 0.0,
            elevation: 0.0,
            plinegen: false,
        }),
    )
    .unwrap();
    d.add(
        &Space::Model,
        Common::default(),
        EntityKind::Unknown(Unknown {
            dxf_type: "ACME_WIDGET".into(),
            tags: vec![tag(100, "AcDbEntity"), tag(10, "1.0"), tag(20, "2.0")],
            graphics: Vec::new(),
        }),
    )
    .unwrap();
    d.add(&Space::Paper("Layout1".into()), Common::default(), line((1.0, 1.0), (2.0, 2.0))).unwrap();
    let mut b = Block::new("DOOR");
    let h = d.new_handle();
    b.entities.push(Entity::new(h, line((0.0, 0.0), (0.0, 1.0))));
    d.blocks.insert("DOOR".into(), Arc::new(b));
    let f = Arc::make_mut(&mut d.foreign);
    f.objects.push(ForeignObject { handle: Handle(0x500), kind: "XRECORD".into(), tags: vec![tag(100, "AcDbXrecord"), tag(1, "kept")] });
    f.dictionary.push(("ACME_DATA".into(), Handle(0x500)));
    f.classes.push(vec![tag(1, "ACME_WIDGET"), tag(2, "AcmeWidget"), tag(3, "Acme")]);
    f.records.insert(("LAYER".into(), "WALLS".into()), ForeignExtra { xdata: vec![tag(1001, "ACME"), tag(1070, "3")], ..ForeignExtra::default() });
    d
}

fn cmp(a: &Drawing, b: &Drawing) -> Comparison {
    compare(a, b, &Options::default())
}

fn only(c: &Comparison, cat: Category, change: Change) -> Vec<&Difference> {
    c.differences.iter().filter(|d| d.category == cat && d.change == change).collect()
}

fn first_handle(d: &Drawing, kind: &str) -> Handle {
    d.model.iter().find(|e| e.kind.dxf_name() == kind).map(|e| e.handle).unwrap()
}

#[test]
fn identical_drawings_have_no_differences() {
    let d = drawing();
    let c = cmp(&d, &d.clone());
    assert!(c.is_empty(), "{:#?}", c.differences);
    assert_eq!(c.total(), Tally::default());
}

#[test]
fn geometry_is_compared_by_handle_within_the_tolerance() {
    let a = drawing();
    let h = first_handle(&a, "LINE");
    let mut b = a.clone();
    b.modify_entity(h, |e| {
        if let EntityKind::Line(l) = &mut e.kind {
            l.b.x += 1e-9;
        }
    })
    .unwrap();
    assert!(cmp(&a, &b).is_empty(), "a change within the tolerance is no difference");
    b.modify_entity(h, |e| {
        if let EntityKind::Line(l) = &mut e.kind {
            l.b.x = 11.0;
        }
    })
    .unwrap();
    let c = cmp(&a, &b);
    let g = only(&c, Category::Geometry, Change::Changed);
    assert_eq!(g.len(), 1, "{:#?}", c.differences);
    assert!(g[0].place.contains(&h.hex()) && g[0].place.starts_with("Model LINE"), "{:?}", g[0]);
    assert!(g[0].detail.contains("b.x: 10") && g[0].detail.contains("11"), "{:?}", g[0]);
    assert_eq!(c.tally(Category::Geometry).changed, 1);
}

/// The reported SOLID square: four straight edges (group 92 = 1) rather than a polyline.
fn square_edge_hatch_round_trip() -> (Drawing, Drawing) {
    let dxf = "0\nSECTION\n2\nHEADER\n9\n$ACADVER\n1\nAC1027\n0\nENDSEC\n\
               0\nSECTION\n2\nENTITIES\n0\nHATCH\n5\n100\n100\nAcDbEntity\n8\n0\n100\nAcDbHatch\n\
               10\n0\n20\n0\n30\n0\n210\n0\n220\n0\n230\n1\n2\nSOLID\n70\n1\n71\n0\n91\n1\n92\n1\n93\n4\n\
               72\n1\n10\n0\n20\n0\n11\n10\n21\n0\n72\n1\n10\n10\n20\n0\n11\n10\n21\n10\n\
               72\n1\n10\n10\n20\n10\n11\n0\n21\n10\n72\n1\n10\n0\n20\n10\n11\n0\n21\n0\n\
               97\n0\n75\n0\n76\n1\n98\n0\n0\nENDSEC\n0\nEOF\n";
    let before = crate::read_dxf(dxf.as_bytes()).unwrap();
    let after = crate::read_dxf(crate::write_dxf(&before).as_bytes()).unwrap();
    (before, after)
}

#[test]
fn hatch_boundary_representation_is_not_a_geometry_change() {
    let (before, after) = square_edge_hatch_round_trip();
    let get_loop = |d: &Drawing| {
        let e = d.model.iter().next().unwrap();
        let EntityKind::Hatch(h) = &e.kind else { panic!("expected HATCH") };
        assert_eq!(h.loops.len(), 1);
        h.loops[0].clone()
    };
    let a = get_loop(&before);
    let b = get_loop(&after);
    assert_eq!((a.boundary_flags, b.boundary_flags), (Some(1), Some(3)));
    assert_eq!(a.vertices.len(), 4);
    assert_eq!(a.vertices, b.vertices);
    assert_eq!(a.outer, b.outer);
    let c = cmp(&before, &after);
    assert_eq!(
        c.tally(Category::Geometry).changed,
        0,
        "the same square is not a geometry change: {:?}",
        only(&c, Category::Geometry, Change::Changed)
    );
    let representation = only(&c, Category::Representation, Change::Changed);
    assert_eq!(representation.len(), 1);
    assert!(representation[0].detail.contains("loops[0].boundary_flags: 1 → 3"));
}

#[test]
fn hatch_boundary_representation_does_not_hide_a_geometry_change() {
    let (before, mut after) = square_edge_hatch_round_trip();
    let h = first_handle(&after, "HATCH");
    // Compare against the edge-list original with one genuine change on the polyline side.
    after
        .modify_entity(h, |e| {
            let EntityKind::Hatch(h) = &mut e.kind else { panic!("expected HATCH") };
            h.loops[0].vertices[1].p.x += 1.0;
        })
        .unwrap();
    let c = cmp(&before, &after);
    let changes = only(&c, Category::Geometry, Change::Changed);
    assert_eq!(changes.len(), 1, "{:#?}", c.differences);
    assert!(changes[0].detail.contains("vertices[1]"), "{:?}", changes[0]);
    assert_eq!(c.tally(Category::Representation).changed, 0);
}

#[test]
fn hatch_boundary_representation_does_not_hide_other_flags() {
    let (before, mut after) = square_edge_hatch_round_trip();
    let h = first_handle(&after, "HATCH");
    after
        .modify_entity(h, |e| {
            let EntityKind::Hatch(h) = &mut e.kind else { panic!("expected HATCH") };
            // Set Outermost (16) as well as the polyline bit.
            h.loops[0].boundary_flags = Some(19);
        })
        .unwrap();
    let c = cmp(&before, &after);
    let changes = only(&c, Category::Geometry, Change::Changed);
    assert_eq!(changes.len(), 1);
    assert!(changes[0].detail.contains("loops[0].boundary_flags: 1 → 19"));
    assert_eq!(c.tally(Category::Representation).changed, 0);
}

/// A D-shaped SOLID hatch whose curved side is one elliptic edge (group 92 = 1). Reading samples
/// that edge into straight segments, and the writer saves the sampled loop as a polyline.
fn elliptic_edge_hatch_round_trip() -> (Drawing, Drawing) {
    let dxf = "0\nSECTION\n2\nHEADER\n9\n$ACADVER\n1\nAC1027\n0\nENDSEC\n\
               0\nSECTION\n2\nENTITIES\n0\nHATCH\n5\n100\n100\nAcDbEntity\n8\n0\n100\nAcDbHatch\n\
               10\n0\n20\n0\n30\n0\n210\n0\n220\n0\n230\n1\n2\nSOLID\n70\n1\n71\n0\n91\n1\n92\n1\n93\n3\n\
               72\n1\n10\n0\n20\n0\n11\n10\n21\n0\n\
               72\n3\n10\n0\n20\n0\n11\n10\n21\n0\n40\n0.5\n50\n0\n51\n90\n73\n1\n\
               72\n1\n10\n0\n20\n5\n11\n0\n21\n0\n\
               97\n0\n75\n0\n76\n1\n98\n0\n0\nENDSEC\n0\nEOF\n";
    let before = crate::read_dxf(dxf.as_bytes()).unwrap();
    let after = crate::read_dxf(crate::write_dxf(&before).as_bytes()).unwrap();
    (before, after)
}

#[test]
fn hatch_boundary_sampled_from_an_elliptic_edge_is_a_geometry_change() {
    let (before, after) = elliptic_edge_hatch_round_trip();
    let get_loop = |d: &Drawing| {
        let e = d.model.iter().next().unwrap();
        let EntityKind::Hatch(h) = &e.kind else { panic!("expected HATCH") };
        assert_eq!(h.loops.len(), 1);
        h.loops[0].clone()
    };
    let a = get_loop(&before);
    let b = get_loop(&after);
    assert_eq!(a.boundary_flags.map(|f| f & !HatchLoop::SAMPLED_CURVE), Some(1));
    assert!(a.boundary_flags.is_some_and(|f| f & HatchLoop::SAMPLED_CURVE != 0), "the read side is marked sampled");
    assert_eq!(b.boundary_flags, Some(3));
    assert!(a.vertices.len() > 4, "the elliptic edge is sampled: {:?}", a.vertices);
    assert_eq!(a.vertices, b.vertices);
    let c = cmp(&before, &after);
    let changes = only(&c, Category::Geometry, Change::Changed);
    assert_eq!(changes.len(), 1, "sampling the elliptic edge changes the geometry: {:#?}", c.differences);
    assert!(changes[0].detail.contains("loops[0].boundary_flags:"), "{:?}", changes[0]);
    assert_eq!(c.tally(Category::Representation).changed, 0);
}

#[test]
fn angles_a_whole_turn_apart_are_the_same() {
    let mut a = drawing();
    let h = a
        .add(&Space::Model, Common::default(), EntityKind::Arc(cadcraft_doc::Arc { center: Vec3::ZERO, radius: 2.0, start: -0.5, end: 1.0 }))
        .unwrap();
    let mut b = a.clone();
    b.modify_entity(h, |e| {
        if let EntityKind::Arc(x) = &mut e.kind {
            x.start += std::f64::consts::TAU;
            x.end -= std::f64::consts::TAU;
        }
    })
    .unwrap();
    assert!(cmp(&a, &b).is_empty(), "{:#?}", cmp(&a, &b).differences);
    // A radius is no angle.
    b.modify_entity(h, |e| {
        if let EntityKind::Arc(x) = &mut e.kind {
            x.radius += std::f64::consts::TAU;
        }
    })
    .unwrap();
    assert_eq!(cmp(&a, &b).tally(Category::Geometry).changed, 1);
}

#[test]
fn properties_and_type_changes_are_reported() {
    let a = drawing();
    let h = first_handle(&a, "CIRCLE");
    let mut b = a.clone();
    b.modify_entity(h, |e| e.common.color = Color::Index(3)).unwrap();
    let c = cmp(&a, &b);
    assert_eq!(only(&c, Category::Properties, Change::Changed).len(), 1, "{:#?}", c.differences);
    b.modify_entity(h, |e| e.kind = line((0.0, 0.0), (1.0, 1.0))).unwrap();
    let c = cmp(&a, &b);
    let g = only(&c, Category::Geometry, Change::Changed);
    assert!(g.iter().any(|d| d.detail == "type CIRCLE → LINE"), "{:#?}", c.differences);
}

#[test]
fn lost_and_added_entities_are_counted_per_type_and_space() {
    let a = drawing();
    let h = first_handle(&a, "CIRCLE");
    let mut b = a.clone();
    b.remove_entity(h);
    let mut paper = b.clone();
    paper.add(&Space::Paper("Layout1".into()), Common::default(), EntityKind::Point(Point { p: Vec3::ZERO, angle: 0.0 })).unwrap();
    let c = cmp(&a, &paper);
    let lost = only(&c, Category::Count, Change::Lost);
    assert_eq!(lost.len(), 1, "{:#?}", c.differences);
    assert_eq!(lost[0].place, "Model CIRCLE");
    assert!(lost[0].detail.contains("1 → 0") && lost[0].detail.contains(&h.hex()), "{:?}", lost[0]);
    let added = only(&c, Category::Count, Change::Added);
    assert_eq!(added.len(), 1);
    assert_eq!(added[0].place, "Layout Layout1 POINT");
    assert_eq!(c.tally(Category::Count), Tally { lost: 1, added: 1, changed: 0 });
}

#[test]
fn renumbered_entities_are_matched_by_content() {
    let a = drawing();
    let mut b = a.clone();
    // Every line gets a new handle, in reverse order, and one of them moves.
    let lines: Vec<Arc<Entity>> = b.model.iter().filter(|e| e.kind.dxf_name() == "LINE").cloned().collect();
    for (i, e) in lines.iter().rev().enumerate() {
        b.model.remove(e.handle);
        let mut e = Entity::clone(e);
        e.handle = Handle(0x9000 + i as u64);
        b.model.push(e);
    }
    let c = cmp(&a, &b);
    assert_eq!(c.tally(Category::Count), Tally::default(), "{:#?}", c.differences);
    assert_eq!(c.tally(Category::Geometry), Tally::default(), "pairs by content, not by order: {:#?}", c.differences);
    assert_eq!(c.tally(Category::Handle).changed, 2);
}

#[test]
fn entities_moving_between_spaces_are_reported() {
    let a = drawing();
    let h = first_handle(&a, "CIRCLE");
    let mut b = a.clone();
    let e = b.remove_entity(h).unwrap();
    if let Some(l) = b.layouts.first_mut() {
        l.entities.push(Entity::clone(&e));
    }
    let c = cmp(&a, &b);
    let moved = only(&c, Category::Handle, Change::Changed);
    assert_eq!(moved.len(), 1, "{:#?}", c.differences);
    assert_eq!(moved[0].detail, format!("1 entities moved from Model to Layout Layout1 ({})", h.hex()));
    assert_eq!(c.tally(Category::Count), Tally::default());
}

#[test]
fn unreferenced_anonymous_blocks_dropped_on_save_are_one_row() {
    let mut a = drawing();
    for name in ["*D5", "*D6"] {
        let mut blk = Block::new(name);
        for _ in 0..2 {
            let h = a.new_handle();
            blk.entities.push(Entity::new(h, line((0.0, 0.0), (1.0, 0.0))));
        }
        a.blocks.insert(name.into(), Arc::new(blk));
    }
    let mut b = a.clone();
    b.blocks.remove("*D5");
    b.blocks.remove("*D6");
    let c = cmp(&a, &b);
    let lost = only(&c, Category::Count, Change::Lost);
    assert_eq!(lost.len(), 1, "{:#?}", c.differences);
    assert_eq!(lost[0].detail, "4 entities of 2 anonymous blocks nothing refers to (e.g. *D5) were not saved");
    assert_eq!(c.tally(Category::Count).lost, 4);
    assert_eq!(c.tally(Category::Block), Tally { lost: 2, added: 0, changed: 0 }, "{:#?}", c.differences);
    assert_eq!(only(&c, Category::Block, Change::Lost).len(), 1);
}

#[test]
fn renamed_anonymous_blocks_are_matched_by_their_entities() {
    let mut a = drawing();
    let mut blk = Block::new("*D1");
    let h = a.new_handle();
    blk.entities.push(Entity::new(h, line((0.0, 0.0), (5.0, 0.0))));
    a.blocks.insert("*D1".into(), Arc::new(blk.clone()));
    let key = ("BLOCK_RECORD".to_string(), "*D1".to_string());
    Arc::make_mut(&mut a.foreign).records.insert(key, ForeignExtra { xdata: vec![tag(1001, "ACME"), tag(1070, "1")], ..ForeignExtra::default() });
    let mut b = a.clone();
    b.blocks.remove("*D1");
    blk.name = "*D7".into();
    b.blocks.insert("*D7".into(), Arc::new(blk));
    let f = Arc::make_mut(&mut b.foreign);
    let extra = f.records.remove(&("BLOCK_RECORD".to_string(), "*D1".to_string())).unwrap();
    f.records.insert(("BLOCK_RECORD".into(), "*D7".into()), extra);
    let c = cmp(&a, &b);
    assert_eq!(c.tally(Category::Count), Tally::default(), "{:#?}", c.differences);
    assert_eq!(c.tally(Category::Xdata), Tally::default(), "{:#?}", c.differences);
    assert_eq!(c.tally(Category::Block), Tally { lost: 0, added: 0, changed: 1 }, "{:#?}", c.differences);
    assert!(c.differences.iter().any(|d| d.detail == "1 anonymous blocks saved under new names (e.g. *D1 → *D7)"), "{:#?}", c.differences);
}

#[test]
fn xdata_extension_dictionaries_and_opaque_entities_are_compared() {
    let a = drawing();
    let pl = first_handle(&a, "LWPOLYLINE");
    let unknown = first_handle(&a, "ACME_WIDGET");
    let mut b = a.clone();
    b.modify_entity(pl, |e| e.common.xdata.clear()).unwrap();
    b.modify_entity(unknown, |e| {
        if let EntityKind::Unknown(u) = &mut e.kind {
            u.tags.pop();
        }
    })
    .unwrap();
    Arc::make_mut(&mut b.foreign).records.clear();
    let mut a2 = a.clone();
    Arc::make_mut(&mut a2.foreign)
        .entities
        .insert(pl, ForeignExtra { xdict: Some(Handle(0x600)), reactors: vec![Handle(0x601)], ..ForeignExtra::default() });
    let c = cmp(&a2, &b);
    let x = only(&c, Category::Xdata, Change::Lost);
    assert_eq!(x.len(), 2, "the entity's and the layer's: {:#?}", c.differences);
    assert!(x.iter().any(|d| d.place == "LAYER WALLS" && d.detail.starts_with("application ACME")), "{x:#?}");
    assert!(x.iter().any(|d| d.place.contains("LWPOLYLINE")), "{x:#?}");
    assert_eq!(c.tally(Category::ExtDict).lost, 2, "the dictionary and a reactor: {:#?}", c.differences);
    let o = only(&c, Category::Opaque, Change::Changed);
    assert_eq!(o.len(), 1, "{:#?}", c.differences);
    assert!(o[0].detail.contains("3 groups → 2"), "{:?}", o[0]);
    // Numbers in kept groups compare within the tolerance.
    let mut b2 = a.clone();
    b2.modify_entity(unknown, |e| {
        if let EntityKind::Unknown(u) = &mut e.kind {
            u.tags[1].value = "1.0000000000001".into();
        }
    })
    .unwrap();
    assert!(cmp(&a, &b2).is_empty());
}

#[test]
fn tables_blocks_and_layouts_are_compared_by_name() {
    let a = drawing();
    let mut b = a.clone();
    b.layers.retain(|l| l.name != "Walls");
    b.linetypes.push(Linetype { name: "Dashed".into(), description: String::new(), pattern: Vec::new() });
    if let Some(s) = b.text_styles.first_mut() {
        s.height = 7.0;
    }
    b.blocks.remove("DOOR");
    b.layouts.retain(|l| l.name != "Layout2");
    let c = cmp(&a, &b);
    let t = |cat, ch, place: &str| c.differences.iter().any(|d| d.category == cat && d.change == ch && d.place == place);
    assert!(t(Category::Table, Change::Lost, "LAYER Walls"), "{:#?}", c.differences);
    assert!(t(Category::Table, Change::Added, "LTYPE Dashed"));
    assert!(t(Category::Table, Change::Changed, "STYLE Standard"));
    assert!(t(Category::Block, Change::Lost, "BLOCK DOOR"));
    assert!(t(Category::Layout, Change::Lost, "LAYOUT Layout2"));
    // The block's entity is lost with it, counted where it was.
    assert!(t(Category::Count, Change::Lost, "Block DOOR LINE"), "{:#?}", c.differences);
    // Names match without case.
    let mut upper = a.clone();
    if let Some(l) = upper.layers.iter_mut().find(|l| l.name == "Walls") {
        l.name = "WALLS".into();
    }
    let c = cmp(&a, &upper);
    assert_eq!(c.tally(Category::Table).lost, 0, "{:#?}", c.differences);
}

#[test]
fn unmodelled_objects_dictionary_entries_and_classes_are_compared() {
    let a = drawing();
    let mut b = a.clone();
    let f = Arc::make_mut(&mut b.foreign);
    f.objects.clear();
    f.dictionary.clear();
    f.classes.clear();
    let c = cmp(&a, &b);
    assert_eq!(c.tally(Category::Object).lost, 1, "{:#?}", c.differences);
    assert_eq!(c.tally(Category::Dictionary).lost, 1);
    assert_eq!(c.tally(Category::Class).lost, 1);
    // A renumbered object is matched by its groups.
    let mut b = a.clone();
    Arc::make_mut(&mut b.foreign).objects[0].handle = Handle(0x700);
    let c = cmp(&a, &b);
    assert_eq!(c.tally(Category::Object), Tally::default(), "{:#?}", c.differences);
    assert_eq!(c.tally(Category::Handle).changed, 1);
}

/// Custom properties are compared by position, so a new value, a new order and a lost one all show.
#[test]
fn custom_properties_are_compared_in_order() {
    let pair = |name: &str, value: &str| (name.to_string(), value.to_string());
    let mut a = drawing();
    a.header.custom_properties = vec![pair("Client", "Smith"), pair("Client", "Jones"), pair("Acres", "12")];
    let differences = |custom: Vec<(String, String)>| {
        let mut b = a.clone();
        b.header.custom_properties = custom;
        let c = compare(&a, &b, &Options::default());
        let t = c.tally(Category::Header);
        (t.lost, t.changed, t.added)
    };
    let same = a.header.custom_properties.clone();
    assert_eq!(differences(same.clone()), (0, 0, 0));
    assert_eq!(differences(same[..2].to_vec()), (1, 0, 0));
    assert_eq!(differences(vec![same[1].clone(), same[0].clone(), same[2].clone()]), (0, 2, 0));
    assert_eq!(differences(vec![same[0].clone(), same[1].clone(), pair("Acres", ""), pair("Crop", "")]), (0, 1, 1));
}

#[test]
fn header_variables_are_compared_without_volatile_ones() {
    let a = drawing();
    let mut b = a.clone();
    b.header.set_f64("LTSCALE", 2.0);
    b.header.vars.remove("TEXTSIZE");
    b.header.set_str("HANDSEED", "FFFF");
    b.header.set_str("TDUPDATE", "2461000.5");
    // 1 and 1.0 are the same value.
    b.header.set_i64("DIMSCALE", 1);
    let c = cmp(&a, &b);
    assert!(only(&c, Category::Header, Change::Changed).iter().any(|d| d.place == "$LTSCALE"), "{:#?}", c.differences);
    assert!(only(&c, Category::Header, Change::Lost).iter().any(|d| d.place == "$TEXTSIZE"));
    assert_eq!(c.tally(Category::Header).total(), 2, "{:#?}", c.differences);
}

#[test]
fn the_listing_limit_keeps_counting() {
    let a = drawing();
    let mut b = a.clone();
    for i in 0..20 {
        b.header.set_i64(&format!("USERI{i}"), i);
    }
    let c = compare(&a, &b, &Options { max_differences: 5, ..Options::default() });
    assert_eq!(c.differences.len(), 5);
    assert_eq!(c.omitted, 15);
    assert_eq!(c.tally(Category::Header).added, 20);
}

#[test]
fn census_counts_what_a_dxf_holds() {
    let dxf = "  0\nSECTION\n  2\nTABLES\n  0\nTABLE\n  2\nLAYER\n  0\nLAYER\n  2\n0\n  0\nLAYER\n  2\nA\n  0\nENDTAB\n  0\nENDSEC\n\
               0\nSECTION\n  2\nBLOCKS\n  0\nBLOCK\n  2\n*Model_Space\n  0\nENDBLK\n  0\nBLOCK\n  2\n*Paper_Space\n  0\nLINE\n  0\nENDBLK\n\
               0\nBLOCK\n  2\nB1\n  0\nCIRCLE\n  0\nPOLYLINE\n  0\nVERTEX\n  0\nSEQEND\n  0\nENDBLK\n  0\nENDSEC\n\
               0\nSECTION\n  2\nENTITIES\n  0\nLINE\n  0\nINSERT\n  0\nATTRIB\n  0\nSEQEND\n  0\nENDSEC\n\
               0\nSECTION\n  2\nOBJECTS\n  0\nDICTIONARY\n  0\nXRECORD\n  0\nXRECORD\n  0\nENDSEC\n  0\nEOF\n";
    let c = census(dxf.as_bytes()).unwrap();
    assert_eq!(c.entities.get("LINE"), Some(&2));
    assert_eq!(c.entities.get("INSERT"), Some(&1));
    assert!(!c.entities.contains_key("ATTRIB") && !c.entities.contains_key("SEQEND"));
    assert_eq!(c.block_entities.get("CIRCLE"), Some(&1));
    assert_eq!(c.block_entities.get("POLYLINE"), Some(&1));
    assert_eq!(c.blocks, 1);
    assert_eq!(c.tables.get("LAYER"), Some(&2));
    assert_eq!(c.objects.get("XRECORD"), Some(&2));
    let _ = census(b"");
}

#[test]
fn read_census_reports_entities_the_reader_left_out() {
    let d = drawing();
    let mut file = census_of(&d);
    *file.entities.entry("LINE".into()).or_default() += 2;
    *file.entities.entry("WEIRD".into()).or_default() += 1;
    let c = compare_census(&file, &d, &Options::default());
    let lost = only(&c, Category::Read, Change::Lost);
    assert_eq!(c.tally(Category::Read).lost, 3, "{:#?}", c.differences);
    assert!(lost.iter().any(|x| x.place == "spaces LINE" && x.detail == "LINE: 5 in the file, 3 read"), "{lost:#?}");
    assert!(compare_census(&census_of(&d), &d, &Options::default()).is_empty());
}

/// The round trips of a synthetic drawing through CADCraft's own DXF and DWG writers: whatever
/// they lose shows in the comparison. Plain geometry, layers, xdata and unmodelled objects must
/// come back from DXF.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn dxf_round_trip_of_plain_geometry_is_lossless() {
    use corpus::{Format, round_trip};
    crate::dwg_worker::allow_in_process();
    let mut d = drawing();
    // What the comparator should see in a round trip: the drawing as read from its own DXF.
    d = crate::read(crate::write(&d, "a.dxf").unwrap().as_slice(), "a.dxf").unwrap();
    let r = round_trip(&d, Format::Dxf, Format::Dxf, &Options::default(), None);
    assert!(r.ok(), "{r:#?}");
    let core = [Category::Count, Category::Geometry, Category::Table, Category::Xdata, Category::Object, Category::Opaque];
    for cat in core {
        assert_eq!(r.comparison.tally(cat), Tally::default(), "{cat:?}: {:#?}", r.comparison.differences);
    }
    let dwg = round_trip(&d, Format::Dxf, Format::Dwg, &Options::default(), None);
    assert!(dwg.save_error.is_none() && dwg.reopen_error.is_none(), "{dwg:#?}");
    assert!(dwg.saved_bytes > 0);
    // Through DWG, only the custom-class entity is lost (gap FF1: acadrust drops other programs'
    // entities without DWG data of their own) — and the comparator says so.
    let lost: Vec<&str> = dwg.comparison.differences.iter().filter(|d| d.category == Category::Count).map(|d| d.place.as_str()).collect();
    assert_eq!(lost, ["Model ACME_WIDGET"], "{:#?}", dwg.comparison.differences);
    assert_eq!(dwg.comparison.tally(Category::Geometry), Tally::default(), "{:#?}", dwg.comparison.differences);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn hostile_files_are_reported_not_crashed() {
    use corpus::{CorpusOptions, check_bytes};
    crate::dwg_worker::allow_in_process();
    let opts = CorpusOptions::default();
    for (bytes, name) in [
        (&b""[..], "empty.dxf"),
        (b"AC1032 not really a dwg file at all", "fake.dwg"),
        (b"  0\nSECTION\n  2\nENTITIES\n  0\nLINE\n 10\nnan\n 20\n1e400\n  0\nENDSEC\n  0\nEOF\n", "odd.dxf"),
        (&[0xFFu8; 64][..], "noise.dxf"),
    ] {
        let f = check_bytes(bytes, name, &opts);
        assert_eq!(f.path, name);
        if f.opened() {
            assert!(!f.routes.is_empty());
        } else {
            assert!(f.routes.is_empty() && f.open_error.as_deref().is_some_and(|e| !e.is_empty()), "{f:#?}");
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn report_renders_as_markdown_and_json() {
    use corpus::{CorpusOptions, CorpusReport, check_bytes};
    crate::dwg_worker::allow_in_process();
    let d = drawing();
    let dxf = crate::write(&d, "a.dxf").unwrap();
    let opts = CorpusOptions::default();
    let report = CorpusReport {
        corpus: "corpus".into(),
        generated: "2026-10-21 09:30 UTC".into(),
        cadcraft_version: "0".into(),
        abs_tol: 1e-6,
        rel_tol: 1e-9,
        files: vec![check_bytes(&dxf, "synthetic/a.dxf", &opts), check_bytes(b"AC1032 broken", "dwg/broken.dwg", &opts)],
    };
    let md = report.to_markdown();
    assert!(md.starts_with("# CADCraft round-trip report"), "{md}");
    assert!(md.contains("| `synthetic/a.dxf` | DXF AC1032 |"), "{md}");
    assert!(md.contains("dxf → dxf") && md.contains("dxf → dwg"), "{md}");
    assert!(md.contains("| `dwg/broken.dwg` | DWG AC1032 |") && md.contains("**failed**"), "{md}");
    assert!(md.contains("## By category"));
    let json: serde_json::Value = serde_json::from_str(&report.to_json()).unwrap();
    assert_eq!(json["files"][0]["path"], "synthetic/a.dxf");
    assert_eq!(json["files"][0]["routes"][0]["route"], "dxf → dxf");
    assert!(json["files"][1]["openError"].as_str().is_some_and(|e| !e.is_empty()), "{json}");
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_folder_it_cannot_read_is_reported_not_skipped() {
    let w = corpus::walk(std::path::Path::new("no/such/corpus/folder"), &[]);
    assert!(w.files.is_empty());
    assert_eq!(w.unreadable.len(), 1, "{:?}", w.unreadable);
}

#[test]
fn corpus_files_walks_folders_and_skips_the_report() {
    use corpus::corpus_files;
    let dir = std::env::temp_dir().join(format!("cadcraft-corpus-walk-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    for p in ["dxf/a.DXF", "dwg/b.dwg", "dwg/sub/c.dwg", "notes.txt", "report/a.roundtrip.dxf", ".git/x.dxf"] {
        let path = dir.join(p);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, b"x").unwrap();
    }
    let files = corpus_files(&dir, &[dir.join("report")]);
    let rel: Vec<String> = files.iter().map(|f| corpus::relative(f, &dir)).collect();
    assert_eq!(rel, ["dwg/b.dwg", "dwg/sub/c.dwg", "dxf/a.DXF"]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The real-file corpus: set `CADCRAFT_CORPUS_DIR` to a folder of DXF/DWG files (a checkout of
/// `storytold/cadcraft-corpus`) to open, save and reopen each one and write `report.md` and
/// `report.json` to `CADCRAFT_CORPUS_REPORT` (default: the corpus folder's `report`). Skipped
/// when the variable is unset, so CI passes without the corpus. It reports, it doesn't fail on
/// differences; set `CADCRAFT_CORPUS_STRICT=1` to fail when a file doesn't open, save or reopen,
/// or when a writer leaves records out of a saved file ([`corpus::CorpusReport::strict_failures`]).
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn corpus_round_trip_report() {
    let Some(dir) = std::env::var_os("CADCRAFT_CORPUS_DIR").map(std::path::PathBuf::from) else {
        eprintln!("CADCRAFT_CORPUS_DIR is not set: corpus round trip skipped");
        return;
    };
    crate::dwg_worker::allow_in_process();
    let out = std::env::var_os("CADCRAFT_CORPUS_REPORT").map_or_else(|| dir.join("report"), std::path::PathBuf::from);
    let files = corpus::corpus_files(&dir, std::slice::from_ref(&out));
    let report = corpus::run(&dir, &files, &corpus::CorpusOptions::default(), &mut |i, n, rel| eprintln!("[{}/{n}] {rel}", i + 1));
    let (md, json) = report.write(&out).unwrap();
    eprintln!("corpus report: {} and {}", md.display(), json.display());
    if std::env::var("CADCRAFT_CORPUS_STRICT").is_ok_and(|v| v == "1") {
        let failed = report.strict_failures();
        assert!(failed.is_empty(), "corpus failures:\n{}", failed.join("\n"));
    }
}

/// A type the DWG writer can't write is reported as lost on save, per type: in the route's
/// `not_written`, on the lost entity rows, in the Markdown and as a strict failure. A type it
/// writes (OLE2FRAME, kept by CADCraft without modelling it) is none of these.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn types_the_dwg_writer_cannot_write_are_reported_lost() {
    use corpus::{CorpusReport, FileReport, Format, round_trip};
    crate::dwg_worker::allow_in_process();
    let unknown = |t: &str, tags: Vec<RawTag>| EntityKind::Unknown(Unknown { dxf_type: t.into(), tags, graphics: Vec::new() });
    let mut d = Drawing::new_metric();
    let widget = vec![tag(100, "AcDbEntity"), tag(100, "AcmeWidget"), tag(10, "1.0"), tag(20, "2.0"), tag(30, "0.0")];
    d.add(&Space::Model, Common::default(), unknown("ACME_WIDGET", widget.clone())).unwrap();
    d.add(&Space::Model, Common::default(), unknown("ACME_WIDGET", widget)).unwrap();
    // Its data has no DWG wrapper, which is where a DWG keeps the corners: the reader's defaults.
    let ole = ["100", "AcDbEntity", "8", "0", "100", "AcDbOle2Frame", "70", "2", "10", "1.0", "20", "1.0", "30", "0.0", "11", "0.0", "21", "0.0"]
        .chunks(2)
        .map(|g| tag(g[0].parse().unwrap(), g[1]))
        .chain(
            ["31", "0.0", "71", "2", "72", "0", "73", "0", "90", "4", "310", "C0FFEE00", "1", "OLE"]
                .chunks(2)
                .map(|g| tag(g[0].parse().unwrap(), g[1])),
        )
        .collect();
    d.add(&Space::Model, Common::default(), unknown("OLE2FRAME", ole)).unwrap();
    let d = crate::read(&crate::write(&d, "a.dxf").unwrap(), "a.dxf").unwrap();

    let r = round_trip(&d, Format::Dxf, Format::Dwg, &Options::default(), None);
    assert!(r.ok(), "{r:#?}");
    assert_eq!(r.not_written, [("ACME_WIDGET".to_string(), 2)].into_iter().collect());
    let lost: Vec<&Difference> = r.comparison.differences.iter().filter(|x| x.category == Category::Count && x.change == Change::Lost).collect();
    assert_eq!(lost.len(), 1, "{lost:#?}");
    assert!(lost[0].place.ends_with("ACME_WIDGET") && lost[0].detail.contains("not written: the DWG writer can't write ACME_WIDGET"), "{lost:#?}");
    // The OLE2FRAME is written (only the CLASS record AutoCAD's files have is added).
    assert!(
        !r.comparison.differences.iter().any(|x| x.category != Category::Class && x.place.contains("OLE2FRAME")),
        "{:#?}",
        r.comparison.differences
    );
    assert!(!r.lossless());

    let report =
        CorpusReport { files: vec![FileReport { path: "a.dxf".into(), routes: vec![r], ..FileReport::default() }], ..CorpusReport::default() };
    assert_eq!(report.strict_failures(), ["a.dxf (dxf → dwg): lost on save, not written: 2 ACME_WIDGET"]);
    let md = report.to_markdown();
    assert!(md.contains("- **Lost on save** (records a writer can't write): 2 ACME_WIDGET (dxf → dwg)"), "{md}");
    assert!(md.contains("| dxf → dwg | ok | ok | **2** |"), "{md}");
    assert!(md.contains("- **Lost on save**, not written (the writer can't write these types): 2 ACME_WIDGET"), "{md}");

    // DXF keeps everything: nothing lost on save, nothing to fail on.
    let r = round_trip(&d, Format::Dxf, Format::Dxf, &Options::default(), None);
    assert!(r.not_written.is_empty());
    let report =
        CorpusReport { files: vec![FileReport { path: "a.dxf".into(), routes: vec![r], ..FileReport::default() }], ..CorpusReport::default() };
    assert!(report.strict_failures().is_empty());
    assert!(report.to_markdown().contains("- Lost on save (records a writer can't write): none"));
}

// ---------------------------------------------------------------------------------------------
// The corpus baseline

/// A corpus report over a drawing saved as DXF and as DWG: two files, four round trips.
#[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
fn baseline_report() -> corpus::CorpusReport {
    crate::dwg_worker::allow_in_process();
    let d = drawing();
    let opts = corpus::CorpusOptions::default();
    let files = [("a.dxf", crate::write(&d, "a.dxf").unwrap()), ("sub/b.dwg", crate::write(&d, "b.dwg").unwrap())];
    corpus::CorpusReport { files: files.iter().map(|(rel, bytes)| corpus::check_bytes(bytes, rel, &opts)).collect(), ..Default::default() }
}

/// What a check says, as `regression` lines and `improvement` lines.
#[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
fn verdict(base: &baseline::Baseline, r: &corpus::CorpusReport) -> (Vec<String>, Vec<String>) {
    let v = base.check(r);
    (v.regressions, v.improvements)
}

#[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
#[test]
fn a_run_matches_its_own_baseline_and_the_file_reads_back() {
    use baseline::Baseline;
    let r = baseline_report();
    let base = Baseline::from_report(&r);
    assert_eq!(base.files.len(), 2);
    assert!(base.files.values().all(|f| f.opens && f.routes.len() == 2 && f.routes.values().all(|x| x.ok)), "{base:#?}");
    assert_eq!(verdict(&base, &r), (vec![], vec![]));
    let text = base.to_json();
    assert_eq!(Baseline::from_json(&text).unwrap(), base, "{text}");
    // The same run writes the same text: nothing in it depends on the run's time or place.
    assert_eq!(Baseline::from_report(&baseline_report()).to_json(), text);
    // One line per route, so a change to it reads as a diff.
    assert_eq!(text.lines().filter(|l| l.contains("\"ok\":")).count(), 4, "{text}");
    assert!(Baseline::from_json("{\"version\": 1, \"files\": {}}").unwrap().files.is_empty());
    assert!(Baseline { version: 1, files: Default::default() }.to_json().contains("\"files\": {}"));
}

#[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
#[test]
fn a_baseline_file_that_is_wrong_is_refused() {
    use baseline::Baseline;
    assert!(Baseline::from_json("").is_err());
    assert!(Baseline::from_json("{\"version\": 2, \"files\": {}}").unwrap_err().contains("version 2"));
    assert!(Baseline::from_json("{\"version\": 1, \"files\": {}, \"extra\": 1}").is_err(), "unknown fields are errors");
    assert!(
        Baseline::from_json(
            "{\"version\": 1, \"files\": {\"a\": {\"opens\": true, \"routes\": {\"x\": {\"ok\": true, \"totals\": {\"nonsense\": [0,0,0]}}}}}}"
        )
        .is_err()
    );
}

#[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
#[test]
fn more_differences_than_the_baseline_fail_and_fewer_only_say_so() {
    use baseline::Baseline;
    let r = baseline_report();
    let base = Baseline::from_report(&r);
    fn tally(r: &mut corpus::CorpusReport, f: impl FnOnce(&mut Tally)) {
        let route = &mut r.files[0].routes[0];
        f(route.comparison.totals.entry(Category::Geometry).or_default());
    }
    let mut worse = r.clone();
    tally(&mut worse, |t| t.lost = 2);
    let (reg, imp) = verdict(&base, &worse);
    assert_eq!(reg.len(), 1, "{reg:?}");
    assert!(reg[0].starts_with("a.dxf (dxf → dxf): geometry lost 0 → 2"), "{reg:?}");
    assert!(imp.is_empty());
    // Each of lost, added and changed counts.
    for (i, kind) in ["lost", "added", "changed"].into_iter().enumerate() {
        let mut w = r.clone();
        tally(&mut w, |t| match i {
            0 => t.lost = 1,
            1 => t.added = 1,
            _ => t.changed = 1,
        });
        assert!(verdict(&base, &w).0.iter().any(|l| l.contains(&format!("geometry {kind} 0 → 1"))), "{kind}");
    }
    // A baseline that allowed it: the same run is clean, and a run without it is better.
    let allowed = Baseline::from_report(&worse);
    assert_eq!(verdict(&allowed, &worse), (vec![], vec![]));
    let (reg, imp) = verdict(&allowed, &r);
    assert!(reg.is_empty(), "{reg:?}");
    assert_eq!(imp.len(), 1, "{imp:?}");
    assert!(imp[0].contains("geometry lost 2 → 0"), "{imp:?}");
}

#[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
#[test]
fn hatch_boundary_representation_is_informational_for_baselines() {
    use baseline::Baseline;
    let mut newer = baseline_report();
    let mut older = newer.clone();
    older.files[0].routes[0].comparison.totals.insert(Category::Geometry, Tally { changed: 1, ..Tally::default() });
    let (before, after) = square_edge_hatch_round_trip();
    let representation = cmp(&before, &after).tally(Category::Representation);
    assert_eq!(representation.changed, 1);
    newer.files[0].routes[0].comparison.totals.insert(Category::Representation, representation);
    let base = Baseline::from_report(&older);
    let (regressions, improvements) = verdict(&base, &newer);
    assert!(regressions.is_empty(), "{regressions:?}");
    assert_eq!(improvements, ["a.dxf (dxf → dxf): geometry changed 1 → 0"]);
    assert!(!Baseline::from_report(&newer).to_json().contains("representation"));
}

#[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
#[test]
fn a_file_or_route_that_stops_working_is_a_regression() {
    use baseline::Baseline;
    let r = baseline_report();
    let base = Baseline::from_report(&r);

    let mut w = r.clone();
    w.files[1].open_error = Some("bad header".into());
    let (reg, _) = verdict(&base, &w);
    assert_eq!(reg, ["sub/b.dwg: no longer opens"]);

    let mut w = r.clone();
    w.files[0].routes[1].reopen_error = Some("bad section".into());
    let (reg, _) = verdict(&base, &w);
    assert_eq!(reg, ["a.dxf (dxf → dwg): no longer saves and reopens"]);

    let mut w = r.clone();
    w.files[0].routes[0].not_written.insert("ACME_WIDGET".into(), 2);
    let (reg, _) = verdict(&base, &w);
    assert_eq!(reg, ["a.dxf (dxf → dxf): not written: ACME_WIDGET 0 → 2"]);

    // A file that opened and routes that worked, where the baseline says they failed, are better.
    let failing = {
        let mut f = r.clone();
        f.files[1].open_error = Some("x".into());
        f.files[1].routes.clear();
        f.files[0].routes[1].save_error = Some("y".into());
        Baseline::from_report(&f)
    };
    let (reg, imp) = verdict(&failing, &r);
    assert!(reg.is_empty(), "{reg:?}");
    assert_eq!(imp, ["a.dxf (dxf → dwg): now saves and reopens", "sub/b.dwg: now opens"]);
}

#[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
#[test]
fn a_panic_fails_even_when_the_baseline_was_taken_with_it() {
    use baseline::Baseline;
    let mut r = baseline_report();
    r.files[0].routes[0].save_error = Some("CRASH (panic): index out of bounds".into());
    let base = Baseline::from_report(&r);
    assert!(!base.files["a.dxf"].routes["dxf → dxf"].ok);
    let (reg, _) = verdict(&base, &r);
    assert_eq!(reg, ["a.dxf (dxf → dxf): CADCraft panicked"]);
    r.files[1].open_error = Some("CRASH (panic): x".into());
    let (reg, _) = verdict(&Baseline::from_report(&r), &r);
    assert_eq!(reg, ["a.dxf (dxf → dxf): CADCraft panicked", "sub/b.dwg: CADCraft panicked opening it"]);
}

#[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
#[test]
fn the_corpus_and_the_baseline_must_list_the_same_files_and_routes() {
    use baseline::Baseline;
    let r = baseline_report();
    let base = Baseline::from_report(&r);

    let mut fewer = r.clone();
    fewer.files.pop();
    let (reg, _) = verdict(&base, &fewer);
    assert_eq!(reg.len(), 1, "{reg:?}");
    assert!(reg[0].starts_with("sub/b.dwg: in the baseline but not in the corpus"), "{reg:?}");

    let (reg, _) = verdict(&Baseline::from_report(&fewer), &r);
    assert_eq!(reg.len(), 1, "{reg:?}");
    assert!(reg[0].starts_with("sub/b.dwg: not in the baseline"), "{reg:?}");

    let mut one_route = r.clone();
    one_route.files[0].routes.pop();
    let (reg, _) = verdict(&base, &one_route);
    assert_eq!(reg, ["a.dxf (dxf → dwg): in the baseline but not run"]);
    let (reg, _) = verdict(&Baseline::from_report(&one_route), &r);
    assert_eq!(reg, ["a.dxf (dxf → dwg): not in the baseline"]);
}

/// What the baseline records of the files read: a file that holds more than the drawing read from
/// it counts as before.
#[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
#[test]
fn what_opening_leaves_out_is_part_of_the_baseline() {
    use baseline::Baseline;
    let r = baseline_report();
    let base = Baseline::from_report(&r);
    let mut w = r.clone();
    w.files[0].read.totals.entry(Category::Read).or_default().lost = 3;
    let (reg, _) = verdict(&base, &w);
    assert_eq!(reg, ["a.dxf (read): read lost 0 → 3"]);
    assert!(base.files["a.dxf"].read.is_empty());
    assert_eq!(Baseline::from_report(&w).files["a.dxf"].read[&Category::Read], [3, 0, 0]);
}

/// The DWG library catches the panics of its reader and writer and reports them as plain errors;
/// they are panics all the same, and a baseline taken with one does not accept it.
#[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
#[test]
fn panics_the_dwg_library_catches_are_panics_too() {
    use baseline::Baseline;
    for text in [
        "the DWG reader failed on this file",
        "the DWG→DXF conversion failed on this file",
        "the DXF to DWG conversion failed on this file",
        "the DWG worker stopped while opening it; nothing else is affected",
    ] {
        let mut r = baseline_report();
        r.files[1].open_error = Some(text.into());
        let (reg, _) = verdict(&Baseline::from_report(&r), &r);
        assert_eq!(reg, ["sub/b.dwg: CADCraft panicked opening it"], "{text}");
        let mut r = baseline_report();
        r.files[0].routes[1].save_error = Some(text.into());
        let (reg, _) = verdict(&Baseline::from_report(&r), &r);
        assert_eq!(reg, ["a.dxf (dxf → dwg): CADCraft panicked"], "{text}");
    }
    // An ordinary failure to read is not one.
    let mut r = baseline_report();
    r.files[1].open_error = Some("not a DWG file".into());
    assert!(verdict(&Baseline::from_report(&r), &r).0.is_empty());
}

/// The DWG library's caught panics that do not say "failed on this file" are panics as well,
/// even where the baseline already has that open or save failing for an ordinary reason.
#[test]
fn caught_dwg_panics_in_other_words_are_not_known_failures() {
    use baseline::Baseline;
    use corpus::{CorpusReport, FileReport, RouteReport};
    // Rows only: one file that fails to open, one that opens and fails to save as DWG.
    fn run(open: &str, save: &str) -> CorpusReport {
        let unopened = FileReport { path: "a.dwg".into(), open_error: Some(open.into()), ..Default::default() };
        let route = RouteReport { route: "dxf → dwg".into(), save_error: Some(save.into()), ..Default::default() };
        let unsaved = FileReport { path: "b.dxf".into(), file_census: Some(Default::default()), routes: vec![route], ..Default::default() };
        CorpusReport { files: vec![unopened, unsaved], ..Default::default() }
    }
    let (open, save) = ("not a DWG file", "DXF: bad group code");
    let base = Baseline::from_report(&run(open, save));
    assert!(!base.files["a.dwg"].opens && !base.files["b.dxf"].routes["dxf → dwg"].ok, "{base:#?}");
    // An ordinary failure the baseline has is accepted.
    assert_eq!(base.check(&run(open, save)), baseline::Verdict::default());
    let panicked = ["a.dwg: CADCraft panicked opening it", "b.dxf (dxf → dwg): CADCraft panicked"];
    for text in ["the DWG application object conversion failed", "the DWG proxy conversion failed"] {
        assert_eq!(base.check(&run(text, save)).regressions, panicked[..1], "{text}");
    }
    for text in ["the DXF proxy class conversion failed", "the DXF→DWG conversion failed", "the DWG writer failed on this drawing"] {
        assert_eq!(base.check(&run(open, text)).regressions, panicked[1..], "{text}");
    }
}

/// A census that did not run leaves every "read" number at 0: that is not a file that reads
/// better, it is a check that did not happen.
#[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
#[test]
fn a_census_that_did_not_run_is_not_an_improvement() {
    use baseline::Baseline;
    let mut r = baseline_report();
    r.files[0].read.totals.entry(Category::Read).or_default().lost = 56;
    let base = Baseline::from_report(&r);
    assert_eq!(verdict(&base, &r), (vec![], vec![]));
    let mut broken = r.clone();
    broken.files[0].file_census = None;
    broken.files[0].read = Comparison::default();
    let (reg, imp) = verdict(&base, &broken);
    assert_eq!(reg, ["a.dxf: what the file holds could not be counted, so what reading leaves out is unknown"]);
    assert!(imp.is_empty(), "{imp:?}");
}

/// Everything a baseline records survives its file, including what reading leaves out and the
/// records a writer can't write.
#[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
#[test]
fn a_baseline_with_read_counts_and_unwritten_types_reads_back() {
    use baseline::Baseline;
    let mut r = baseline_report();
    r.files[0].read.totals.entry(Category::Read).or_default().lost = 5;
    r.files[0].routes[1].not_written.insert("ACME_WIDGET".into(), 2);
    let base = Baseline::from_report(&r);
    assert_eq!(base.files["a.dxf"].read[&Category::Read], [5, 0, 0]);
    assert_eq!(base.files["a.dxf"].routes["dxf → dwg"].not_written["ACME_WIDGET"], 2);
    let again = Baseline::from_json(&base.to_json()).unwrap();
    assert_eq!(again, base);
    assert_eq!(verdict(&again, &r), (vec![], vec![]));
}

/// A census that cannot count a file is a check that did not happen, also against a baseline
/// that records no read losses for it.
#[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
#[test]
fn an_uncounted_file_fails_even_when_the_baseline_has_no_read_losses() {
    use baseline::Baseline;
    let r = baseline_report();
    let base = Baseline::from_report(&r);
    assert!(base.files["a.dxf"].read.is_empty());
    let mut broken = r.clone();
    broken.files[0].file_census = None;
    let (reg, imp) = verdict(&base, &broken);
    assert_eq!(reg, ["a.dxf: what the file holds could not be counted, so what reading leaves out is unknown"]);
    assert!(imp.is_empty(), "{imp:?}");
}

/// The harness's own steps after a file opens do not stop a run when they panic; they leave a
/// note, and the baseline does not accept it, with or without read losses on record.
#[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
#[test]
fn a_panic_counting_or_comparing_what_was_read_is_a_regression() {
    use baseline::Baseline;
    for note in
        ["comparing what was read with the file: CRASH (panic): index out of bounds", "counting what was read: CRASH (panic): index out of bounds"]
    {
        let mut r = baseline_report();
        r.files[0].open_notes.push(note.into());
        let (reg, _) = verdict(&Baseline::from_report(&r), &r);
        assert_eq!(reg, [format!("a.dxf: CADCraft panicked ({note})")]);
    }
    // An ordinary note is not one.
    let mut r = baseline_report();
    r.files[0].open_notes.push("12 record(s) of the OBJECTS section couldn't be placed and were skipped".into());
    assert!(verdict(&Baseline::from_report(&r), &r).0.is_empty());
}

/// A route that saves but does not reopen still knows what the writer could not write.
#[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
#[test]
fn unwritten_types_are_compared_when_a_route_does_not_reopen() {
    use baseline::Baseline;
    let mut r = baseline_report();
    r.files[0].routes[1].reopen_error = Some("the saved file is damaged".into());
    let base = Baseline::from_report(&r);
    assert_eq!(verdict(&base, &r), (vec![], vec![]));
    let mut worse = r.clone();
    let before = r.files[0].routes[1].not_written["ACME_WIDGET"];
    *worse.files[0].routes[1].not_written.get_mut("ACME_WIDGET").unwrap() += 1;
    let (reg, _) = verdict(&base, &worse);
    assert_eq!(reg, [format!("a.dxf (dxf → dwg): not written: ACME_WIDGET {before} → {}", before + 1)]);
}

/// A run that does not save a route has no unwritten types to compare, and a failed comparison of
/// what was read is a panic, not a file that reads better.
#[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
#[test]
fn a_run_that_did_not_get_so_far_is_not_judged_by_what_it_did_not_reach() {
    use baseline::Baseline;
    let mut r = baseline_report();
    r.files[0].routes[1].reopen_error = Some("the saved file is damaged".into());
    let base = Baseline::from_report(&r);
    let mut worse = r.clone();
    worse.files[0].routes[1].reopen_error = None;
    worse.files[0].routes[1].save_error = Some("the writer failed".into());
    worse.files[0].routes[1].not_written.clear();
    assert_eq!(verdict(&base, &worse), (vec![], vec![]));

    let mut r = baseline_report();
    r.files[0].read.totals.entry(Category::Read).or_default().lost = 5;
    let base = Baseline::from_report(&r);
    let mut panicked = r.clone();
    panicked.files[0].read = Comparison::default();
    panicked.files[0].open_notes.push("comparing what was read with the file: CRASH (panic): x".into());
    let (reg, imp) = verdict(&base, &panicked);
    assert_eq!(reg, ["a.dxf: CADCraft panicked (comparing what was read with the file: CRASH (panic): x)"]);
    assert!(imp.is_empty(), "{imp:?}");
}

/// A route that starts to work is an improvement, and the types the writer cannot write are still
/// compared with what the baseline lists.
#[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
#[test]
fn a_route_that_starts_to_work_still_has_its_unwritten_types_compared() {
    use baseline::Baseline;
    let mut r = baseline_report();
    r.files[0].routes[1].reopen_error = Some("the saved file is damaged".into());
    let base = Baseline::from_report(&r);
    let mut better = r.clone();
    better.files[0].routes[1].reopen_error = None;
    let (reg, imp) = verdict(&base, &better);
    assert!(reg.is_empty(), "{reg:?}");
    assert_eq!(imp, ["a.dxf (dxf → dwg): now saves and reopens"]);
    *better.files[0].routes[1].not_written.get_mut("ACME_WIDGET").unwrap() += 1;
    let before = r.files[0].routes[1].not_written["ACME_WIDGET"];
    let (reg, imp) = verdict(&base, &better);
    assert_eq!(reg, [format!("a.dxf (dxf → dwg): not written: ACME_WIDGET {before} → {}", before + 1)]);
    assert_eq!(imp, ["a.dxf (dxf → dwg): now saves and reopens"]);
}

/// A baseline over the size a run reads is not written.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_baseline_over_the_size_a_run_reads_does_not_fit() {
    assert!(baseline::fits(&"x".repeat(baseline::MAX_BYTES as usize)));
    assert!(!baseline::fits(&"x".repeat(baseline::MAX_BYTES as usize + 1)));
}

/// A scratch folder of its own.
#[cfg(not(target_arch = "wasm32"))]
fn scratch_dir(tag: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("cc-io-replace-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn replacing_a_file_makes_it_new_and_leaves_no_temp_behind() {
    let d = scratch_dir("plain");
    let f = d.join("report.json");
    corpus::replace_file(&f, b"one").unwrap();
    corpus::replace_file(&f, b"two").unwrap();
    assert_eq!(std::fs::read(&f).unwrap(), b"two");
    let left: Vec<_> = std::fs::read_dir(&d).unwrap().map(|e| e.unwrap().file_name()).collect();
    assert_eq!(left.len(), 1, "{left:?}");
    assert!(corpus::replace_file(&d.join("nope").join("x"), b"x").is_err());
    let _ = std::fs::remove_dir_all(&d);
}

/// A hard link cannot be seen from the path; writing to it would change the other name too.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn replacing_a_file_does_not_write_through_a_hard_link() {
    let d = scratch_dir("hard");
    let (other, f) = (d.join("baseline.json"), d.join("report.json"));
    std::fs::write(&other, "keep").unwrap();
    std::fs::hard_link(&other, &f).unwrap();
    corpus::replace_file(&f, b"new").unwrap();
    assert_eq!(std::fs::read_to_string(&other).unwrap(), "keep");
    assert_eq!(std::fs::read_to_string(&f).unwrap(), "new");
    let _ = std::fs::remove_dir_all(&d);
}

#[cfg(all(unix, not(target_arch = "wasm32")))]
#[test]
fn replacing_a_file_does_not_write_through_a_symlink() {
    let d = scratch_dir("sym");
    let (other, f) = (d.join("baseline.json"), d.join("report.json"));
    std::fs::write(&other, "keep").unwrap();
    std::os::unix::fs::symlink(&other, &f).unwrap();
    corpus::replace_file(&f, b"new").unwrap();
    assert_eq!(std::fs::read_to_string(&other).unwrap(), "keep");
    assert_eq!(std::fs::read_to_string(&f).unwrap(), "new");
    assert!(!std::fs::symlink_metadata(&f).unwrap().file_type().is_symlink());
    // A link to nowhere is replaced as well.
    let gone = d.join("gone.json");
    let dangling = d.join("dangling.json");
    std::os::unix::fs::symlink(&gone, &dangling).unwrap();
    corpus::replace_file(&dangling, b"new").unwrap();
    assert!(!gone.exists(), "a file was made where the link pointed");
    let _ = std::fs::remove_dir_all(&d);
}

/// The temp name does not grow with the destination's: a name near the 255-byte limit works.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn replacing_a_file_with_a_name_near_the_limit_works() {
    let d = scratch_dir("long");
    let f = d.join(format!("{}.json", "n".repeat(245)));
    corpus::replace_file(&f, b"one").unwrap();
    corpus::replace_file(&f, b"two").unwrap();
    assert_eq!(std::fs::read(&f).unwrap(), b"two");
    assert_eq!(std::fs::read_dir(&d).unwrap().count(), 1);
    let _ = std::fs::remove_dir_all(&d);
}

/// A DWG library error that is not a caught panic stays an ordinary failure: the panic texts must
/// not be mistaken for the library's other errors (or the worker's that are not a stopped worker).
#[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
#[test]
fn ordinary_dwg_failures_are_not_panics() {
    use baseline::Baseline;
    for text in [
        "not a DWG file",
        "DWG: the file is 12.0 MB, larger than the 8.0 MB accepted by this bridge",
        "DWG: the file's objects couldn't be read",
        "DXF: unexpected end of file",
        "DWG write: unsupported version",
        "DWG\u{2192}DXF: the output is too large",
        "the DWG worker could not start (no pipes); nothing else is affected",
        "the DWG worker could not read its request: broken pipe",
        "opening it took too long, so the DWG worker was stopped; nothing else is affected",
        "the writer failed",
    ] {
        let mut r = baseline_report();
        r.files[1].open_error = Some(text.into());
        r.files[0].routes[1].save_error = Some(text.into());
        r.files[0].routes[1].reopen_error = Some(text.into());
        let (reg, _) = verdict(&Baseline::from_report(&r), &r);
        assert!(reg.is_empty(), "{text}: {reg:?}");
    }
}

/// A panic the DWG library catches inside one proxy record is a note, not an error; it is a panic
/// all the same. An ordinary note about a record that was left out is not.
#[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
#[test]
fn a_panic_the_dwg_library_notes_for_one_record_is_a_panic() {
    use baseline::Baseline;
    let note = "DWG: proxy entity 2F left out: application record conversion failed";
    let mut r = baseline_report();
    r.files[1].open_notes.push(note.into());
    let (reg, _) = verdict(&Baseline::from_report(&r), &r);
    assert_eq!(reg, [format!("sub/b.dwg: CADCraft panicked ({note})")]);
    // The note's panic does not make the comparison count as empty: the read numbers are still compared.
    let mut r = baseline_report();
    r.files[1].open_notes.push(note.into());
    let base = Baseline::from_report(&r);
    r.files[1].read.totals.entry(Category::Read).or_default().lost = 2;
    let (reg, _) = verdict(&base, &r);
    assert!(reg.iter().any(|l| l.contains("read lost 0 \u{2192} 2")), "{reg:?}");
    let mut r = baseline_report();
    r.files[1].open_notes.push("DWG: proxy entity 2F left out: unknown class".into());
    assert!(verdict(&Baseline::from_report(&r), &r).0.is_empty());
}

/// The same panic noted only while the saved file is read back belongs to that route.
#[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
#[test]
fn a_panic_noted_only_when_a_saved_file_is_reopened_is_a_panic() {
    use baseline::Baseline;
    let note = "DWG: proxy entity 2F left out: application record conversion failed";
    let mut r = baseline_report();
    r.files[0].routes[1].reopen_notes.push(note.into());
    let (reg, _) = verdict(&Baseline::from_report(&r), &r);
    assert_eq!(reg, [format!("a.dxf (dxf \u{2192} dwg): CADCraft panicked reopening it ({note})")]);
    // An ordinary note there, and the harness's guard (a panic in its own step), are told apart.
    let mut r = baseline_report();
    r.files[0].routes[1].reopen_notes.push("DWG: proxy entity 2F left out: unknown class".into());
    assert!(verdict(&Baseline::from_report(&r), &r).0.is_empty());
    let mut r = baseline_report();
    r.files[0].routes[1].reopen_notes.push("CRASH (panic): counting what was read".into());
    let (reg, _) = verdict(&Baseline::from_report(&r), &r);
    assert_eq!(reg.len(), 1, "{reg:?}");
}

/// A saved file that cannot be kept is the harness's note, not the reader's: its path names a
/// panic text here, and the route still reopened, so it is not reported as a panic.
#[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
#[test]
fn a_keep_failure_whose_path_names_a_panic_is_not_a_panic() {
    use baseline::Baseline;
    use corpus::{Format, round_trip};
    let d = scratch_dir("keep-failed");
    // The keep folder is a file, so the saved file cannot be written into it.
    let blocker = d.join("not-a-folder");
    std::fs::write(&blocker, b"x").unwrap();
    let keep = blocker.join("application record conversion failed.dxf.roundtrip.dxf");
    let r = round_trip(&drawing(), Format::Dxf, Format::Dxf, &Options::default(), Some(&keep));
    let _ = std::fs::remove_dir_all(&d);
    assert!(r.reopen_error.is_none(), "{r:#?}");
    assert!(r.reopen_notes.iter().any(|n| n.starts_with(corpus::KEEP_FAILED_NOTE)), "{:?}", r.reopen_notes);
    let mut report = baseline_report();
    report.files[0].routes[0] = r;
    let (reg, _) = verdict(&Baseline::from_report(&report), &report);
    assert!(reg.is_empty(), "{reg:?}");
}
