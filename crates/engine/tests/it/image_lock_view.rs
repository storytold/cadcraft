//! A locked picture takes targets away; it never adds one the view does not draw. A block
//! reference that shows a locked picture is therefore selected through exactly the inputs the
//! layout viewport gives every other selection: a fill on a layer frozen in that viewport is not
//! drawn there, and a probe that only reaches such a fill reaches nothing, whether a picture in
//! the same block is locked or not.

use std::sync::Arc;

use cadcraft_engine::doc::{
    Block, Common, Drawing, Entity, EntityKind, Handle, Hatch, HatchLoop, Image, Insert, Line, MText, MTextBackground, Raster, Solid, Space, Wipeout,
};
use cadcraft_engine::geom::{Bounds2, PolyVertex, Vec2, Vec3};
use cadcraft_engine::select;

const FROZEN: &str = "FROZEN_FILL";

/// The picture a block holds: eight by ten units at the origin.
fn picture() -> Image {
    Image {
        insert: Vec3::ZERO,
        u: Vec3::new(1.0, 0.0, 0.0),
        v: Vec3::new(0.0, 1.0, 0.0),
        size: Vec2::new(8.0, 10.0),
        path: "picture.png".into(),
        ..Image::default()
    }
}

fn entity(handle: u64, layer: &str, kind: EntityKind) -> Entity {
    Entity { handle: Handle(handle), common: Common { layer: layer.into(), ..Common::default() }, kind }
}

fn rect_loop(x0: f64, y0: f64, x1: f64, y1: f64) -> Vec<PolyVertex> {
    [(x0, y0), (x1, y0), (x1, y1), (x0, y1)].into_iter().map(|(x, y)| PolyVertex::new(Vec2::new(x, y))).collect()
}

/// The block's content: the picture, four filled objects on the frozen layer, and a line the
/// viewport keeps drawing.
fn block() -> Block {
    let mut b = Block::new("PICTURE");
    b.entities.push(entity(0xF001, "0", EntityKind::Image(picture())));
    b.entities.push(entity(
        0xF002,
        FROZEN,
        EntityKind::Solid(Solid {
            corners: [Vec3::new(20.0, 2.0, 0.0), Vec3::new(30.0, 2.0, 0.0), Vec3::new(20.0, 8.0, 0.0), Vec3::new(30.0, 8.0, 0.0)],
        }),
    ));
    b.entities.push(entity(
        0xF003,
        FROZEN,
        EntityKind::Hatch(Hatch {
            pattern: "SOLID".into(),
            solid: true,
            loops: vec![HatchLoop { vertices: rect_loop(20.0, 2.0, 30.0, 8.0), outer: true, boundary_flags: None, sources: Vec::new() }],
            scale: 1.0,
            angle: 0.0,
            associative: false,
            style: 0,
            elevation: 0.0,
            gradient: None,
            origin: Vec2::ZERO,
            background: None,
            pixel_size: None,
            pattern_lines: Vec::new(),
        }),
    ));
    b.entities.push(entity(
        0xF004,
        FROZEN,
        EntityKind::Wipeout(Wipeout { boundary: vec![Vec2::new(20.0, 2.0), Vec2::new(30.0, 2.0), Vec2::new(30.0, 8.0), Vec2::new(20.0, 8.0)] }),
    ));
    b.entities.push(entity(
        0xF005,
        FROZEN,
        EntityKind::MText(MText {
            insert: Vec3::new(21.0, 3.0, 0.0),
            height: 2.0,
            width: 0.0,
            attach: 1,
            rotation: 0.0,
            style: "Standard".into(),
            contents: "MASKED".into(),
            line_spacing: 1.0,
            line_spacing_exact: false,
            columns: None,
            background: Some(MTextBackground { mask: 2, color: None, scale: 1.5 }),
        }),
    ));
    b.entities.push(entity(0xF006, "0", EntityKind::Line(Line { a: Vec3::new(30.0, 0.0, 0.0), b: Vec3::new(30.0, 10.0, 0.0) })));
    b
}

/// The block reference in model or paper space, with enough far objects to take the indexed
/// selection path.
fn scene(indexed: bool, paper: bool) -> (Drawing, Handle, Space) {
    let mut d = Drawing::new_metric();
    d.header.set_i64("IMAGEFRAME", 0);
    d.header.set_i64("XCLIPFRAME", 0);
    d.ensure_layer(FROZEN);
    d.rasters.insert("picture.png", Arc::new(Raster::new(2, 2, vec![255; 16]).expect("a two by two white raster")));
    d.blocks.insert("PICTURE".into(), Arc::new(block()));
    let space = if paper { Space::Paper(d.layouts.first().expect("a layout").name.clone()) } else { Space::Model };
    let top = d.add(&space, Common::default(), EntityKind::Insert(Insert { block: "PICTURE".into(), ..Insert::default() })).expect("the reference");
    if indexed {
        for n in 0..300u64 {
            let x = 1000.0 + n as f64;
            d.add(&space, Common::default(), EntityKind::Line(Line { a: Vec3::new(x, 0.0, 0.0), b: Vec3::new(x, 1.0, 0.0) })).expect("a far line");
        }
    }
    (d, top, space)
}

