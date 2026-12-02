//! Stored reference paths can contain cancelled rings and retraced spurs. Only the painted
//! boundary supplies image controls; the ordinary selector keeps its existing answers.

use std::sync::Arc;

use cadcraft_engine::doc::{Block, ClipBoundary, Common, Drawing, Entity, EntityKind, Handle, Image, Insert, Line, Raster, Space};
use cadcraft_engine::geom::{Bounds2, Vec2, Vec3};
use cadcraft_engine::{Session, image_lock, select};
use serde_json::json;

const IMAGE: Handle = Handle(0x700);

fn cancelled() -> Vec<Vec2> {
    [(1., 1.), (7., 1.), (1., 3.), (1., 1.), (7., 1.), (1., 3.)].map(|(x, y)| Vec2::new(x, y)).to_vec()
}

fn spur() -> Vec<Vec2> {
    [(1., 1.), (3., 1.), (1., 3.), (1., 1.), (7., 3.), (4., 2.), (1., 1.)].map(|(x, y)| Vec2::new(x, y)).to_vec()
}

fn drawing(points: Vec<Vec2>, inverted: bool, paper: bool, indexed: bool) -> (Drawing, Space, Handle) {
    let mut d = Drawing::new_metric();
    d.header.set_i64("IMAGEFRAME", 0);
    d.header.set_i64("XCLIPFRAME", 0);
    d.rasters.insert("picture.png", Arc::new(Raster::new(2, 2, vec![255; 16]).expect("original white pixels")));
    let mut picture = Block::new("PICTURE");
    picture.entities.push(Entity {
        handle: IMAGE,
        common: Common::default(),
        kind: EntityKind::Image(Image {
            path: "picture.png".into(),
            u: Vec3::new(1., 0., 0.),
            v: Vec3::new(0., 1., 0.),
            size: Vec2::new(8., 4.),
            ..Image::default()
        }),
    });
    d.blocks.insert(picture.name.clone(), Arc::new(picture));
    let space = if paper { Space::Paper(d.layouts.first().expect("a layout").name.clone()) } else { Space::Model };
    let top = d
        .add(
            &space,
            Common::default(),
            EntityKind::Insert(Insert { block: "PICTURE".into(), clip: Some(ClipBoundary { enabled: true, inverted, points }), ..Insert::default() }),
        )
        .expect("the containing reference");
    if indexed {
        for n in 0..300u32 {
            let x = 1000. + f64::from(n);
            d.add(&space, Common::default(), EntityKind::Line(Line { a: Vec3::new(x, 0., 0.), b: Vec3::new(x, 1., 0.) })).expect("a distant line");
        }
    }
    (d, space, top)
}

fn lock(d: &Drawing) -> Drawing {
    let mut d = d.clone();
    Arc::make_mut(d.blocks.get_mut("PICTURE").expect("the definition")).entities.modify(IMAGE, |e| e.common.set_image_position_locked(true));
    d
}

fn saved(d: Drawing, round_trip: bool) -> Drawing {
    if !round_trip {
        return d;
    }
    let bytes = cadcraft_io::write(&d, "ancestor.dxf").expect("DXF writes");
    let mut read = cadcraft_io::read(&bytes, "ancestor.dxf").expect("DXF reads");
    read.rasters = d.rasters;
    read.header.set_i64("IMAGEFRAME", 0);
    read.header.set_i64("XCLIPFRAME", 0);
    read
}

fn list(d: &Drawing, top: Handle) -> cadcraft_render::DisplayList {
    cadcraft_render::build_entities(d, std::iter::once(d.entity(top).expect("the reference").as_ref()), &Default::default())
}

fn pixel(d: &Drawing, top: Handle, at: Vec2) -> u8 {
    let view = cadcraft_render::raster::View { center: at, scale: 128., width: 8, height: 8 };
    cadcraft_render::raster::render(&list(d, top), &view, &Default::default()).expect("CPU render").pixel(4, 4).expect("the sample").red()
}

