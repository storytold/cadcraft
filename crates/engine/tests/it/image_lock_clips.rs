//! A picture's own clip is measured where the view paints it: after every containing block
//! transform, in the coordinates the renderer's mask and ordinary selection use. A clip that
//! repeats its path must be read by its painted parity, not by a sample that happens to land on
//! one vertex; a clip denser than the lock's work limit keeps its interior closed and says the
//! scan is incomplete.

use std::sync::Arc;

use cadcraft_engine::Session;
use cadcraft_engine::doc::{Block, Common, Drawing, Entity, EntityKind, Handle, Image, Insert, Line, Raster, Space};
use cadcraft_engine::geom::{Vec2, Vec3};
use cadcraft_engine::select;
use serde_json::json;

const LEAF: Handle = Handle(0x700);

fn image(basis: f64) -> Image {
    Image {
        insert: Vec3::ZERO,
        u: Vec3::new(basis, 0.0, 0.0),
        v: Vec3::new(0.0, basis, 0.0),
        size: Vec2::new(8.0, 4.0),
        path: "picture.png".into(),
        ..Image::default()
    }
}

/// A two-point clip on pixel centres: the rectangle from (2.5, 0.5) to (4.5, 2.5), which paints
/// the middle of the picture once the block reference scales it back to eight by four units.
fn middle_clip() -> Vec<Vec2> {
    vec![Vec2::new(2.5, 0.5), Vec2::new(4.5, 2.5)]
}

fn reference(block: &str) -> EntityKind {
    EntityKind::Insert(Insert { block: block.into(), ..Insert::default() })
}

/// The block that holds the picture.
fn picture_block(basis: f64) -> Block {
    let mut b = Block::new("PICTURE");
    b.entities.push(Entity {
        handle: LEAF,
        common: Common::default(),
        kind: EntityKind::Image(Image { clipping: true, clip: middle_clip(), ..image(basis) }),
    });
    b
}

/// The picture in a reference scaled by `1 / basis` (so it always displays eight by four units),
/// with the given screen scale, rotation, mirroring and nesting, in model or paper space.
fn scene(basis: f64, scale: (f64, f64), rotation: f64, nested: bool, paper: bool, indexed: bool) -> (Drawing, Handle, Space) {
    let mut d = Drawing::new_metric();
    d.header.set_i64("IMAGEFRAME", 0);
    d.rasters.insert("picture.png", Arc::new(Raster::new(2, 2, vec![255; 16]).expect("a two by two white raster")));
    let inner = if nested { 1e5 } else { 1.0 };
    d.blocks.insert("PICTURE".into(), Arc::new(picture_block(basis)));
    let top_block = if nested {
        let mut outer = Block::new("OUTER");
        outer.entities.push(Entity {
            handle: Handle(0x720),
            common: Common::default(),
            kind: EntityKind::Insert(Insert { block: "PICTURE".into(), scale: Vec3::new(inner, inner, 1.0), ..Insert::default() }),
        });
        d.blocks.insert("OUTER".into(), Arc::new(outer));
        "OUTER"
    } else {
        "PICTURE"
    };
    let space = if paper { Space::Paper(d.layouts.first().expect("a layout").name.clone()) } else { Space::Model };
    let insert = Insert {
        block: top_block.into(),
        scale: Vec3::new(scale.0 / (basis * inner), scale.1 / (basis * inner), 1.0),
        rotation,
        ..Insert::default()
    };
    let top = d.add(&space, Common::default(), EntityKind::Insert(insert)).expect("the reference");
    if indexed {
        for n in 0..300u64 {
            let x = 1000.0 + n as f64;
            d.add(&space, Common::default(), EntityKind::Line(Line { a: Vec3::new(x, -50.0, 0.0), b: Vec3::new(x, 50.0, 0.0) })).expect("a far line");
        }
    }
    (d, top, space)
}

fn locked(d: &Drawing) -> Drawing {
    let mut n = d.clone();
    Arc::make_mut(n.blocks.get_mut("PICTURE").expect("the block")).entities.modify(LEAF, |e| e.common.set_image_position_locked(true));
    n
}

/// The world clip outline the renderer builds for the picture, and its painted region.
fn painted(n: &Drawing, top: Handle) -> (Vec<Vec2>, cadcraft_render::clip::PolyClip) {
    let list =
        cadcraft_render::build_entities(n, std::iter::once(n.entity(top).expect("the reference").as_ref()), &cadcraft_render::Options::default());
    let img = list.images.first().expect("the view draws the picture");
    let clip = img.clips.first().expect("the view draws the picture's own clip").clone();
    let region = cadcraft_render::clip::PolyClip::new(&clip).expect("the displayed clip has area");
    (clip, region)
}

