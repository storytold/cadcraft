//! A kept record draws its saved graphics as block contents, so a locked picture inside them is
//! as protected as one inside an ordinary nested reference.

use std::sync::Arc;

use cadcraft_engine::Session;
use cadcraft_engine::doc::{Attrib, Block, Common, Drawing, Entity, EntityKind, Handle, Image, Insert, Layer, RawTag, Space, Text, Unknown};
use cadcraft_engine::select;
use cadcraft_geom::{Bounds2, Vec2, Vec3};
use serde_json::json;

/// The probe point inside the 8 x 4 picture and a point on its painted left edge.
const INSIDE: Vec2 = Vec2 { x: 4.0, y: 2.0 };
const EDGE: Vec2 = Vec2 { x: 4.0, y: 0.0 };

/// A block holding one locked 8 x 4 picture, an outer block holding it either through a plain
/// reference or through a kept dimension's saved graphics, and one model reference of the outer
/// block.
fn saved_dimension_in_a_block() -> (Drawing, Handle) {
    let mut d = Drawing::new_metric();
    let mut common = Common::default();
    common.set_image_position_locked(true);
    let mut picture = Block::new("SAMPLE_PICTURE");
    picture.entities.push(Entity {
        handle: Handle(0x900),
        common,
        kind: EntityKind::Image(Image {
            insert: Vec3::ZERO,
            u: Vec3::new(1.0, 0.0, 0.0),
            v: Vec3::new(0.0, 1.0, 0.0),
            size: Vec2::new(8.0, 4.0),
            ..Default::default()
        }),
    });
    d.blocks.insert(picture.name.clone(), Arc::new(picture));
    let inner = Entity::new(Handle(0x901), EntityKind::Insert(Insert { block: "SAMPLE_PICTURE".into(), ..Default::default() }));
    let mut outer = Block::new("SAMPLE_OUTER");
    outer.entities.push(Entity::new(
        Handle(0x902),
        EntityKind::Unknown(Unknown {
            dxf_type: "LARGE_RADIAL_DIMENSION".into(),
            tags: vec![RawTag { code: 100, value: "AcDbDimension".into() }, RawTag { code: 2, value: "SAMPLE_PICTURE".into() }],
            graphics: vec![inner],
        }),
    ));
    d.blocks.insert(outer.name.clone(), Arc::new(outer));
    let h = d
        .add(&Space::Model, Common::default(), EntityKind::Insert(Insert { block: "SAMPLE_OUTER".into(), ..Default::default() }))
        .expect("the outer reference");
    (d, h)
}

/// The same structure through an ordinary nested reference: the control that must behave the same.
fn nested_reference() -> (Drawing, Handle) {
    let (mut d, _) = saved_dimension_in_a_block();
    let mut outer = Block::new("SAMPLE_PLAIN_OUTER");
    outer.entities.push(Entity::new(Handle(0x911), EntityKind::Insert(Insert { block: "SAMPLE_PICTURE".into(), ..Default::default() })));
    d.blocks.insert(outer.name.clone(), Arc::new(outer));
    let h = d
        .add(&Space::Model, Common::default(), EntityKind::Insert(Insert { block: "SAMPLE_PLAIN_OUTER".into(), ..Default::default() }))
        .expect("the plain outer reference");
    (d, h)
}

#[test]
fn a_saved_dimension_in_a_block_keeps_the_picture_edge_reachable_and_its_interior_closed() {
    for (d, h) in [saved_dimension_in_a_block(), nested_reference()] {
        let list = cadcraft_render::build_entities(&d, std::iter::once(d.entity(h).unwrap().as_ref()), &Default::default());
        assert!(!list.prims.is_empty(), "the renderer draws the picture through the record");
        assert_eq!(select::pick(&d, &Space::Model, EDGE, 0.01), Some(h), "the painted edge is a target");
        assert_eq!(select::pick(&d, &Space::Model, INSIDE, 0.01), None, "the protected interior is not");
        assert!(select::pick_all(&d, &Space::Model, INSIDE, 0.01).is_empty(), "hover/cycling does not list it");
        assert!(select::entity_distance(&d, d.entity(h).unwrap(), INSIDE, 0.01) > 0.01, "the distance does not pass through the paint");
    }
}

