//! Image clips follow painted boundaries; editor saves keep placement and unrelated raw data.

use cadcraft_engine::{
    Session,
    doc::{Block, Common, Drawing, Entity, EntityKind, Handle, Image, Insert, Line, Raster, Space},
    geom::{Vec2, Vec3},
    select,
};
use serde_json::json;
use std::sync::Arc;
const LEAF: Handle = Handle(0x700);
fn scene(world: &[Vec2], locked: bool, indexed: bool) -> (Drawing, Handle) {
    let mut d = Drawing::new_metric();
    d.header.set_i64("IMAGEFRAME", 0);
    d.rasters.insert("test.png", Arc::new(Raster::new(2, 2, vec![255; 16]).unwrap()));
    let clip = world.iter().map(|p| Vec2::new(p.x - 0.5, 3.5 - p.y)).collect();
    let i = Image {
        u: Vec3::new(1., 0., 0.),
        v: Vec3::new(0., 1., 0.),
        size: Vec2::new(8., 4.),
        path: "test.png".into(),
        clipping: true,
        clip,
        ..Image::default()
    };
    let mut common = Common::default();
    common.set_image_position_locked(locked);
    let mut b = Block::new("PICTURE");
    b.entities.push(Entity { handle: LEAF, common, kind: EntityKind::Image(i) });
    d.blocks.insert("PICTURE".into(), Arc::new(b));
    let h = d.add(&Space::Model, Common::default(), EntityKind::Insert(Insert { block: "PICTURE".into(), ..Insert::default() })).unwrap();
    if indexed {
        for n in 0..300 {
            let x = 1000. + n as f64;
            d.add(&Space::Model, Common::default(), EntityKind::Line(Line { a: Vec3::new(x, 0., 0.), b: Vec3::new(x, 1., 0.) })).unwrap();
        }
    }
    (d, h)
}
fn white(d: &Drawing, h: Handle, p: Vec2) -> u8 {
    let list = cadcraft_render::build_entities(d, std::iter::once(d.entity(h).unwrap().as_ref()), &cadcraft_render::Options::default());
    let v = cadcraft_render::raster::View { center: p, scale: 64., width: 64, height: 64 };
    let pix = cadcraft_render::raster::render(&list, &v, &cadcraft_render::raster::RasterOptions::default()).unwrap();
    pix.pixel(32, 32).unwrap().red()
}
#[test]
fn a_split_retraced_spur_is_not_a_painted_edge() {
    let path = [Vec2::new(1., 1.), Vec2::new(3., 1.), Vec2::new(1., 3.), Vec2::new(1., 1.), Vec2::new(7., 3.), Vec2::new(4., 2.), Vec2::new(1., 1.)];
    let probe = Vec2::new(5.5, 2.5);
    for indexed in [false, true] {
        let (u, h) = scene(&path, false, indexed);
        let (l, _) = scene(&path, true, indexed);
        let bg = white(&l, h, Vec2::new(7., 0.5));
        assert_eq!(white(&l, h, probe), bg, "the retraced spur paints nothing");
        assert!(white(&l, h, Vec2::new(1.5, 1.5)) > bg, "the real triangle paints");
        let a = select::pick(&u, &Space::Model, probe, 0.01);
        let b = select::pick(&l, &Space::Model, probe, 0.01);
        let hit = select::image_edge_target(&l, &Space::Model, &[], probe, 0.01, None);
        eprintln!("spur indexed={indexed}: unlocked={a:?} locked={b:?} edge={hit:?}");
        assert_eq!(b, a, "a lock adds no target on a retraced spur");
        assert!(hit.is_none(), "the spur has no painted edge control");
    }
}
#[test]
fn a_collinear_clip_paints_nothing_and_changes_no_selection() {
    let path = [Vec2::new(1., 1.), Vec2::new(7., 3.), Vec2::new(4., 2.)];
    let probe = Vec2::new(5.5, 2.5);
    let mut wrong = 0;
    for paper in [false, true] {
        for indexed in [false, true] {
            for saved in [false, true] {
                let (mut u, h) = scene(&path, false, indexed);
                let (mut l, _) = scene(&path, true, indexed);
                let space = if paper {
                    let sp = Space::Paper(u.layouts[0].name.clone());
                    u.layouts[0].entities = u.model.clone();
                    u.model = cadcraft_engine::doc::EntityStore::new();
                    l.layouts[0].entities = l.model.clone();
                    l.model = cadcraft_engine::doc::EntityStore::new();
                    sp
                } else {
                    Space::Model
                };
                if saved {
                    let rasters = u.rasters.clone();
                    u = cadcraft_io::read(&cadcraft_io::write(&u, "clip.dxf").unwrap(), "clip.dxf").unwrap();
                    l = cadcraft_io::read(&cadcraft_io::write(&l, "clip.dxf").unwrap(), "clip.dxf").unwrap();
                    u.rasters = rasters.clone();
                    l.rasters = rasters;
                }
                assert_eq!(white(&l, h, probe), white(&l, h, Vec2::new(7., 0.5)), "the raw CPU mask paints nothing");
                let answers = |d: &Drawing| {
                    let b = cadcraft_engine::geom::Bounds2::new(probe - Vec2::new(0.05, 0.05), probe + Vec2::new(0.05, 0.05));
                    let poly = b.corners();
                    vec![
                        select::pick(d, &space, probe, 0.01).into_iter().collect::<Vec<_>>(),
                        select::pick_all(d, &space, probe, 0.01),
                        select::select_window(d, &space, b, true),
                        select::select_window(d, &space, b, false),
                        select::select_fence(d, &space, &[probe - Vec2::new(0., 0.1), probe + Vec2::new(0., 0.1)]),
                        select::select_polygon(d, &space, &poly, true),
                        select::select_polygon(d, &space, &poly, false),
                    ]
                };
                let a = answers(&u);
                let b = answers(&l);
                let scan = cadcraft_engine::image_lock::leaf_hit_scan(&l, l.entity(h).unwrap(), &[]);
                eprintln!(
                    "collinear paper={paper} indexed={indexed} saved={saved}: unlocked={a:?} locked={b:?} hits={} complete={}",
                    scan.0.len(),
                    scan.1
                );
                if a != b {
                    wrong += 1;
                }
            }
        }
    }
    assert_eq!(wrong, 0, "every view of a picture with no paint must change nothing");
}
#[test]
fn a_line_can_write_lock_named_xdata_without_a_picture() {
    let mut s = Session::new();
    let h = s.doc_mut().unwrap().add(&Space::Model, Common::default(), EntityKind::Line(Line { a: Vec3::ZERO, b: Vec3::new(1., 0., 0.) })).unwrap();
    let r = s.execute("properties.set", &json!({"handles":[h.hex()],"xdata":{"CADCRAFT_IMAGE_LOCK":[[1000,"v1:locked"]]}}));
    eprintln!("nonimage xdata={r:?}");
    assert!(r.is_ok(), "no picture exists to lock");
}