/// The same drawing with the picture locked in its definition.
fn locked(d: &Drawing) -> Drawing {
    let mut n = d.clone();
    Arc::make_mut(n.blocks.get_mut("PICTURE").expect("the block")).entities.modify(Handle(0xF001), |e| e.common.set_image_position_locked(true));
    n
}

fn sorted(mut hs: Vec<Handle>) -> Vec<Handle> {
    hs.sort();
    hs
}

/// Every selection answer one probe set gives, in a fixed order.
#[derive(Debug, PartialEq)]
struct Answers {
    pick: Option<Handle>,
    pick_all: Vec<Handle>,
    crossing: Vec<Handle>,
    window: Vec<Handle>,
    fence: Vec<Handle>,
    crossing_polygon: Vec<Handle>,
    window_polygon: Vec<Handle>,
    enclosed_window: Vec<Handle>,
    enclosed_polygon: Vec<Handle>,
}

/// The probe set: a pick inside the frozen fill, a crossing box wholly inside it, a fence
/// through it, crossing and window polygons over it, and windows that enclose the whole
/// reference.
fn answers(d: &Drawing, space: &Space, frozen: &[String]) -> Answers {
    let inside = Vec2::new(25.0, 5.0);
    let box_inside = Bounds2::new(Vec2::new(24.0, 4.0), Vec2::new(26.0, 6.0));
    let whole = Bounds2::new(Vec2::new(-5.0, -5.0), Vec2::new(40.0, 15.0));
    let fence = [Vec2::new(21.0, 1.0), Vec2::new(21.0, 9.0)];
    let crossing_polygon = [Vec2::new(20.5, 1.0), Vec2::new(29.5, 1.0), Vec2::new(29.5, 9.0), Vec2::new(20.5, 9.0), Vec2::new(20.5, 1.0)];
    let whole_polygon = [Vec2::new(-5.0, -5.0), Vec2::new(40.0, -5.0), Vec2::new(40.0, 15.0), Vec2::new(-5.0, 15.0), Vec2::new(-5.0, -5.0)];
    Answers {
        pick: select::pick_in(d, space, frozen, inside, 0.05),
        pick_all: sorted(select::pick_all_in(d, space, frozen, inside, 0.05)),
        crossing: sorted(select::select_window_in(d, space, frozen, box_inside, true)),
        window: sorted(select::select_window_in(d, space, frozen, box_inside, false)),
        fence: sorted(select::select_fence_in(d, space, frozen, &fence)),
        crossing_polygon: sorted(select::select_polygon_in(d, space, frozen, &crossing_polygon, true)),
        window_polygon: sorted(select::select_polygon_in(d, space, frozen, &crossing_polygon, false)),
        enclosed_window: sorted(select::select_window_in(d, space, frozen, whole, false)),
        enclosed_polygon: sorted(select::select_polygon_in(d, space, frozen, &whole_polygon, false)),
    }
}

fn check(indexed: bool, paper: bool) {
    let (d, top, space) = scene(indexed, paper);
    let n = locked(&d);
    let frozen = [FROZEN.to_string()];

    // A positive control: without the viewport freeze the fills are targets, and the lock does
    // not take the fill away from the reference.
    let no_freeze = answers(&d, &space, &[]);
    assert_eq!(no_freeze.crossing, vec![top], "the fill is a crossing target when the view draws it");
    assert_eq!(answers(&n, &space, &[]), no_freeze, "the lock keeps the fill target the view draws");

    let shown = answers(&d, &space, &frozen);
    let with_lock = answers(&n, &space, &frozen);
    assert_eq!(shown.crossing, Vec::<Handle>::new(), "the viewport draws no fill inside the crossing box");
    assert_eq!(shown.pick, None, "the frozen fill is no pick target");
    assert_eq!(shown.fence, Vec::<Handle>::new(), "the viewport draws no fill the fence meets");
    assert_eq!(shown.crossing_polygon, Vec::<Handle>::new(), "the viewport draws no fill the crossing polygon reaches");
    assert_eq!(shown.enclosed_window, vec![top], "a window around everything the viewport draws selects the reference");
    assert_eq!(with_lock, shown, "indexed={indexed} paper={paper}: a locked picture adds no target the viewport does not draw");
}

#[test]
fn a_frozen_fill_is_no_target_through_a_locked_picture() {
    check(false, false);
}

#[test]
fn a_frozen_fill_is_no_target_through_a_locked_picture_in_an_indexed_space() {
    check(true, false);
}

#[test]
fn a_frozen_fill_is_no_target_through_a_locked_picture_in_paper_space() {
    check(false, true);
}

#[test]
fn a_frozen_fill_is_no_target_through_a_locked_picture_in_indexed_paper_space() {
    check(true, true);
}