#[test]
fn a_saved_dimension_in_a_block_hides_its_picture_from_the_area_routes() {
    let (d, _) = saved_dimension_in_a_block();
    let inside = Bounds2::new(Vec2::new(3.7, 1.8), Vec2::new(4.3, 2.2));
    assert!(select::select_window(&d, &Space::Model, inside, true).is_empty(), "crossing inside the paint");
    assert!(select::select_fence(&d, &Space::Model, &[Vec2::new(3.7, 2.0), Vec2::new(4.3, 2.0)]).is_empty(), "fence inside the paint");
    let poly = [Vec2::new(3.7, 1.8), Vec2::new(4.3, 1.8), Vec2::new(4.3, 2.2), Vec2::new(3.7, 2.2)];
    assert!(select::select_polygon(&d, &Space::Model, &poly, true).is_empty(), "crossing polygon inside the paint");
    let all = Bounds2::new(Vec2::new(-1.0, -1.0), Vec2::new(9.0, 5.0));
    assert_eq!(select::select_window(&d, &Space::Model, all, false).len(), 1, "a window that encloses the whole drawn reference still selects it");
}

#[test]
fn a_saved_dimension_in_a_block_keeps_its_picture_edge_control() {
    let (d, h) = saved_dimension_in_a_block();
    let target = select::image_edge_target(&d, &Space::Model, &[], EDGE, 0.01, None).expect("the painted edge control");
    assert_eq!(target.top, h);
    assert_eq!(target.owner.as_deref(), Some("SAMPLE_PICTURE"), "the edge names the definition that holds the picture");
}

#[test]
fn the_lock_command_unlocks_the_picture_reached_through_a_saved_dimension() {
    let mut s = Session::new();
    {
        let d = s.doc_mut().unwrap();
        let mut common = Common::default();
        common.set_image_position_locked(true);
        let mut picture = Block::new("SAMPLE_PICTURE");
        picture.entities.push(Entity {
            handle: Handle(0x900),
            common,
            kind: EntityKind::Image(Image {
                insert: Vec3::ZERO,
                u: Vec3::new(1.0, 0.0, 0.0),
                v: Vec3::new(0.0, 1.0, 0.0),
                size: Vec2::new(8.0, 4.0),
                ..Default::default()
            }),
        });
        d.blocks.insert(picture.name.clone(), Arc::new(picture));
        let inner = Entity::new(Handle(0x901), EntityKind::Insert(Insert { block: "SAMPLE_PICTURE".into(), ..Default::default() }));
        let mut outer = Block::new("SAMPLE_OUTER");
        outer.entities.push(Entity::new(
            Handle(0x902),
            EntityKind::Unknown(Unknown { dxf_type: "LARGE_RADIAL_DIMENSION".into(), tags: Vec::new(), graphics: vec![inner] }),
        ));
        d.blocks.insert(outer.name.clone(), Arc::new(outer));
        d.add(&Space::Model, Common::default(), EntityKind::Insert(Insert { block: "SAMPLE_OUTER".into(), ..Default::default() }))
            .expect("the outer reference");
    }
    let h = s.doc().unwrap().model.iter().next().unwrap().handle;
    let target = select::image_edge_target(s.doc().unwrap(), &Space::Model, &[], EDGE, 0.01, None).expect("the painted edge control");
    let leaf = target.leaf;
    let owner = target.owner.clone().expect("the picture's definition");
    s.execute("imagepositionlock", &json!({ "handle": leaf.hex(), "block": owner, "locked": false })).expect("the lock command");
    assert!(!s.doc().unwrap().block(&owner).unwrap().entities.get(leaf).unwrap().common.image_position_locked());
    assert_eq!(select::pick(s.doc().unwrap(), &Space::Model, INSIDE, 0.01), Some(h), "an unlocked picture is reached as the reference's content");
}

#[test]
fn a_saved_dimension_survives_a_dxf_round_trip_with_its_lock() {
    let (d, _) = saved_dimension_in_a_block();
    let bytes = cadcraft_io::write(&d, "synthetic.dxf").expect("write");
    let loaded = cadcraft_io::read(&bytes, "synthetic.dxf").expect("read");
    let outer = loaded.block("SAMPLE_OUTER").expect("the outer definition");
    let kept = outer.entities.iter().next().expect("the kept record");
    assert!(matches!(&kept.kind, EntityKind::Unknown(u) if !u.graphics.is_empty()), "the reader rebuilds the saved graphics");
    assert!(
        loaded.block("SAMPLE_PICTURE").unwrap().entities.get(Handle(0x900)).unwrap().common.image_position_locked(),
        "the lock stays with the picture"
    );
    assert_eq!(select::pick(&loaded, &Space::Model, INSIDE, 0.01), None, "the restored record keeps the interior closed");
}