/// A point on the painted boundary: the middle of the longest side of the clip outline.
fn edge_point(poly: &[Vec2]) -> Vec2 {
    poly.iter()
        .enumerate()
        .filter_map(|(i, a)| {
            let b = poly.get((i + 1) % poly.len()).copied()?;
            Some((a.dist(b), (*a + b) * 0.5))
        })
        .max_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, p)| p)
        .expect("the outline has a side")
}

fn check_clip_case(label: &str, basis: f64, scale: (f64, f64), rotation: f64, nested: bool, paper: bool, indexed: bool) {
    let (u, top, space) = scene(basis, scale, rotation, nested, paper, indexed);
    let n = locked(&u);
    let (clip, region) = painted(&n, top);
    let centre = region.bounds().center();
    assert!(region.contains(centre), "{label}: the displayed clip paints its middle");
    // The CPU mask paints the same picture: the centre is painted, a view corner is not.
    let list =
        cadcraft_render::build_entities(&n, std::iter::once(n.entity(top).expect("the reference").as_ref()), &cadcraft_render::Options::default());
    let view = cadcraft_render::raster::View { center: centre, scale: 16.0, width: 256, height: 128 };
    let pixmap = cadcraft_render::raster::render(&list, &view, &cadcraft_render::raster::RasterOptions::default()).expect("the picture renders");
    let middle = pixmap.pixel(128, 64).expect("the centre pixel").red();
    let corner = pixmap.pixel(0, 0).expect("a corner pixel").red();
    eprintln!(
        "debug {label}: middle={middle} corner={corner} region={:?} img origin={:?} right={:?} down={:?}",
        region.bounds(),
        list.images[0].origin,
        list.images[0].right,
        list.images[0].down
    );
    assert!(middle > corner, "{label}: the mask paints the middle");
    // The unlocked picture is a real interior target; the locked one is not.
    assert_eq!(select::pick(&u, &space, centre, 0.01), Some(top), "{label}: the unlocked paint centre is a target");
    assert_eq!(select::pick(&n, &space, centre, 0.01), None, "{label}: the locked interior is closed");
    // The painted edge keeps its control.
    let edge = edge_point(&clip);
    let hit = select::image_edge_target(&n, &space, &[], edge, 0.01, None);
    assert_eq!(hit.map(|t| t.leaf), Some(LEAF), "{label}: the painted edge control works");
    // Nothing outside the paint becomes a target of the lock.
    let outside = centre + Vec2::new(0.0, 100.0);
    assert_eq!(select::pick(&n, &space, outside, 0.01), None, "{label}: no target far from the paint");
}

#[test]
fn a_tiny_clip_basis_in_a_hugely_scaled_block_still_locks_its_interior() {
    check_clip_case("tiny basis", 1e-13, (1.0, 1.0), 0.0, false, false, false);
}

#[test]
fn a_huge_clip_basis_in_a_tiny_block_still_locks_its_interior() {
    check_clip_case("huge basis", 1e13, (1.0, 1.0), 0.0, false, false, false);
}

#[test]
fn a_clip_under_a_non_uniform_scale_still_locks_its_interior() {
    check_clip_case("non-uniform", 1e-13, (2.0, 0.5), 0.0, false, false, false);
}

#[test]
fn a_mirrored_clip_still_locks_its_interior() {
    check_clip_case("mirrored", 1e-13, (-1.0, 1.0), 0.0, false, false, false);
}

#[test]
fn a_rotated_clip_still_locks_its_interior() {
    check_clip_case("rotated", 1e-13, (1.0, 1.0), 0.3, false, false, false);
}

#[test]
fn a_clip_two_block_levels_down_still_locks_its_interior() {
    check_clip_case("two levels", 1e-13, (1.0, 1.0), 0.4, true, false, false);
}

#[test]
fn a_clip_in_paper_space_still_locks_its_interior() {
    check_clip_case("paper", 1e-13, (1.0, 1.0), 0.0, false, true, false);
}

#[test]
fn a_clip_in_an_indexed_space_still_locks_its_interior() {
    check_clip_case("indexed", 1e-13, (1.0, 1.0), 0.0, false, false, true);
}

#[test]
fn an_ordinary_scale_clip_gives_the_same_answers() {
    check_clip_case("ordinary", 1.0, (1.0, 1.0), 0.0, false, false, false);
}

// A clip whose path repeats is painted by its parity: an odd number of copies paints the shape,
// an even number paints nothing, and a sample of every stride-th point says neither.

fn triangle_clip(repeats: usize) -> Vec<Vec2> {
    let triangle = [Vec2::new(1.5, 0.5), Vec2::new(5.5, 0.5), Vec2::new(3.5, 2.5)];
    (0..repeats).flat_map(|_| triangle).collect()
}