fn editor_scene(base: Vec3) -> (Session, Handle, Image) {
    let mut s = Session::new();
    let mut c = Common::default();
    c.set_image_position_locked(true);
    let i = Image {
        insert: Vec3::new(0.123456789, 0.987654321, 0.),
        u: Vec3::new(1., 0., 0.),
        v: Vec3::new(0., 1., 0.),
        size: Vec2::new(8., 4.),
        ..Image::default()
    };
    let mut b = Block::new("TITLE");
    b.base = base;
    b.entities.push(Entity { handle: LEAF, common: c, kind: EntityKind::Image(i.clone()) });
    let d = s.doc_mut().unwrap();
    d.blocks.insert("TITLE".into(), Arc::new(b));
    let h = d
        .add(
            &Space::Model,
            Common::default(),
            EntityKind::Insert(Insert {
                block: "TITLE".into(),
                insert: Vec3::new(1e9, 1e9, 0.),
                rotation: 0.3,
                scale: Vec3::new(2., 2., 1.),
                ..Insert::default()
            }),
        )
        .unwrap();
    (s, h, i)
}
fn block_image(s: &Session) -> Image {
    match &s.doc().unwrap().block("TITLE").unwrap().entities.get(LEAF).unwrap().kind {
        EntityKind::Image(i) => i.clone(),
        _ => panic!("an image"),
    }
}
#[test]
fn refset_remove_and_save_keeps_the_original_locked_placement() {
    let (mut s, h, was) = editor_scene(Vec3::ZERO);
    s.execute("refedit", &json!({"handle":h.hex()})).unwrap();
    let working = s.doc().unwrap().refedit.as_ref().unwrap().items.iter().find(|i| i.source == Some(LEAF)).unwrap().copy;
    s.execute("refset", &json!({"remove":[working.hex()]})).unwrap();
    s.execute("refclose", &json!({"save":true})).unwrap();
    let now = block_image(&s);
    eprintln!("REFSET remove saved placement: was={:?}, now={:?}, u {:?}->{:?}, v {:?}->{:?}", was.insert, now.insert, was.u, now.u, was.v, now.v);
    assert_eq!(now.insert, was.insert, "a released locked picture retains its original definition placement");
    assert_eq!(now.u, was.u);
    assert_eq!(now.v, was.v);
}
#[test]
fn bedit_colour_and_save_keeps_the_original_locked_placement() {
    let (mut s, _, was) = editor_scene(Vec3::new(1e9, 1e9, 0.));
    s.execute("bedit", &json!({"name":"TITLE"})).unwrap();
    s.execute("properties.set", &json!({"handles":[LEAF.hex()],"color":1})).unwrap();
    s.execute("bsave", &json!({})).unwrap();
    s.execute("bclose", &json!({})).unwrap();
    let now = block_image(&s);
    eprintln!("BEDIT colour saved placement: was={:?}, now={:?}", was.insert, now.insert);
    assert_eq!(now.insert, was.insert, "an appearance edit does not move a locked picture on save");
}
#[test]
fn unchanged_refedit_save_keeps_original_placement() {
    let (mut s, h, was) = editor_scene(Vec3::ZERO);
    s.execute("refedit", &json!({"handle":h.hex()})).unwrap();
    s.execute("refclose", &json!({"save":true})).unwrap();
    let now = block_image(&s);
    assert_eq!(now.insert, was.insert);
    assert_eq!(now.u, was.u);
    assert_eq!(now.v, was.v);
}