#[test]
fn nested_saved_graphics_in_a_multi_graphic_list_are_walked() {
    let mut d = Drawing::new_metric();
    let mut common = Common::default();
    common.set_image_position_locked(true);
    let mut picture = Block::new("SAMPLE_GRAPHIC_PICTURE");
    picture.entities.push(Entity {
        handle: Handle(0xA00),
        common,
        kind: EntityKind::Image(Image {
            insert: Vec3::ZERO,
            u: Vec3::new(1.0, 0.0, 0.0),
            v: Vec3::new(0.0, 1.0, 0.0),
            size: Vec2::new(8.0, 4.0),
            ..Default::default()
        }),
    });
    d.blocks.insert(picture.name.clone(), Arc::new(picture));
    let inner = Entity::new(Handle(0xA01), EntityKind::Insert(Insert { block: "SAMPLE_GRAPHIC_PICTURE".into(), ..Default::default() }));
    let off_probe =
        Entity::new(Handle(0xA03), EntityKind::Line(cadcraft_engine::doc::Line { a: Vec3::new(-1.0, 0.0, 0.0), b: Vec3::new(-1.0, 4.0, 0.0) }));
    let nested = Entity::new(
        Handle(0xA02),
        EntityKind::Unknown(Unknown { dxf_type: "ACAD_PROXY_ENTITY".into(), tags: Vec::new(), graphics: vec![off_probe, inner] }),
    );
    let mut outer = Block::new("SAMPLE_GRAPHIC_OUTER");
    outer.entities.push(nested);
    d.blocks.insert(outer.name.clone(), Arc::new(outer));
    let h = d
        .add(&Space::Model, Common::default(), EntityKind::Insert(Insert { block: "SAMPLE_GRAPHIC_OUTER".into(), ..Default::default() }))
        .expect("the outer reference");
    assert_eq!(select::pick(&d, &Space::Model, EDGE, 0.01), Some(h), "a paint on the edge is a target");
    assert_eq!(select::pick(&d, &Space::Model, INSIDE, 0.01), None, "a nested saved graphic protects its interior too");
}

#[test]
fn a_saved_dimension_directly_in_model_space_is_not_a_selection_target() {
    let mut d = Drawing::new_metric();
    let mut common = Common::default();
    common.set_image_position_locked(true);
    let mut picture = Block::new("SAMPLE_DIRECT_PICTURE");
    picture.entities.push(Entity {
        handle: Handle(0xB00),
        common,
        kind: EntityKind::Image(Image {
            insert: Vec3::ZERO,
            u: Vec3::new(1.0, 0.0, 0.0),
            v: Vec3::new(0.0, 1.0, 0.0),
            size: Vec2::new(8.0, 4.0),
            ..Default::default()
        }),
    });
    d.blocks.insert(picture.name.clone(), Arc::new(picture));
    let inner = Entity::new(Handle(0xB01), EntityKind::Insert(Insert { block: "SAMPLE_DIRECT_PICTURE".into(), ..Default::default() }));
    let direct = Entity::new(
        Handle(0xB02),
        EntityKind::Unknown(Unknown { dxf_type: "LARGE_RADIAL_DIMENSION".into(), tags: Vec::new(), graphics: vec![inner] }),
    );
    let h = d.add(&Space::Model, Common::default(), direct.kind).expect("the saved record");
    let record = d.entity(h).unwrap().clone();
    assert!(cadcraft_engine::image_lock::is_image_container(&record), "the record draws block content");
    // A kept record is drawn but not selectable, so no selection route takes it and it has no
    // edge control to reach. A container that shows a record like this still follows its lock.
    assert_eq!(select::pick(&d, &Space::Model, Vec2::new(4.0, 0.0), 0.01), None, "not selectable");
    assert!(select::pick_all(&d, &Space::Model, Vec2::new(4.0, 0.0), 0.01).is_empty());
    assert!(select::image_edge_target(&d, &Space::Model, &[], Vec2::new(4.0, 0.0), 0.01, None).is_none());
}