/// The picture with `clip`, in a block, locked or not.
fn clip_scene(clip: Vec<Vec2>, locked: bool) -> (Drawing, Handle, Space) {
    let mut d = Drawing::new_metric();
    d.header.set_i64("IMAGEFRAME", 0);
    d.rasters.insert("picture.png", Arc::new(Raster::new(2, 2, vec![255; 16]).expect("a two by two white raster")));
    let mut b = Block::new("PICTURE");
    let mut common = Common::default();
    common.set_image_position_locked(locked);
    b.entities.push(Entity { handle: LEAF, common, kind: EntityKind::Image(Image { clipping: true, clip, ..image(1.0) }) });
    d.blocks.insert("PICTURE".into(), Arc::new(b));
    let top = d.add(&Space::Model, Common::default(), reference("PICTURE")).expect("the reference");
    (d, top, Space::Model)
}

/// The painted picture's centre pixel and the background pixel of the same frame.
fn paints(d: &Drawing, top: Handle) -> (u8, u8) {
    let list =
        cadcraft_render::build_entities(d, std::iter::once(d.entity(top).expect("the reference").as_ref()), &cadcraft_render::Options::default());
    let view = cadcraft_render::raster::View { center: Vec2::new(4.0, 2.5), scale: 32.0, width: 192, height: 128 };
    let pm = cadcraft_render::raster::render(&list, &view, &cadcraft_render::raster::RasterOptions::default()).expect("the picture renders");
    (pm.pixel(96, 64).expect("the middle pixel").red(), pm.pixel(0, 64).expect("a background pixel").red())
}

#[test]
fn a_clip_that_repeats_its_path_odd_times_keeps_its_painted_edge() {
    for repeats in [1usize, 2731] {
        let (d, top, space) = clip_scene(triangle_clip(repeats), true);
        let (middle, outside) = paints(&d, top);
        assert!(middle > outside, "repeats={repeats}: the repeated triangle paints under the mask");
        let control = select::image_edge_target(&d, &space, &[], Vec2::new(4.0, 3.0), 0.01, None);
        assert_eq!(control.map(|t| t.leaf), Some(LEAF), "repeats={repeats}: the painted top edge keeps its control");
        assert_eq!(select::pick(&d, &space, Vec2::new(4.0, 2.0), 0.01), None, "repeats={repeats}: the painted interior is closed");
        assert_eq!(select::pick(&d, &space, Vec2::new(0.5, 3.5), 0.01), None, "repeats={repeats}: no target away from the paint");
    }
}

#[test]
fn a_clip_that_repeats_its_path_even_times_paints_nothing() {
    let clip = triangle_clip(2730);
    let (u, top, space) = clip_scene(clip.clone(), false);
    let (d, _, _) = clip_scene(clip, true);
    let (middle, outside) = paints(&d, top);
    assert_eq!(middle, outside, "an even number of copies paints nothing under the even-odd mask");
    let (hits, complete) = cadcraft_engine::image_lock::leaf_hit_scan(&d, d.entity(top).expect("the reference"), &[]);
    assert!(hits.is_empty() && complete, "nothing is painted, and the lock knows it");
    assert_eq!(select::image_edge_target(&d, &space, &[], Vec2::new(4.0, 3.0), 0.01, None), None, "there is no painted edge to control");
    // Nothing is painted, so the view draws no locked picture here and every route keeps the
    // answer the drawing gives without the lock.
    for p in [Vec2::new(4.0, 2.0), Vec2::new(4.0, 3.0), Vec2::new(0.5, 3.5)] {
        assert_eq!(select::pick(&d, &space, p, 0.01), select::pick(&u, &space, p, 0.01), "the lock changes nothing where nothing is painted");
    }
}

#[test]
fn a_clip_whose_repeated_connector_leaves_two_loops_says_incomplete() {
    // Two triangles joined by a connector walked out and back: the even-odd mask paints both
    // triangles, but the edges left after cancellation form two walks, not one outline the lock
    // can follow. It says the scan is incomplete and keeps the interior closed.
    let t1 = [Vec2::new(0.5, 0.5), Vec2::new(2.5, 0.5), Vec2::new(1.5, 2.0)];
    let t2 = [Vec2::new(4.5, 0.5), Vec2::new(6.5, 0.5), Vec2::new(5.5, 2.0)];
    let (x, y) = (Vec2::new(3.3, 1.0), Vec2::new(4.0, 1.0));
    let clip = vec![t1[0], t1[1], t1[2], t1[0], x, y, t2[0], t2[1], t2[2], y, x];
    let (u, top, space) = clip_scene(clip, false);
    let n = locked(&u);
    let (hits, complete) = cadcraft_engine::image_lock::leaf_hit_scan(&n, n.entity(top).expect("the reference"), &[]);
    assert!(hits.is_empty() && !complete, "several painted pieces are not one outline the lock follows");
    // Ordinary point picking reaches the unlocked picture on its painted outline, so the fixture
    // paints; the locked interior stays closed.
    let (clip_world, _) = painted(&u, top);
    let edge = edge_point(&clip_world);
    assert_eq!(select::pick(&u, &space, edge, 0.01), Some(top), "the unlocked painted outline is a target");
    assert_eq!(select::pick(&n, &space, Vec2::new(1.5, 2.5), 0.01), None, "the locked interior stays closed");
    assert_eq!(select::image_edge_target(&n, &space, &[], Vec2::new(2.5, 2.0), 0.01, None), None, "no edge control is claimed");
}