#[test]
fn unchanged_bedit_save_keeps_original_placement() {
    let (mut s, _, was) = editor_scene(Vec3::new(1e9, 1e9, 0.));
    s.execute("bedit", &json!({"name":"TITLE"})).unwrap();
    s.execute("bsave", &json!({})).unwrap();
    s.execute("bclose", &json!({})).unwrap();
    assert_eq!(block_image(&s).insert, was.insert);
}
#[test]
fn identity_refedit_save_keeps_original_placement() {
    let (mut s, h, was) = editor_scene(Vec3::ZERO);
    s.doc_mut()
        .unwrap()
        .modify_entity(h, |e| {
            if let EntityKind::Insert(i) = &mut e.kind {
                i.insert = Vec3::ZERO;
                i.scale = Vec3::new(1., 1., 1.);
                i.rotation = 0.;
            }
        })
        .unwrap();
    s.execute("refedit", &json!({"handle":h.hex()})).unwrap();
    s.execute("refclose", &json!({"save":true})).unwrap();
    assert_eq!(block_image(&s).insert, was.insert);
}
#[test]
fn an_ordinary_xdata_application_on_a_line_stays_allowed() {
    let mut s = Session::new();
    let h = s.doc_mut().unwrap().add(&Space::Model, Common::default(), EntityKind::Line(Line { a: Vec3::ZERO, b: Vec3::new(1., 0., 0.) })).unwrap();
    s.execute("properties.set", &json!({"handles":[h.hex()],"xdata":{"ACME_TAGS":[[1000,"v1:locked"]]}})).unwrap();
}