/// The visible label with a picture the view does not draw: the picture's own flag off, or its
/// layer frozen in the requested viewport.
fn label_with_hidden_picture(frozen_viewport: bool) -> (Drawing, Drawing, Handle) {
    let mut plain = Drawing::new_metric();
    if frozen_viewport {
        plain.layers.push(Layer { name: "SAMPLE_FROZEN_PICTURE".into(), ..Default::default() });
    }
    let name = if frozen_viewport { "SAMPLE_VISIBLE_LABEL_VIEW" } else { "SAMPLE_VISIBLE_LABEL" };
    let mut b = Block::new(name);
    b.entities.push(Entity::new(
        Handle(0x950),
        EntityKind::Text(Text {
            insert: Vec3::ZERO,
            align_pt: None,
            height: 1.0,
            value: "I    I".into(),
            rotation: 0.0,
            width_factor: 1.0,
            oblique: 0.0,
            style: "Standard".into(),
            halign: cadcraft_engine::doc::HAlign::Left,
            valign: cadcraft_engine::doc::VAlign::Baseline,
            backwards: false,
            upside_down: false,
        }),
    ));
    let mut common = Common::default();
    if frozen_viewport {
        common.layer = "SAMPLE_FROZEN_PICTURE".into();
    } else {
        common.visible = false;
    }
    b.entities.push(Entity {
        handle: Handle(0x951),
        common,
        kind: EntityKind::Image(Image {
            insert: Vec3::new(100.0, 100.0, 0.0),
            u: Vec3::new(1.0, 0.0, 0.0),
            v: Vec3::new(0.0, 1.0, 0.0),
            size: Vec2::new(8.0, 4.0),
            ..Default::default()
        }),
    });
    plain.blocks.insert(name.into(), Arc::new(b));
    let top = plain
        .add(&Space::Model, Common::default(), EntityKind::Insert(Insert { block: name.into(), ..Default::default() }))
        .expect("the label reference");
    let label = match &plain.block(name).unwrap().entities.iter().next().unwrap().kind {
        EntityKind::Text(t) => t.clone(),
        _ => panic!("synthetic label"),
    };
    plain.model.modify(top, |e| {
        if let EntityKind::Insert(i) = &mut e.kind {
            i.attribs.push(Attrib {
                tag: "LABEL".into(),
                text: label.clone(),
                invisible: false,
                constant: false,
                prompt: String::new(),
                props: Default::default(),
                multiline: None,
                modes: Default::default(),
            });
        }
    });
    let mut locked = plain.clone();
    Arc::make_mut(locked.blocks.get_mut(name).unwrap()).entities.modify(Handle(0x951), |e| e.common.set_image_position_locked(true));
    (plain, locked, top)
}

#[test]
fn a_hidden_locked_picture_does_not_change_a_visible_label_target() {
    let (plain, locked, top) = label_with_hidden_picture(false);
    let p = Vec2::new(1.0, 0.5);
    let before = select::pick(&plain, &Space::Model, p, 0.01);
    let after = select::pick(&locked, &Space::Model, p, 0.01);
    assert_eq!(before, Some(top), "the gap lies inside the visible label's text box");
    assert_eq!(before, after, "a hidden picture's lock must not add a target: parent {top:?}");
    let outside = Vec2::new(1.0, 1.25);
    assert_eq!(select::pick(&plain, &Space::Model, outside, 0.01), None);
    assert_eq!(select::pick(&locked, &Space::Model, outside, 0.01), None);
}

#[test]
fn a_viewport_frozen_locked_picture_does_not_change_a_visible_label_target() {
    let (plain, locked, top) = label_with_hidden_picture(true);
    let frozen = vec!["SAMPLE_FROZEN_PICTURE".to_string()];
    let p = Vec2::new(1.0, 0.5);
    let before = select::pick_in(&plain, &Space::Model, &frozen, p, 0.01);
    let after = select::pick_in(&locked, &Space::Model, &frozen, p, 0.01);
    assert_eq!(before, Some(top), "the visible label's text box remains a target");
    assert_eq!(before, after, "a viewport-frozen picture's lock must not add a target: parent {top:?}");
    let outside = Vec2::new(1.0, 1.25);
    assert_eq!(select::pick_in(&plain, &Space::Model, &frozen, outside, 0.01), None);
    assert_eq!(select::pick_in(&locked, &Space::Model, &frozen, outside, 0.01), None);
}

/// How a case hides the picture from the view. Every one leaves the reference and its visible
/// attribute on screen; only the picture's draw state differs.
#[derive(Clone, Copy, Debug, PartialEq)]
enum PictureState {
    /// The view paints the locked picture; only the lock's subset rule applies there.
    Painted,
    Hidden,
    OffLayer,
    FrozenViewport,
    HiddenObject,
    ClippedAway,
    AnnotativeElsewhere,
}

/// The same label reference with the picture in `state`, built twice: with the picture unlocked
/// (the ordinary drawing) and locked.
struct RuleCase {
    unlocked: Drawing,
    locked: Drawing,
    outer: Handle,
    /// A point on a drawn letter of the label.
    stroke: Vec2,
    frozen: Vec<String>,
    anno: cadcraft_engine::doc::AnnoView,
}