#[test]
fn a_dense_circular_clip_keeps_its_painted_edge_and_adds_nothing_outside() {
    let points: Vec<Vec2> = (0..4097u32)
        .map(|i| {
            let t = std::f64::consts::TAU * f64::from(i) / 4097.0;
            Vec2::new(3.5 + t.cos(), 1.5 + t.sin())
        })
        .collect();
    let (u, top, space) = clip_scene(points, false);
    let n = locked(&u);
    let (targets, complete) = cadcraft_engine::image_lock::leaf_hit_scan(&n, n.entity(top).expect("the reference"), &[]);
    assert!(complete && !targets.is_empty(), "the dense circle keeps a painted boundary");
    assert_eq!(select::pick(&u, &space, Vec2::new(4.0, 2.0), 0.01), Some(top), "the unlocked circle is a target");
    assert_eq!(select::pick(&n, &space, Vec2::new(4.0, 2.0), 0.01), None, "the locked circle interior is closed");
    assert_eq!(select::pick(&u, &space, Vec2::new(0.0, 2.0), 0.01), None, "the point is outside the paint");
    assert_eq!(select::pick(&n, &space, Vec2::new(0.0, 2.0), 0.01), None, "the lock adds no target outside the painted edge");
    assert_eq!(select::image_edge_target(&n, &space, &[], Vec2::new(5.0, 2.0), 0.01, None).map(|t| t.leaf), Some(LEAF));
}

#[test]
fn a_clip_beyond_the_work_limit_keeps_the_interior_closed_and_says_incomplete() {
    // 200,001 stored points: above the lock's limit to follow the outline.
    let clip = triangle_clip(66_667);
    assert_eq!(clip.len(), 200_001);
    let (d, top, space) = clip_scene(clip, true);
    let (hits, complete) = cadcraft_engine::image_lock::leaf_hit_scan(&d, d.entity(top).expect("the reference"), &[]);
    assert!(!complete, "the lock cannot follow this outline within its work limit");
    assert!(hits.is_empty(), "it invents no boundary it could not read");
    assert_eq!(select::pick(&d, &space, Vec2::new(4.0, 2.0), 0.01), None, "the interior stays closed");
    assert_eq!(select::image_edge_target(&d, &space, &[], Vec2::new(4.0, 3.0), 0.01, None), None, "no edge control is claimed");
    // The picture can still be unlocked by naming it: the command reaches the image by block.
    let mut s = Session::new();
    *s.doc_mut().expect("a drawing") = d.clone();
    let r =
        s.execute("imagepositionlock", &json!({ "handle": LEAF.hex(), "block": "PICTURE", "locked": false })).expect("the command reaches the image");
    assert_eq!(r["locked"], json!(false), "the picture unlocks by name even without an edge control");
}

#[test]
fn a_clip_beyond_the_work_limit_survives_a_dxf_round_trip() {
    let (d, _top, space) = clip_scene(triangle_clip(22_223), true);
    let bytes = cadcraft_io::write(&d, "dense-clip.dxf").expect("DXF writes");
    let mut read = cadcraft_io::read(&bytes, "dense-clip.dxf").expect("DXF reads");
    read.rasters.insert("picture.png", Arc::new(Raster::new(2, 2, vec![255; 16]).expect("a two by two white raster")));
    let top = read.model.iter().find(|e| matches!(e.kind, EntityKind::Insert(_))).expect("the reference").handle;
    let leaf = read.block("PICTURE").expect("the block").entities.get(LEAF).expect("the picture");
    assert!(leaf.common.image_position_locked(), "the file keeps the lock");
    let EntityKind::Image(img) = &leaf.kind else { panic!("the saved picture") };
    assert_eq!(img.clip.len(), 66_669, "the file keeps the stored clip");
    let (hits, complete) = cadcraft_engine::image_lock::leaf_hit_scan(&read, read.entity(top).expect("the reference"), &[]);
    assert!(!complete && hits.is_empty(), "the read drawing still says the scan is incomplete");
    assert_eq!(select::pick(&read, &space, Vec2::new(4.0, 2.0), 0.01), None, "the read drawing keeps the interior closed");
}
