//! A lock changes only what a picture itself contributes. Scenes mixing locked pictures with
//! viewport-frozen fills, both MTEXT background kinds, attributes, WIPEOUT, hatch, nested blocks,
//! polygon and transformed XCLIPs, a dense clip and an extreme scale are probed with points,
//! windows, crossing boxes, fences and both polygons that stay clear of every picture's placed
//! rectangle. Every route must answer the same with the lock as without it, in model and paper
//! space, in small and indexed spaces, and through a viewport that freezes layers.

use std::sync::Arc;

use cadcraft_engine::doc::{
    Attrib, Block, ClipBoundary, Common, Drawing, Entity, EntityKind, HAlign, Handle, Hatch, HatchLoop, Image, Insert, Line, MText, MTextBackground,
    Raster, Solid, Space, Text, VAlign, Wipeout,
};
use cadcraft_engine::geom::{Bounds2, PolyVertex, Vec2, Vec3};
use cadcraft_engine::select;

const APERTURE: f64 = 0.05;
const FROZEN: &str = "FROZEN_FILL";
const PICTURE: Handle = Handle(0x700);
const TINY_PICTURE: Handle = Handle(0x701);
const DENSE_PICTURE: Handle = Handle(0x702);

fn hooks() {
    cadcraft_engine::cmd::file::set_entity_codec(cadcraft_engine::cmd::file::EntityCodec {
        groups: cadcraft_io::entity_groups,
        entity: cadcraft_io::entity_from_groups,
    });
    cadcraft_engine::cmd::file::set_io(cadcraft_engine::cmd::file::IoHooks {
        read: |b, n| cadcraft_io::read(b, n).map_err(|e| e.to_string()),
        write: |d, n| cadcraft_io::write(d, n).map_err(|e| e.to_string()),
        plot: None,
    });
}

fn raster() -> Arc<Raster> {
    Arc::new(Raster::new(2, 2, vec![255; 16]).expect("a two by two white raster"))
}

fn entity(handle: u64, layer: &str, kind: EntityKind) -> Entity {
    Entity { handle: Handle(handle), common: Common { layer: layer.into(), ..Common::default() }, kind }
}

fn picture(handle: u64, insert: Vec3, basis: f64, size: Vec2, clip: Vec<Vec2>) -> Entity {
    Entity {
        handle: Handle(handle),
        common: Common::default(),
        kind: EntityKind::Image(Image {
            insert,
            u: Vec3::new(basis, 0.0, 0.0),
            v: Vec3::new(0.0, basis, 0.0),
            size,
            clip,
            clipping: true,
            path: "picture.png".into(),
            ..Image::default()
        }),
    }
}

fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Vec<PolyVertex> {
    [(x0, y0), (x1, y0), (x1, y1), (x0, y1)].into_iter().map(|(x, y)| PolyVertex::new(Vec2::new(x, y))).collect()
}

fn mtext(x: f64, y: f64, text: &str, background: MTextBackground) -> EntityKind {
    EntityKind::MText(MText {
        insert: Vec3::new(x, y, 0.0),
        height: 2.0,
        width: 0.0,
        attach: 1,
        rotation: 0.0,
        style: "Standard".into(),
        contents: text.into(),
        line_spacing: 1.0,
        line_spacing_exact: false,
        columns: None,
        background: Some(background),
    })
}

fn inner_block() -> Block {
    let mut b = Block::new("INNER");
    b.entities.push(entity(0x600, "0", EntityKind::Line(Line { a: Vec3::new(0.0, 0.0, 0.0), b: Vec3::new(10.0, 0.0, 0.0) })));
    b.entities.push(entity(
        0x601,
        "0",
        EntityKind::MText(MText {
            insert: Vec3::new(0.0, 1.5, 0.0),
            height: 1.0,
            width: 0.0,
            attach: 1,
            rotation: 0.0,
            style: "Standard".into(),
            contents: "INNER".into(),
            line_spacing: 1.0,
            line_spacing_exact: false,
            columns: None,
            background: None,
        }),
    ));
    b
}

/// The dense clip: a 4097-point ring of radius one around pixel centre (3.5, 1.5), which paints
/// a circle in the middle of the picture.
fn dense_clip() -> Vec<Vec2> {
    (0..4097u32)
        .map(|i| {
            let t = std::f64::consts::TAU * f64::from(i) / 4097.0;
            Vec2::new(3.5 + t.cos(), 1.5 + t.sin())
        })
        .collect()
}