fn rule_case(state: PictureState, large: bool) -> RuleCase {
    let mut d = Drawing::new_metric();
    d.layers.push(Layer { name: "SAMPLE_OFF_PICTURE".into(), on: false, ..Default::default() });
    d.layers.push(Layer { name: "SAMPLE_FROZEN_PICTURE".into(), ..Default::default() });
    let mut label = Block::new("SAMPLE_LABEL");
    label.entities.push(Entity::new(
        Handle(0x950),
        EntityKind::Text(Text {
            insert: Vec3::ZERO,
            align_pt: None,
            height: 1.0,
            value: "I    I".into(),
            rotation: 0.0,
            width_factor: 1.0,
            oblique: 0.0,
            style: "Standard".into(),
            halign: cadcraft_engine::doc::HAlign::Left,
            valign: cadcraft_engine::doc::VAlign::Baseline,
            backwards: false,
            upside_down: false,
        }),
    ));
    let mut common = Common::default();
    match state {
        PictureState::Hidden => common.visible = false,
        PictureState::OffLayer => common.layer = "SAMPLE_OFF_PICTURE".into(),
        PictureState::FrozenViewport => common.layer = "SAMPLE_FROZEN_PICTURE".into(),
        _ => {}
    }
    let picture = Handle(0x951);
    label.entities.push(Entity {
        handle: picture,
        common,
        kind: EntityKind::Image(Image {
            insert: Vec3::new(100.0, 100.0, 0.0),
            u: Vec3::new(1.0, 0.0, 0.0),
            v: Vec3::new(0.0, 1.0, 0.0),
            size: Vec2::new(8.0, 4.0),
            ..Default::default()
        }),
    });
    label
        .entities
        .push(Entity::new(Handle(0x952), EntityKind::Line(cadcraft_engine::doc::Line { a: Vec3::new(7.0, 0.5, 0.0), b: Vec3::new(8.0, 0.5, 0.0) })));
    d.blocks.insert("SAMPLE_LABEL".into(), Arc::new(label));
    let mut outer_common = Common::default();
    if state == PictureState::AnnotativeElsewhere {
        outer_common.anno_scales.push(cadcraft_engine::doc::AnnoScale::new("1:10", 1.0, 10.0));
        d.header.set_i64("ANNOALLVISIBLE", 0);
    }
    let mut outer = Insert { block: "SAMPLE_LABEL".into(), ..Default::default() };
    if state == PictureState::ClippedAway {
        // The clip keeps the label and cuts the whole picture away.
        outer.clip = Some(cadcraft_engine::doc::ClipBoundary::new(vec![Vec2::new(-5.0, -5.0), Vec2::new(20.0, 10.0)]));
    }
    let top = d.add(&Space::Model, outer_common, EntityKind::Insert(outer)).expect("the label reference");
    let text = match &d.block("SAMPLE_LABEL").unwrap().entities.iter().next().unwrap().kind {
        EntityKind::Text(t) => t.clone(),
        _ => panic!("synthetic label"),
    };
    d.model.modify(top, |e| {
        if let EntityKind::Insert(i) = &mut e.kind {
            i.attribs.push(Attrib {
                tag: "LABEL".into(),
                text: text.clone(),
                invisible: false,
                constant: false,
                prompt: String::new(),
                props: Default::default(),
                multiline: None,
                modes: Default::default(),
            });
        }
    });
    if state == PictureState::HiddenObject {
        d.hidden_objects.insert(picture);
    }
    if large {
        for i in 0..300u64 {
            d.add(
                &Space::Model,
                Common::default(),
                EntityKind::Line(cadcraft_engine::doc::Line { a: Vec3::new(1000.0 + i as f64, 0.0, 0.0), b: Vec3::new(1000.0 + i as f64, 1.0, 0.0) }),
            )
            .expect("a filler line");
        }
    }
    let mut locked = d.clone();
    Arc::make_mut(locked.blocks.get_mut("SAMPLE_LABEL").unwrap()).entities.modify(picture, |e| e.common.set_image_position_locked(true));
    let frozen = if state == PictureState::FrozenViewport { vec!["SAMPLE_FROZEN_PICTURE".to_string()] } else { Vec::new() };
    let anno = if state == PictureState::AnnotativeElsewhere {
        cadcraft_engine::doc::AnnoView::Viewport(1.0)
    } else {
        cadcraft_engine::doc::AnnoView::Drawing
    };
    RuleCase { unlocked: d, locked, outer: top, stroke: label_stroke(&text), frozen, anno }
}