fn answers(d: &Drawing, space: &Space, at: Vec2) -> Vec<Vec<Handle>> {
    let bounds = Bounds2::new(at - Vec2::new(0.05, 0.05), at + Vec2::new(0.05, 0.05));
    let polygon = bounds.corners();
    vec![
        select::pick(d, space, at, 0.01).into_iter().collect(),
        select::pick_all(d, space, at, 0.01),
        select::select_window(d, space, bounds, true),
        select::select_window(d, space, bounds, false),
        select::select_fence(d, space, &[at - Vec2::new(0., 0.1), at + Vec2::new(0., 0.1)]),
        select::select_polygon(d, space, &polygon, true),
        select::select_polygon(d, space, &polygon, false),
    ]
}

#[test]
fn a_cancelled_reference_mask_changes_no_ordinary_answer_or_edge_control() {
    for paper in [false, true] {
        for indexed in [false, true] {
            for round_trip in [false, true] {
                let (d, space, top) = drawing(cancelled(), false, paper, indexed);
                let locked = saved(lock(&d), round_trip);
                let unlocked = saved(d, round_trip);
                let view = cadcraft_render::raster::View { center: Vec2::new(4., 2.), scale: 8., width: 64, height: 32 };
                let actual = cadcraft_render::raster::render(&list(&locked, top), &view, &Default::default()).expect("CPU render");
                let background = cadcraft_render::raster::render(&Default::default(), &view, &Default::default()).expect("background");
                for y in 0..32 {
                    for x in 0..64 {
                        assert_eq!(actual.pixel(x, y), background.pixel(x, y), "the full cancelled mask is empty");
                    }
                }
                let at = Vec2::new(4., 1.);
                let ordinary = answers(&unlocked, &space, at);
                assert!(ordinary.iter().all(Vec::is_empty), "the ordinary routes reject the cancelled mask");
                assert_eq!(answers(&locked, &space, at), ordinary, "paper={paper} indexed={indexed} saved={round_trip}");
                assert_eq!(select::image_edge_target(&locked, &space, &[], at, 0.01, None), None);
                let (hits, complete) = image_lock::leaf_hit_scan(&locked, locked.entity(top).expect("the reference"), &[]);
                assert!(hits.is_empty() && complete, "the empty mask is proved, not a refused query");
            }
        }
    }
}

#[test]
fn a_retraced_reference_spur_keeps_ordinary_picks_but_has_no_image_control() {
    for paper in [false, true] {
        for indexed in [false, true] {
            for round_trip in [false, true] {
                let (d, space, top) = drawing(spur(), false, paper, indexed);
                let locked = saved(lock(&d), round_trip);
                let unlocked = saved(d, round_trip);
                let at = Vec2::new(5.5, 2.5);
                let background = pixel(&locked, top, Vec2::new(7., 0.5));
                assert_eq!(pixel(&locked, top, at), background, "the spur paints nothing");
                assert!(pixel(&locked, top, Vec2::new(1.5, 1.5)) > background, "the triangle paints");
                assert_eq!(select::pick(&unlocked, &space, at, 0.01), Some(top), "the ordinary spur limitation stays visible");
                assert_eq!(select::pick(&locked, &space, at, 0.01), Some(top));
                assert_eq!(select::image_edge_target(&locked, &space, &[], at, 0.01, None), None);
                assert_eq!(select::image_edge_target(&locked, &space, &[], Vec2::new(2., 1.), 0.01, None).map(|t| t.leaf), Some(IMAGE));
                assert_eq!(select::pick(&locked, &space, Vec2::new(1.5, 1.5), 0.01), None, "the real painted interior stays closed");
            }
        }
    }
}