#[test]
fn a_nonfinite_raw_mask_that_paints_nothing_changes_no_selection() {
    let p = [Vec2::new(1., 1.), Vec2::new(7., 1.), Vec2::new(f64::NAN, 2.), Vec2::new(7., 3.), Vec2::new(1., 3.)];
    let (u, h) = scene(&p, false, false);
    let (l, _) = scene(&p, true, false);
    let probe = Vec2::new(4., 2.);
    let background = white(&l, h, Vec2::new(7., 0.5));
    let at = white(&l, h, probe);
    eprintln!("nonfinite CPU paint={at}, background={background}");
    assert_eq!(at, background, "the raw mask with a non-finite point paints nothing");
    let a = select::pick(&u, &Space::Model, probe, 0.01);
    let b = select::pick(&l, &Space::Model, probe, 0.01);
    eprintln!("nonfinite unlocked={a:?} locked={b:?}");
    assert_eq!(a, b, "a picture the raw mask hides changes no selection");
}
#[test]
fn entmod_can_remove_lock_named_data_from_a_line() {
    cadcraft_engine::cmd::file::set_entity_codec(cadcraft_engine::cmd::file::EntityCodec {
        groups: cadcraft_io::entity_groups,
        entity: cadcraft_io::entity_from_groups,
    });
    let mut s = Session::new();
    let mut c = Common::default();
    c.set_image_position_locked(true);
    let h = s.doc_mut().unwrap().add(&Space::Model, c, EntityKind::Line(Line { a: Vec3::ZERO, b: Vec3::new(1., 0., 0.) })).unwrap();
    assert!(!cadcraft_engine::image_lock::is_locked(s.doc().unwrap().entity(h).unwrap()));
    let code = format!(
        "(if (entmod (list (cons -1 (handent \"{}\")) '(0 . \"LINE\") '(10 0 0 0) '(11 1 0 0) '(-3 (\"CADCRAFT_IMAGE_LOCK\")))) 1 0)",
        h.hex()
    );
    let r = s.execute("lisp", &json!({"code":code})).unwrap();
    eprintln!("line entmod={r:?}");
    assert_eq!(r["value"], json!("1"), "an unprotected line can remove raw data");
}

fn saved_picture(s: &Session, name: &str) -> Entity {
    (**s.doc().unwrap().block(name).unwrap().entities.get(LEAF).unwrap()).clone()
}

fn assert_placement(now: &Entity, was: &Image) {
    let EntityKind::Image(now) = &now.kind else { panic!("the picture stays an image") };
    assert_eq!(now.insert, was.insert);
    assert_eq!(now.u, was.u);
    assert_eq!(now.v, was.v);
    assert_eq!(now.size, was.size);
}

#[test]
fn repeated_block_saves_and_save_as_preserve_locked_placement_and_colour() {
    let (mut s, _, was) = editor_scene(Vec3::new(1e9, -1e9, 0.0));
    s.execute("bedit", &json!({"name":"TITLE"})).unwrap();
    for colour in [1, 2, 3] {
        s.execute("properties.set", &json!({"handles":[LEAF.hex()], "color":colour})).unwrap();
        s.execute("bsave", &json!({})).unwrap();
        let saved = s.state().unwrap().block_edit.as_ref().unwrap().host.doc.block("TITLE").unwrap().entities.get(LEAF).unwrap().clone();
        assert_placement(&saved, &was);
        assert_eq!(saved.common.color, cadcraft_engine::doc::color::Color::Index(colour));
    }
    s.execute("bsaveas", &json!({"name":"COPY"})).unwrap();
    s.execute("bclose", &json!({})).unwrap();
    for name in ["TITLE", "COPY"] {
        let saved = saved_picture(&s, name);
        assert_placement(&saved, &was);
        assert!(saved.common.image_position_locked());
        assert_eq!(saved.common.color, cadcraft_engine::doc::color::Color::Index(3));
    }
}

#[test]
fn refset_release_and_readd_preserve_appearance_edits_and_locked_placement() {
    for release_again in [false, true] {
        let (mut s, h, was) = editor_scene(Vec3::ZERO);
        s.execute("refedit", &json!({"handle":h.hex()})).unwrap();
        let copy = s.doc().unwrap().refedit.as_ref().unwrap().items.iter().find(|i| i.source == Some(LEAF)).unwrap().copy;
        s.execute("properties.set", &json!({"handles":[copy.hex()], "color":2})).unwrap();
        s.execute("refset", &json!({"remove":[copy.hex()]})).unwrap();
        let ghost = s.doc().unwrap().refedit.as_ref().unwrap().ghosts.iter().find(|(_, src)| *src == LEAF).unwrap().0;
        s.execute("refset", &json!({"add":[ghost.hex()]})).unwrap();
        if release_again {
            let copy = s.doc().unwrap().refedit.as_ref().unwrap().items.iter().find(|i| i.source == Some(LEAF)).unwrap().copy;
            s.execute("refset", &json!({"remove":[copy.hex()]})).unwrap();
        }
        s.execute("refclose", &json!({"save":true})).unwrap();
        let saved = saved_picture(&s, "TITLE");
        assert_placement(&saved, &was);
        assert_eq!(saved.common.color, cadcraft_engine::doc::color::Color::Index(2));
        assert!(saved.common.image_position_locked());
    }
}