/// The content: locked pictures, viewport-frozen fills (solid, hatch, WIPEOUT, both MTEXT
/// backgrounds), an attribute, nested blocks and polygon and transformed XCLIPs.
fn scene(paper: bool, indexed: bool) -> (Drawing, Space) {
    let mut d = Drawing::new_metric();
    d.header.set_i64("IMAGEFRAME", 0);
    d.header.set_i64("WIPEOUTFRAME", 0);
    d.header.set_i64("XCLIPFRAME", 0);
    d.ensure_layer(FROZEN);
    d.rasters.insert("picture.png", raster());
    d.blocks.insert("INNER".into(), Arc::new(inner_block()));
    // A picture whose own basis is far too small to be seen, shown by a hugely scaled reference.
    let mut tiny = Block::new("TINY");
    tiny.entities.push(picture(0x701, Vec3::new(20.0, 0.0, 0.0), 1e-13, Vec2::new(8.0, 4.0), dense_clip()));
    d.blocks.insert("TINY".into(), Arc::new(tiny));
    let mut dense = Block::new("DENSE");
    dense.entities.push(picture(0x702, Vec3::new(100.0, 0.0, 0.0), 1.0, Vec2::new(8.0, 4.0), dense_clip()));
    d.blocks.insert("DENSE".into(), Arc::new(dense));
    let mut pics = Block::new("PICTURES");
    pics.entities.push(picture(0x700, Vec3::ZERO, 1.0, Vec2::new(8.0, 10.0), Vec::new()));
    pics.entities.push(entity(
        0x500,
        "0",
        EntityKind::Insert(Insert { block: "TINY".into(), scale: Vec3::new(1e13, 1e13, 1.0), ..Insert::default() }),
    ));
    pics.entities.push(entity(
        0x501,
        "0",
        EntityKind::AttDef(Attrib {
            tag: "LABEL".into(),
            prompt: String::new(),
            text: Text {
                insert: Vec3::new(90.0, 4.0, 0.0),
                align_pt: None,
                height: 2.0,
                value: "LABEL".into(),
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
            props: cadcraft_engine::doc::AttribProps::default(),
            multiline: None,
            modes: cadcraft_engine::doc::AttribModes::default(),
        }),
    ));
    pics.entities.push(entity(
        0x502,
        FROZEN,
        EntityKind::Solid(Solid {
            corners: [Vec3::new(40.0, 2.0, 0.0), Vec3::new(50.0, 2.0, 0.0), Vec3::new(40.0, 8.0, 0.0), Vec3::new(50.0, 8.0, 0.0)],
        }),
    ));
    pics.entities.push(entity(
        0x503,
        FROZEN,
        EntityKind::Hatch(Hatch {
            pattern: "SOLID".into(),
            solid: true,
            loops: vec![HatchLoop { vertices: rect(40.0, 2.0, 50.0, 8.0), outer: true, boundary_flags: None, sources: Vec::new() }],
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
    pics.entities.push(entity(
        0x504,
        FROZEN,
        EntityKind::Wipeout(Wipeout { boundary: vec![Vec2::new(40.0, 2.0), Vec2::new(50.0, 2.0), Vec2::new(50.0, 8.0), Vec2::new(40.0, 8.0)] }),
    ));
    pics.entities.push(entity(0x505, FROZEN, mtext(40.5, 3.0, "MASK", MTextBackground { mask: 2, color: None, scale: 1.5 })));
    pics.entities.push(entity(
        0x506,
        FROZEN,
        mtext(40.5, 5.5, "TINT", MTextBackground { mask: 1, color: Some(cadcraft_engine::doc::color::Color::Index(3)), scale: 1.5 }),
    ));
    pics.entities.push(entity(
        0x507,
        "0",
        EntityKind::Insert(Insert { block: "INNER".into(), insert: Vec3::new(60.0, 0.0, 0.0), ..Insert::default() }),
    ));
    pics.entities.push(entity(
        0x508,
        "0",
        EntityKind::Insert(Insert {
            block: "INNER".into(),
            insert: Vec3::new(70.0, 0.0, 0.0),
            clip: Some(ClipBoundary::new(vec![Vec2::new(0.0, 0.0), Vec2::new(6.0, 0.0), Vec2::new(6.0, 2.0), Vec2::new(0.0, 2.0)])),
            ..Insert::default()
        }),
    ));
    pics.entities.push(entity(
        0x509,
        "0",
        EntityKind::Insert(Insert {
            block: "INNER".into(),
            insert: Vec3::new(80.0, 0.0, 0.0),
            rotation: 0.4,
            clip: Some(ClipBoundary::new(vec![Vec2::new(0.0, 0.0), Vec2::new(6.0, 2.0)])),
            ..Insert::default()
        }),
    ));
    pics.entities.push(entity(0x50A, "0", EntityKind::Insert(Insert { block: "DENSE".into(), ..Insert::default() })));
    d.blocks.insert("PICTURES".into(), Arc::new(pics));
    let space = if paper { Space::Paper(d.layouts.first().expect("a layout").name.clone()) } else { Space::Model };
    let attrib = Attrib {
        tag: "LABEL".into(),
        text: Text {
            insert: Vec3::new(90.0, 4.0, 0.0),
            align_pt: None,
            height: 2.0,
            value: "LABEL".into(),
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
        props: cadcraft_engine::doc::AttribProps::default(),
        multiline: None,
        modes: cadcraft_engine::doc::AttribModes::default(),
    };
    d.add(&space, Common::default(), EntityKind::Insert(Insert { block: "PICTURES".into(), attribs: vec![attrib], ..Insert::default() }))
        .expect("the reference");
    if indexed {
        for n in 0..300u64 {
            let x = 1000.0 + f64::from(n as u32);
            d.add(&space, Common::default(), EntityKind::Line(Line { a: Vec3::new(x, -50.0, 0.0), b: Vec3::new(x, 50.0, 0.0) })).expect("a far line");
        }
    }
    (d, space)
}

fn set_lock(d: &mut Drawing, block: &str, picture: Handle, locked: bool) {
    Arc::make_mut(d.blocks.get_mut(block).expect("the block")).entities.modify(picture, |e| e.common.set_image_position_locked(locked));
}

fn locked(d: &Drawing, locked: bool) -> Drawing {
    let mut n = d.clone();
    set_lock(&mut n, "PICTURES", PICTURE, locked);
    set_lock(&mut n, "TINY", TINY_PICTURE, locked);
    set_lock(&mut n, "DENSE", DENSE_PICTURE, locked);
    n
}

/// One probe and the selection shapes that ask about it.
struct Probe {
    name: &'static str,
    point: Vec2,
    window: Bounds2,
    fence: [Vec2; 2],
    polygon: Vec<Vec2>,
    /// Everything the probe can touch, for the clear-of-pictures check.
    bounds: Bounds2,
}

fn probe(name: &'static str, point: Vec2, window: Bounds2, fence: [Vec2; 2], polygon: Vec<Vec2>) -> Probe {
    let mut bounds = window;
    bounds = bounds.union(&Bounds2::from_points(fence));
    bounds = bounds.union(&Bounds2::from_points(polygon.iter().copied()));
    Probe { name, point, window, fence, polygon, bounds }
}

/// A probe centred on `point`: a small box, a short fence and a small polygon around it.
fn around(name: &'static str, point: Vec2, half: f64) -> Probe {
    let window = Bounds2::new(point - Vec2::new(half, half), point + Vec2::new(half, half));
    let fence = [point - Vec2::new(half * 2.0, 0.0), point + Vec2::new(half * 2.0, 0.0)];
    let polygon = vec![window.min, Vec2::new(window.max.x, window.min.y), window.max, Vec2::new(window.min.x, window.max.y), window.min];
    probe(name, point, window, fence, polygon)
}

fn probes() -> Vec<Probe> {
    let mut v = vec![
        around("fill centre", Vec2::new(45.0, 5.0), 1.0),
        around("masked text", Vec2::new(41.5, 3.5), 0.5),
        around("tinted text", Vec2::new(41.5, 6.0), 0.5),
        around("attribute", Vec2::new(90.0, 5.0), 0.5),
        around("nested line", Vec2::new(65.0, 0.0), 0.5),
        around("polygon clip", Vec2::new(70.5, 0.5), 0.5),
        around("transformed clip", Vec2::new(80.2, 0.0), 0.5),
    ];
    // A fence across the fills, and a crossing polygon over them.
    v.push(probe(
        "fills fence",
        Vec2::new(45.0, 5.0),
        Bounds2::new(Vec2::new(44.0, 4.0), Vec2::new(46.0, 6.0)),
        [Vec2::new(39.0, 5.0), Vec2::new(51.0, 5.0)],
        vec![Vec2::new(44.0, 4.0), Vec2::new(46.0, 4.0), Vec2::new(46.0, 6.0), Vec2::new(44.0, 6.0), Vec2::new(44.0, 4.0)],
    ));
    v.push(probe(
        "fills crossing polygon",
        Vec2::new(45.0, 5.0),
        Bounds2::new(Vec2::new(44.0, 4.0), Vec2::new(46.0, 6.0)),
        [Vec2::new(44.0, 5.0), Vec2::new(46.0, 5.0)],
        vec![Vec2::new(39.0, 1.0), Vec2::new(51.0, 1.0), Vec2::new(51.0, 9.0), Vec2::new(39.0, 9.0), Vec2::new(39.0, 1.0)],
    ));
    v
}

/// The placed rectangle of each picture, including the nested scale of TINY.
fn picture_rectangles(d: &Drawing, space: &Space) -> Vec<Bounds2> {
    let top = d.space(space).unwrap().iter().find(|e| matches!(&e.kind, EntityKind::Insert(i) if i.block == "PICTURES")).unwrap();
    let list = cadcraft_render::build_entities(d, std::iter::once(top.as_ref()), &Default::default());
    let bounds: Vec<_> = list
        .prims
        .iter()
        .filter_map(|p| match p.kind {
            cadcraft_render::Kind::Image { index } => list.images.get(index as usize),
            _ => None,
        })
        .map(|image| Bounds2::from_points(image.corners()))
        .collect();
    assert_eq!(bounds.len(), 3, "the reference draws all three pictures");
    assert!(bounds.iter().any(|b| b.min.x > 1e14 && b.width() > 1.0), "the nested scale places the tiny picture far from the other two");
    bounds
}

fn sorted(mut hs: Vec<Handle>) -> Vec<Handle> {
    hs.sort();
    hs
}

/// Every selection answer for one probe, all sorted, in a fixed route order.
fn answers(d: &Drawing, space: &Space, frozen: &[String], p: &Probe) -> Vec<Vec<Handle>> {
    vec![
        sorted(select::pick_in(d, space, frozen, p.point, APERTURE).into_iter().collect()),
        sorted(select::pick_all_in(d, space, frozen, p.point, APERTURE)),
        sorted(select::select_window_in(d, space, frozen, p.window, true)),
        sorted(select::select_window_in(d, space, frozen, p.window, false)),
        sorted(select::select_fence_in(d, space, frozen, &p.fence)),
        sorted(select::select_polygon_in(d, space, frozen, &p.polygon, true)),
        sorted(select::select_polygon_in(d, space, frozen, &p.polygon, false)),
    ]
}

fn check(paper: bool, indexed: bool, frozen: &[String]) -> usize {
    let (base, space) = scene(paper, indexed);
    // Save and read back: the rotated two-point XCLIP then comes through the reader's non-identity
    // boundary transform, as a file stores it.
    let bytes = cadcraft_io::write(&locked(&base, true), "scene.dxf").expect("the scene writes");
    let mut d = cadcraft_io::read(&bytes, "scene.dxf").expect("the scene reads");
    d.rasters.insert("picture.png", raster());
    let rotated = d
        .block("PICTURES")
        .expect("the block")
        .entities
        .get(Handle(0x509))
        .and_then(|e| match &e.kind {
            EntityKind::Insert(i) => i.clip.clone(),
            _ => None,
        })
        .expect("the rotated reference keeps its clip");
    // Stored in the filter's boundary frame, mapped back to the block's own coordinates: the
    // reader's non-identity boundary transform is what turns the stored corners into these.
    assert_eq!(rotated.points.len(), 2, "the transformed clip stays a rectangle");
    assert!(
        rotated.points.first().is_some_and(|p| p.near(Vec2::ZERO, 1e-9)) && rotated.points.get(1).is_some_and(|p| p.near(Vec2::new(6.0, 2.0), 1e-9)),
        "the reader maps the boundary through its transform: {:?}",
        rotated.points
    );
    for (block, h) in [("PICTURES", PICTURE), ("TINY", TINY_PICTURE), ("DENSE", DENSE_PICTURE)] {
        assert!(d.block(block).expect("the block").entities.get(h).expect("the picture").common.image_position_locked(), "the file keeps the lock");
    }
    let unlocked = locked(&d, false);
    let rects = picture_rectangles(&d, &space);
    let mut reached = 0;
    for p in probes() {
        for r in &rects {
            assert!(!r.expand(APERTURE).intersects(&p.bounds), "probe `{}` stays clear of the picture at {r:?}", p.name);
        }
        let with = answers(&d, &space, frozen, &p);
        let without = answers(&unlocked, &space, frozen, &p);
        reached += without.iter().filter(|hs| !hs.is_empty()).count();
        assert_eq!(with, without, "paper={paper} indexed={indexed} frozen={} probe `{}`", !frozen.is_empty(), p.name);
    }
    reached
}

#[test]
fn locked_and_unlocked_selection_answers_agree() {
    hooks();
    let mut reached = 0;
    for paper in [false, true] {
        for indexed in [false, true] {
            reached += check(paper, indexed, &[]);
            reached += check(paper, indexed, &[FROZEN.to_string()]);
        }
    }
    // A positive control: the fixture draws, and the routes reach it. The comparison above is
    // only meaningful when the drawing answers something.
    assert!(reached >= 100, "the probes reach the scene: {reached} non-empty route answers");
}