#[test]
fn nested_transformed_reference_masks_keep_only_the_painted_edges() {
    for points in [cancelled(), spur()] {
        let empty = points == cancelled();
        let (mut d, space, top) = drawing(points, false, false, false);
        let inner = Insert {
            insert: Vec3::new(10., 1., 0.),
            scale: Vec3::new(-1., 2., 1.),
            ..match &d.entity(top).expect("the reference").kind {
                EntityKind::Insert(i) => i.clone(),
                _ => panic!("a reference"),
            }
        };
        let outer = Insert { block: "OUTER".into(), insert: Vec3::new(20., -8., 0.), scale: Vec3::new(2., 0.5, 1.), ..Insert::default() };
        let xf = outer.transform(Vec2::ZERO).then_before(inner.transform(Vec2::ZERO));
        let mut block = Block::new("OUTER");
        block.entities.push(Entity { handle: Handle(0x800), common: Common::default(), kind: EntityKind::Insert(inner) });
        d.blocks.insert(block.name.clone(), Arc::new(block));
        d.modify_entity(top, |e| e.kind = EntityKind::Insert(outer)).expect("replace the containing reference");
        let locked = lock(&d);
        let at = xf.apply(if empty { Vec2::new(4., 1.) } else { Vec2::new(5.5, 2.5) });
        if empty {
            assert_eq!(answers(&locked, &space, at), answers(&d, &space, at));
        } else {
            assert_eq!(select::pick(&locked, &space, at, 0.01), select::pick(&d, &space, at, 0.01));
        }
        assert_eq!(select::image_edge_target(&locked, &space, &[], at, 0.01, None), None);
        let (hits, complete) = image_lock::leaf_hit_scan(&locked, locked.entity(top).expect("the reference"), &[]);
        assert!(complete);
        assert_eq!(hits.is_empty(), empty);
        if !empty {
            let edge = xf.apply(Vec2::new(2., 1.));
            assert_eq!(select::image_edge_target(&locked, &space, &[], edge, 0.01, None).map(|t| t.leaf), Some(IMAGE));
            assert!(pixel(&locked, top, xf.apply(Vec2::new(1.5, 1.5))) > pixel(&locked, top, at));
        }
    }
}

#[test]
fn an_inverted_reference_mask_leaves_the_rendered_picture_whole() {
    for points in [cancelled(), spur()] {
        let (d, space, top) = drawing(points, true, false, false);
        let locked = lock(&d);
        let at = Vec2::new(6., 0.5);
        assert!(pixel(&locked, top, at) > pixel(&locked, top, Vec2::new(10., 10.)), "the renderer ignores inverted image masks");
        assert_eq!(select::pick(&locked, &space, at, 0.01), select::pick(&d, &space, at, 0.01), "the ordinary interior answer is retained");
        assert_eq!(select::pick(&locked, &space, at, 0.01), None);
        assert_eq!(select::image_edge_target(&locked, &space, &[], at, 0.01, None), None);
        assert_eq!(select::image_edge_target(&locked, &space, &[], Vec2::new(0., 2.), 0.01, None).map(|t| t.leaf), Some(IMAGE));
    }
}

#[test]
fn disconnected_reference_masks_report_incomplete_and_keep_command_unlocking() {
    let points = [(1., 1.), (3., 1.), (1., 3.), (1., 1.), (5., 1.), (7., 1.), (5., 3.), (5., 1.), (1., 1.)].map(|(x, y)| Vec2::new(x, y)).to_vec();
    let (d, space, top) = drawing(points, false, false, false);
    let locked = lock(&d);
    let (hits, complete) = image_lock::leaf_hit_scan(&locked, locked.entity(top).expect("the reference"), &[]);
    assert!(hits.is_empty() && !complete, "separate painted components are unresolved within the existing boundary contract");
    assert_eq!(select::image_edge_target(&locked, &space, &[], Vec2::new(2., 1.), 0.01, None), None);
    assert!(pixel(&locked, top, Vec2::new(1.5, 1.5)) > pixel(&locked, top, Vec2::new(4., 2.)));
    let mut s = Session::new();
    *s.doc_mut().expect("a drawing") = locked;
    s.execute("imagepositionlock", &json!({"handle": IMAGE.hex(), "block": "PICTURE", "locked": false})).expect("unlock by definition handle");
    assert!(!image_lock::is_locked(s.doc().expect("a drawing").block("PICTURE").expect("the definition").entities.get(IMAGE).expect("the image")));
}