#[test]
fn an_explicit_unlock_move_and_relock_keeps_even_a_small_reference_edit() {
    for release in [false, true] {
        let (mut s, h, was) = editor_scene(Vec3::ZERO);
        s.execute("refedit", &json!({"handle":h.hex()})).unwrap();
        let copy = s.doc().unwrap().refedit.as_ref().unwrap().items.iter().find(|i| i.source == Some(LEAF)).unwrap().copy;
        s.execute("imagepositionlock", &json!({"handle":copy.hex(), "locked":false})).unwrap();
        s.execute("move", &json!({"handles":[copy.hex()], "delta":[0.00001,0]})).unwrap();
        s.execute("imagepositionlock", &json!({"handle":copy.hex(), "locked":true})).unwrap();
        let edited = s.doc().unwrap().entity(copy).unwrap().clone();
        let mut expected = edited.kind.clone();
        expected.transform(&s.doc().unwrap().refedit.as_ref().unwrap().to_world.inverse().unwrap());
        if release {
            s.execute("refset", &json!({"remove":[copy.hex()]})).unwrap();
        }
        s.execute("refclose", &json!({"save":true})).unwrap();
        let saved = saved_picture(&s, "TITLE");
        let EntityKind::Image(saved_image) = &saved.kind else { panic!("an image") };
        assert_ne!(saved_image.insert, was.insert, "the explicit small move must not disappear");
        assert_eq!(saved.kind, expected, "save keeps the deliberate edit in definition coordinates");
        assert!(saved.common.image_position_locked());
    }
}

#[test]
fn block_editor_unlock_move_relock_and_later_appearance_save_keep_the_move() {
    let (mut s, _, was) = editor_scene(Vec3::new(1e9, 1e9, 0.0));
    s.execute("bedit", &json!({"name":"TITLE"})).unwrap();
    s.execute("imagepositionlock", &json!({"handle":LEAF.hex(), "locked":false})).unwrap();
    s.execute("move", &json!({"handles":[LEAF.hex()], "delta":[0.00001,0]})).unwrap();
    s.execute("imagepositionlock", &json!({"handle":LEAF.hex(), "locked":true})).unwrap();
    s.execute("bsave", &json!({})).unwrap();
    let placed = s.state().unwrap().block_edit.as_ref().unwrap().host.doc.block("TITLE").unwrap().entities.get(LEAF).unwrap().clone();
    let EntityKind::Image(moved) = &placed.kind else { panic!("an image") };
    assert_ne!(moved.insert, was.insert);
    s.execute("properties.set", &json!({"handles":[LEAF.hex()], "color":3})).unwrap();
    s.execute("bsave", &json!({})).unwrap();
    s.execute("bclose", &json!({})).unwrap();
    let saved = saved_picture(&s, "TITLE");
    assert_placement(&saved, moved);
    assert_eq!(saved.common.color, cadcraft_engine::doc::color::Color::Index(3));
}

#[test]
fn a_mixed_raw_data_refusal_changes_no_line_layer_or_history() {
    let (mut s, h, _) = editor_scene(Vec3::ZERO);
    s.execute("refedit", &json!({"handle":h.hex()})).unwrap();
    let copy = s.doc().unwrap().refedit.as_ref().unwrap().items.iter().find(|i| i.source == Some(LEAF)).unwrap().copy;
    // Add a line through the normal command so it joins the reference working set.
    let line = s.execute("line", &json!({"points":[[20,0],[21,0]]})).unwrap();
    let line = line["handles"][0].as_str().unwrap();
    let before = s.state().unwrap().doc.clone();
    let undo = s.state().unwrap().undo.len();
    assert!(
        s.execute(
            "properties.set",
            &json!({"handles":[line, copy.hex()], "layer":"NEW_LAYER", "color":1,
        "xdata":{"CADCRAFT_IMAGE_LOCK":null}})
        )
        .is_err()
    );
    assert!(Arc::ptr_eq(&before, &s.state().unwrap().doc));
    assert_eq!(s.state().unwrap().undo.len(), undo);
    assert!(s.doc().unwrap().layer("NEW_LAYER").is_none());
}