/// The middle of the first segment the label's text draws.
fn label_stroke(text: &Text) -> Vec2 {
    let d = Drawing::new_metric();
    let e = Entity::new(Handle(0x9A0), EntityKind::Text(text.clone()));
    let list = cadcraft_render::build_entities(&d, std::iter::once(&e), &Default::default());
    let segment = list.prims.iter().find_map(|p| match list.points(p) {
        [a, b, ..] => Some((*a + *b) / 2.0),
        _ => None,
    });
    segment.expect("the label draws a segment")
}

impl RuleCase {
    fn view(&self) -> cadcraft_engine::PickView<'_> {
        cadcraft_engine::PickView::in_viewport(&self.frozen, self.anno)
    }
}

/// Every route's answer, as a comparable list: points, hover, windows, crossing, fence, polygon,
/// distance, snap (where the route has no view) and extents.
#[derive(Debug, PartialEq)]
struct Answers {
    points: Vec<Option<Handle>>,
    hover: Vec<Vec<Handle>>,
    windows: Vec<Vec<Handle>>,
    crossings: Vec<Vec<Handle>>,
    fences: Vec<Vec<Handle>>,
    polygons: Vec<Vec<Handle>>,
    distances: Vec<f64>,
    snapped: Vec<Option<(Vec2, u32, &'static str)>>,
    bounds: Option<[f64; 4]>,
}

fn answers(case: &RuleCase) -> Answers {
    let view = case.view();
    let p_in = Vec2::new(104.0, 102.0);
    let p_label = Vec2::new(1.0, 0.5);
    let outside = Vec2::new(1.0, 1.25);
    let points =
        [p_in, p_label, case.stroke, outside].iter().map(|p| select::pick_in(&case.unlocked, &Space::Model, view, *p, 0.01)).collect::<Vec<_>>();
    let hover = [p_in, p_label].iter().map(|p| select::pick_all_in(&case.unlocked, &Space::Model, view, *p, 0.01)).collect();
    let all = Bounds2::new(Vec2::new(-2.0, -2.0), Vec2::new(9.0, 3.0));
    let inside = Bounds2::new(Vec2::new(103.7, 101.8), Vec2::new(104.3, 102.2));
    let windows = [all, inside].iter().map(|b| select::select_window_in(&case.unlocked, &Space::Model, view, *b, false)).collect();
    let crossings = [all, inside].iter().map(|b| select::select_window_in(&case.unlocked, &Space::Model, view, *b, true)).collect();
    let fence = [Vec2::new(103.7, 102.0), Vec2::new(104.3, 102.0)];
    let fence_label = [Vec2::new(0.5, 0.5), Vec2::new(1.5, 0.5)];
    let fences = [&fence[..], &fence_label[..]].iter().map(|f| select::select_fence_in(&case.unlocked, &Space::Model, view, f)).collect();
    let polygon = [Vec2::new(103.7, 101.8), Vec2::new(104.3, 101.8), Vec2::new(104.3, 102.2), Vec2::new(103.7, 102.2)];
    let polygon_label = [Vec2::new(-1.0, -1.0), Vec2::new(6.0, -1.0), Vec2::new(6.0, 2.0), Vec2::new(-1.0, 2.0)];
    let polygons =
        [&polygon[..], &polygon_label[..]].iter().map(|p| select::select_polygon_in(&case.unlocked, &Space::Model, view, p, true)).collect();
    let model = case.unlocked.entity(case.outer).expect("the reference");
    let distances = [p_in, p_label].iter().map(|p| select::entity_distance_through(&case.unlocked, model, *p, 0.01, view)).collect();
    let snapped = if case.frozen.is_empty() && case.anno == cadcraft_engine::doc::AnnoView::Drawing {
        [Vec2::new(7.0, 0.5)]
            .iter()
            .map(|p| {
                cadcraft_engine::snap::osnap(&case.unlocked, &Space::Model, *p, 0.05, cadcraft_engine::snap::mode::END, None, false)
                    .map(|h| (h.point, h.mode, h.name))
            })
            .collect()
    } else {
        Vec::new()
    };
    let b = cadcraft_engine::doc::entity_bounds(&case.unlocked, model, 0);
    let bounds = (!b.is_empty()).then_some([b.min.x, b.min.y, b.max.x, b.max.y]);
    Answers { points, hover, windows, crossings, fences, polygons, distances, snapped, bounds }
}

/// The same answers on the locked drawing, for every route.
fn locked_answers(case: &RuleCase) -> Answers {
    let view = case.view();
    let p_in = Vec2::new(104.0, 102.0);
    let p_label = Vec2::new(1.0, 0.5);
    let outside = Vec2::new(1.0, 1.25);
    let points =
        [p_in, p_label, case.stroke, outside].iter().map(|p| select::pick_in(&case.locked, &Space::Model, view, *p, 0.01)).collect::<Vec<_>>();
    let hover = [p_in, p_label].iter().map(|p| select::pick_all_in(&case.locked, &Space::Model, view, *p, 0.01)).collect();
    let all = Bounds2::new(Vec2::new(-2.0, -2.0), Vec2::new(9.0, 3.0));
    let inside = Bounds2::new(Vec2::new(103.7, 101.8), Vec2::new(104.3, 102.2));
    let windows = [all, inside].iter().map(|b| select::select_window_in(&case.locked, &Space::Model, view, *b, false)).collect();
    let crossings = [all, inside].iter().map(|b| select::select_window_in(&case.locked, &Space::Model, view, *b, true)).collect();
    let fence = [Vec2::new(103.7, 102.0), Vec2::new(104.3, 102.0)];
    let fence_label = [Vec2::new(0.5, 0.5), Vec2::new(1.5, 0.5)];
    let fences = [&fence[..], &fence_label[..]].iter().map(|f| select::select_fence_in(&case.locked, &Space::Model, view, f)).collect();
    let polygon = [Vec2::new(103.7, 101.8), Vec2::new(104.3, 101.8), Vec2::new(104.3, 102.2), Vec2::new(103.7, 102.2)];
    let polygon_label = [Vec2::new(-1.0, -1.0), Vec2::new(6.0, -1.0), Vec2::new(6.0, 2.0), Vec2::new(-1.0, 2.0)];
    let polygons = [&polygon[..], &polygon_label[..]].iter().map(|p| select::select_polygon_in(&case.locked, &Space::Model, view, p, true)).collect();
    let model = case.locked.entity(case.outer).expect("the reference");
    let distances = [p_in, p_label].iter().map(|p| select::entity_distance_through(&case.locked, model, *p, 0.01, view)).collect();
    let snapped = if case.frozen.is_empty() && case.anno == cadcraft_engine::doc::AnnoView::Drawing {
        [Vec2::new(7.0, 0.5)]
            .iter()
            .map(|p| {
                cadcraft_engine::snap::osnap(&case.locked, &Space::Model, *p, 0.05, cadcraft_engine::snap::mode::END, None, false)
                    .map(|h| (h.point, h.mode, h.name))
            })
            .collect()
    } else {
        Vec::new()
    };
    let b = cadcraft_engine::doc::entity_bounds(&case.locked, model, 0);
    let bounds = (!b.is_empty()).then_some([b.min.x, b.min.y, b.max.x, b.max.y]);
    Answers { points, hover, windows, crossings, fences, polygons, distances, snapped, bounds }
}

#[test]
fn a_lock_the_view_does_not_paint_changes_no_route_and_never_adds_a_target() {
    for large in [false, true] {
        for state in [
            PictureState::Painted,
            PictureState::Hidden,
            PictureState::OffLayer,
            PictureState::FrozenViewport,
            PictureState::HiddenObject,
            PictureState::ClippedAway,
            PictureState::AnnotativeElsewhere,
        ] {
            let case = rule_case(state, large);
            let unlocked = answers(&case);
            let locked = locked_answers(&case);
            if case.frozen.is_empty() && case.anno == cadcraft_engine::doc::AnnoView::Drawing {
                assert_eq!(unlocked.snapped.first().and_then(|hit| hit.map(|h| h.0)), Some(Vec2::new(7.0, 0.5)));
                assert_eq!(unlocked.snapped, locked.snapped);
            }
            // Except where the view hides the whole reference, its label is drawn and selectable,
            // so the cases below compare real targets.
            if state != PictureState::AnnotativeElsewhere {
                assert_eq!(unlocked.points[2], Some(case.outer), "{state:?} (large={large}): the label's letters are a target");
                assert_eq!(locked.points[2], Some(case.outer), "{state:?} (large={large}): and stay one with the lock");
            }
            if state == PictureState::Painted {
                assert_eq!(unlocked.crossings[1], vec![case.outer], "the crossing box reaches the unlocked picture's interior");
                assert!(locked.crossings[1].is_empty(), "the lock removes that interior target");
                // A lock only takes targets away. The picture's painted edge is the one deliberate
                // target it adds, and no probe here sits on it.
                assert!(locked.points.iter().zip(&unlocked.points).all(|(l, u)| l.is_none() || l == u), "{state:?}");
                assert!(locked.hover.iter().zip(&unlocked.hover).all(|(l, u)| l.iter().all(|h| u.contains(h))), "{state:?}");
                assert!(locked.windows.iter().zip(&unlocked.windows).all(|(l, u)| l.iter().all(|h| u.contains(h))), "{state:?}");
                assert!(locked.crossings.iter().zip(&unlocked.crossings).all(|(l, u)| l.iter().all(|h| u.contains(h))), "{state:?}");
                assert!(locked.fences.iter().zip(&unlocked.fences).all(|(l, u)| l.iter().all(|h| u.contains(h))), "{state:?}");
                assert!(locked.polygons.iter().zip(&unlocked.polygons).all(|(l, u)| l.iter().all(|h| u.contains(h))), "{state:?}");
                assert_eq!(unlocked.points[1], Some(case.outer), "the gap lies inside the label's text box");
                assert_eq!(locked.points[1], Some(case.outer), "the lock preserves the label's text box");
                assert_eq!(unlocked.points[3], None, "empty space outside the label has no target");
                assert_eq!(locked.points[3], None, "the lock adds no target outside the label");
            } else {
                assert_eq!(locked, unlocked, "{state:?} (large={large}): a lock the view does not paint changes nothing");
            }
        }
    }
}

/// A loaded OLE picture is drawn in place of its proxy graphics, so a locked picture inside
/// those graphics is not a drawn leaf, edge control or withdrawn container box while the picture
/// is loaded; without the picture the proxy graphics are drawn and keep the lock.
#[test]
fn a_loaded_ole_picture_hides_locked_proxy_graphics_from_the_lock() {
    let tag = |code: i32, value: &str| RawTag { code, value: value.into() };
    let mut common = Common::default();
    common.set_image_position_locked(true);
    let proxy = Entity {
        handle: Handle(0xC00),
        common,
        kind: EntityKind::Image(Image {
            insert: Vec3::ZERO,
            u: Vec3::new(1.0, 0.0, 0.0),
            v: Vec3::new(0.0, 1.0, 0.0),
            size: Vec2::new(8.0, 4.0),
            ..Default::default()
        }),
    };
    let ole = Unknown {
        dxf_type: "OLE2FRAME".into(),
        tags: vec![tag(100, "AcDbOle2Frame"), tag(10, "0"), tag(20, "10"), tag(11, "20"), tag(21, "0"), tag(310, "0102")],
        graphics: vec![proxy],
    };
    let mut block = Block::new("OLE_PROXY");
    block.entities.push(Entity::new(Handle(0xC01), EntityKind::Unknown(ole.clone())));
    let mut d = Drawing::new_metric();
    d.blocks.insert(block.name.clone(), Arc::new(block));
    let top = d.add(&Space::Model, Common::default(), EntityKind::Insert(Insert { block: "OLE_PROXY".into(), ..Default::default() })).unwrap();
    let top_entity = d.entity(top).unwrap().clone();
    let scan = cadcraft_engine::image_lock::leaf_images_bounded(&d, &top_entity, 2, &[]);
    assert_eq!(scan.leaves.len(), 1, "no picture: the proxy graphics draw the locked picture");
    assert!(select::image_edge_target(&d, &Space::Model, &[], EDGE, 0.01, None).is_some());
    assert!(cadcraft_engine::image_lock::bounds_blocked(&d, &top_entity, &Bounds2::new(INSIDE, INSIDE), &[]));

    let key = cadcraft_engine::doc::ole_key(&ole.tags).expect("an OLE key");
    d.rasters.insert_ole(key, Arc::new(cadcraft_engine::doc::Raster::new(1, 1, vec![0; 4]).unwrap()));
    let scan = cadcraft_engine::image_lock::leaf_images_bounded(&d, d.entity(top).unwrap(), 2, &[]);
    assert!(scan.complete && scan.leaves.is_empty(), "the loaded picture replaces the proxy graphics");
    assert!(select::image_edge_target(&d, &Space::Model, &[], EDGE, 0.01, None).is_none());
    assert!(!cadcraft_engine::image_lock::bounds_blocked(&d, d.entity(top).unwrap(), &Bounds2::new(INSIDE, INSIDE), &[]));
}
